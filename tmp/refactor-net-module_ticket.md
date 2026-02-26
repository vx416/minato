# Refactor Net Module — Server/ConnManager Integration + Connection State Machine

**Type:** refactor

---

## Problem

The `net` module has overlapping responsibilities between `server.rs` and `conn_manager.rs`:

1. **server.rs** does too much — it creates sockets, spawns threads, AND runs a blocking accept loop with synchronous I/O. It has its own `ConnectionHandler` trait that operates on blocking streams.
2. **conn_manager.rs** is a separate io_uring-based event loop that also does accept + read, but doesn't integrate with the server's initialization or handler patterns. It's essentially a parallel implementation.
3. **conn.rs** has a `ConnectionProtocol` enum (`HTTP`/`WS`) but it's just a tag — there's no state machine governing the transition from HTTP to WebSocket, no handshake logic, and the protocol field is never actually transitioned.

This means there's no clean path from "accept TCP connection" → "read HTTP upgrade request" → "perform WS handshake" → "switch to WS frame mode" using the io_uring event loop.

## Expected Behavior

After refactoring:
- **server.rs** — Only creates TCP listener sockets (bind, listen, SO_REUSEPORT/SO_REUSEADDR). Returns listener(s) without running any accept loop.
- **conn_manager.rs** — Owns the io_uring event loop. Accepts connections, reads/writes data, and dispatches events based on connection state. This is the single I/O driver.
- **conn.rs** — Has a proper state machine (`ConnectionState`) that governs how incoming data is interpreted and what responses are generated. Handles the HTTP → WebSocket upgrade transition.

## Actual Behavior

- `server.rs` runs its own blocking accept loop, completely bypassing io_uring
- `conn_manager.rs` is an isolated Linux-only implementation that duplicates accept/read logic
- `conn.rs` has a static protocol tag that never transitions

---

## Solution Summary

Refactor into a clear 3-layer architecture: **Server (init)** → **ConnManager (I/O loop)** → **Connection (state machine)**. Server creates N listeners with SO_REUSEPORT and hands each to a ConnManager. ConnManager drives all I/O through io_uring and delegates protocol logic to the Connection's state machine. Handler interface uses **separate traits**: `HttpHandler` for HTTP requests, `WsHandler` + per-connection `WsSender` for WebSocket messaging. Users manage their own connection collections via stored `WsSender` instances — no framework-level broadcast.

## Change Scope

| Module | Description | Change Scope |
|--------|-------------|--------------|
| `net/server.rs` | TCP server initialization | Strip accept loop. Expose `create_listeners()`. Remove `ConnectionHandler` trait. Add `ServerConfig` with io_uring config. Provide `start()` that creates listeners + spawns threads with ConnManagers. |
| `net/conn_manager.rs` | io_uring event loop | Becomes the single I/O driver. Receives listener fd from server. Handles accept → read → write via io_uring. Dispatches to HttpHandler/WsHandler. Manages shared pending-writes queue drained after each handler call. |
| `net/conn.rs` | Connection + state machine | Replace `ConnectionProtocol` with `ConnectionState` enum state machine. Add `on_data()` returning `ConnectionAction`s. Add WS handshake key computation + 101 response generation. |
| `main.rs` | Entry point | Update to new API: implement HttpHandler + WsHandler, pass to `start()`. |

---

## Detailed Design

### 1. Connection State Machine (`conn.rs`)

```
                    ┌─────────────────┐
                    │ AwaitingRequest  │ ← new connection, accumulating bytes
                    └────────┬────────┘
                             │ HTTP headers + body complete
                    ┌────────▼────────┐
                    │ ProcessingHttp   │ ← full HTTP request available
                    └───┬─────────┬───┘
                        │         │
              Regular   │         │ Upgrade: websocket
              HTTP req  │         │
                    ┌───▼───┐ ┌───▼──────────────┐
                    │ (send │ │ UpgradingWebSocket │ ← compute accept key, send 101
                    │  resp)│ └────────┬──────────┘
                    └───┬───┘          │ 101 sent successfully
                        │     ┌────────▼────────┐
                        │     │ WebSocketActive   │ ← parse WS frames
                        │     └────────┬─────────┘
                        │              │ close frame or error
                    ┌───▼──────────────▼───┐
                    │      Closing          │
                    └──────────────────────┘
```

```rust
pub enum ConnectionState {
    AwaitingRequest,
    ProcessingHttp(HttpRequest),
    UpgradingWebSocket { accept_key: String },
    WebSocketActive,
    Closing,
}

pub enum ConnectionAction {
    NeedMoreData(usize),                // need N more bytes
    HttpRequestReady(HttpRequest),      // full HTTP request parsed, dispatch to HttpHandler
    SendData(Vec<u8>),                  // write this to the socket via io_uring
    UpgradeToWebSocket(Vec<u8>),        // send 101 response bytes, then transition to WS
    WsFrameReady(WsMessage),            // decoded WS frame, dispatch to WsHandler
    Close,
}
```

Key method: `Connection::on_data(&mut self, data: &[u8]) -> Vec<ConnectionAction>`
- In `AwaitingRequest`: accumulate in buffer, try parsing HTTP headers. On complete → transition to `ProcessingHttp`, return `HttpRequestReady`.
- In `WebSocketActive`: parse WS frames from buffer, return `WsFrameReady` for each complete frame. Handle ping/pong control frames internally (auto-respond).

### 2. Handler Traits

**Separate traits for HTTP and WebSocket:**

```rust
pub trait HttpHandler: Send + Sync {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction;
}

pub enum HttpAction {
    Response(HttpResponse),     // send HTTP response
    UpgradeWebSocket,           // auto-send 101, transition to WS
    Close,
}

pub trait WsSender {
    fn send(&self, message: &WsMessage);
    fn close(&self);
    fn conn_id(&self) -> usize;
}

pub trait WsHandler: Send + Sync {
    /// Called when WS handshake completes. Handler stores the sender for later use.
    fn on_open(&self, sender: Box<dyn WsSender>);
    /// Called on each incoming WS message.
    fn on_message(&self, conn_id: usize, message: &WsMessage);
    /// Called when WS connection closes. Handler should remove stored sender.
    fn on_close(&self, conn_id: usize);
}
```

**WsSender internals:** ConnManager and all WsSender instances share a `Rc<RefCell<Vec<(usize, Vec<u8>)>>>` pending-writes queue. When `sender.send()` is called, it encodes the WS frame and pushes `(conn_id, data)` to the queue. After each handler call returns, ConnManager drains the queue and submits all writes to io_uring in batch.

### 3. Server (`server.rs`)

```rust
pub struct ServerConfig {
    pub addr: SocketAddr,
    pub num_threads: usize,
    pub io_uring_config: IoUringConfig,
}

/// Creates N reusable TCP listeners (one per thread), each with SO_REUSEPORT
pub fn create_listeners(config: &ServerConfig) -> io::Result<Vec<TcpListener>> { ... }

/// Creates listeners, spawns threads, each running a ConnManager with the handlers
pub fn start<H, W>(config: ServerConfig, http_handler: H, ws_handler: W) -> io::Result<()>
where
    H: HttpHandler + 'static,
    W: WsHandler + 'static,
{ ... }
```

### 4. ConnManager Event Loop (`conn_manager.rs`)

```rust
impl ConnManager {
    pub fn run(&mut self, http_handler: &dyn HttpHandler, ws_handler: &dyn WsHandler) {
        // Submit initial accept op
        // Event loop:
        //   wait_completions(1)
        //   for each completion:
        //     Accept:
        //       - Create Connection(AwaitingRequest)
        //       - Submit read op
        //       - Re-submit accept op
        //     Read:
        //       - conn.on_data(data) → process each ConnectionAction:
        //         NeedMoreData(n) → submit read(n)
        //         HttpRequestReady(req) → http_handler.on_request(conn_id, &req)
        //           → HttpAction::Response → submit write(response.to_bytes())
        //           → HttpAction::UpgradeWebSocket → conn builds 101 response,
        //             submit write(101), on completion: transition to WS,
        //             create WsSender, call ws_handler.on_open(sender)
        //           → HttpAction::Close → close connection
        //         WsFrameReady(msg) → ws_handler.on_message(conn_id, &msg)
        //         Close → ws_handler.on_close(conn_id), cleanup
        //       - Drain pending_writes queue → submit write ops to io_uring
        //     Write:
        //       - Check if connection has more pending writes
        //       - Otherwise submit next read
    }
}
```

### 5. Upgrade Flow (step by step)

```
1. Client sends: GET /ws HTTP/1.1 + Upgrade: websocket + Sec-WebSocket-Key headers
2. ConnManager reads data → Connection::on_data() → HttpRequestReady(request)
3. ConnManager calls: http_handler.on_request(conn_id=42, &request)
4. HttpHandler returns: HttpAction::UpgradeWebSocket
5. ConnManager:
   a. Connection computes Sec-WebSocket-Accept key (SHA-1 + base64)
   b. Connection builds 101 Switching Protocols response
   c. Submit write(101_response) via io_uring
6. On write completion:
   a. Connection state → WebSocketActive
   b. Create WsSenderImpl { conn_id: 42, pending_writes: shared_queue }
   c. Call ws_handler.on_open(Box::new(sender))
   d. Handler stores the sender in its own HashMap/Vec
7. Next reads → Connection::on_data() parses WS frames → WsFrameReady(msg)
8. ConnManager calls: ws_handler.on_message(42, &msg)
9. Handler can call sender.send() on any stored WsSender → pushes to shared queue
10. ConnManager drains queue → submits writes to io_uring
```

### 6. Implementation Tasks

| # | Task | Depends On |
|---|------|------------|
| 1 | Refactor `conn.rs`: `ConnectionState` enum, `ConnectionAction` enum, `on_data()` method, WS handshake key computation (SHA-1 + base64 of Sec-WebSocket-Key + GUID) | — |
| 2 | Refactor `server.rs`: strip accept loop, expose `create_listeners()`, define `HttpHandler`/`WsHandler`/`WsSender` traits, `HttpAction` enum, `ServerConfig` | — |
| 3 | Refactor `conn_manager.rs`: integrate with Connection state machine, add write support, manage pending-writes queue, dispatch to HttpHandler/WsHandler, create WsSender instances | 1, 2 |
| 4 | Update `main.rs`: implement sample HttpHandler + WsHandler (echo WS handler) | 3 |
| 5 | Update/add tests: state machine transitions, WS handshake, integration test with HTTP upgrade | 1, 3 |

### 7. Trade-offs Considered

- **Single trait vs separate HttpHandler + WsHandler**: Chose separate — cleaner separation of HTTP request handling and WS message handling. Each trait has a focused responsibility.
- **WsContext (framework broadcast) vs per-connection WsSender (user manages)**: Chose WsSender — simpler framework, user has full control over connection management. No hidden magic.
- **Channel-based writes vs deferred queue**: Chose deferred queue via `Rc<RefCell<Vec>>` — no channel overhead, writes batch naturally, everything stays on the same thread.
- **Cross-platform**: `conn_manager.rs` stays Linux-only. Server and Connection logic remain cross-platform. An epoll-based fallback ConnManager could be added later as a separate ticket.
- **State machine in `conn.rs` vs `conn_manager.rs`**: State machine in `conn.rs` — keeps protocol logic with the connection, ConnManager stays focused on I/O orchestration.

---

## Implementation Plan

### Pre-work
- Add `sha1` and `base64` crates to Cargo.toml for WS handshake key computation.

### Task 1: Refactor `conn.rs`
1. Remove `ConnectionProtocol` enum and `current_request_length` field.
2. Add `ConnectionState` enum: `AwaitingRequest`, `ProcessingHttp(HttpRequest)`, `UpgradingWebSocket { accept_key: String }`, `WebSocketActive`, `Closing`.
3. Add `ConnectionAction` enum: `NeedMoreData(usize)`, `HttpRequestReady(HttpRequest)`, `SendData(Vec<u8>)`, `UpgradeToWebSocket(Vec<u8>)`, `WsFrameReady(websocket_codec::Message)`, `Close`.
4. Implement `on_data(&mut self, data: &[u8]) -> Vec<ConnectionAction>` — drives state machine.
5. Add `compute_ws_accept_key(key: &str) -> String` helper (SHA-1 of key + GUID, then base64).
6. Add `build_upgrade_response(accept_key: &str) -> Vec<u8>` helper.
7. Keep `new_from_fd()`, `close()`, `get_raw_fd()`. Remove `append_data()`, `read_request()`, old protocol methods.
8. Keep `new_connection()` as a convenience but adapt to new state.

### Task 2: Refactor `server.rs`
1. Remove `ConnectionHandler` trait, `EchoHandler`, `echo_handler`, `start_multi_threaded_server`.
2. Add `ServerConfig { addr, num_threads, io_uring_config }`.
3. Keep `create_reusable_socket()` and socket helpers.
4. Add `create_listeners(config: &ServerConfig) -> io::Result<Vec<TcpListener>>`.
5. Define `HttpHandler` trait: `on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction`.
6. Define `HttpAction` enum: `Response(HttpResponse)`, `UpgradeWebSocket`, `Close`.
7. Define `WsSender` trait: `send(&self, message: &WsMessage)`, `close(&self)`, `conn_id(&self) -> usize`.
8. Define `WsHandler` trait: `on_open`, `on_message`, `on_close`.
9. Add `start()` function that creates listeners, wraps handlers in Arc, spawns threads each running a ConnManager.

### Task 3: Refactor `conn_manager.rs`
1. Add `http_handler` and `ws_handler` references to `run()`.
2. Add `pending_writes: Rc<RefCell<Vec<(usize, Vec<u8>)>>>` shared queue.
3. On Accept: create Connection in AwaitingRequest state, submit read.
4. On Read: call `conn.on_data(data)`, process each `ConnectionAction`.
5. On `HttpRequestReady`: call `http_handler.on_request()`, handle `HttpAction`.
6. On `UpgradeWebSocket`: call `conn.prepare_upgrade()`, submit write of 101.
7. Track upgrade-pending connections; on write completion of 101, transition to WebSocketActive, create WsSender, call `on_open`.
8. On `WsFrameReady`: call `ws_handler.on_message()`.
9. After each handler call, drain pending_writes and submit writes via io_uring.
10. On Close: call `ws_handler.on_close()` if was WS, remove connection.
11. Implement `WsSenderImpl` struct with shared queue reference.

### Task 4: Update `main.rs`
1. Define `SampleHttpHandler` implementing `HttpHandler` — returns 200 OK or UpgradeWebSocket for upgrade requests.
2. Define `EchoWsHandler` implementing `WsHandler` — echoes back received WS messages.
3. Call `server::start()` with `ServerConfig`, handlers.

### Task 5: Tests
1. Unit tests for `ConnectionState` transitions via `on_data()`.
2. Unit test for `compute_ws_accept_key()` with RFC 6455 test vector.
3. Unit test for HTTP request parsing in state machine.
4. Integration test (cfg(target_os = "linux")) for ConnManager with HTTP request + WS upgrade flow.
