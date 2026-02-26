# Minato — High-Performance WebSocket Server

## Overview

**Minato** is a high-performance WebSocket server built on Linux's `io_uring` kernel interface. It is designed to handle large numbers of concurrent connections with minimal resource overhead by leveraging asynchronous I/O, eliminating the need for thread-per-connection models.

### Business Context

Traditional WebSocket servers rely on blocking I/O with one thread per connection, which doesn't scale due to high memory usage. Modern alternatives use non-blocking I/O with `epoll`, but `io_uring` (Linux 5.1+) offers superior performance by:
- Supporting true asynchronous read/write operations
- Reducing system call overhead through batch submissions
- Providing optional SQ polling mode for even lower latency

**Minato** demonstrates this architecture with a minimal HTTP + WebSocket implementation, exposing a clean trait-based API for custom business logic.

---

## Software Tech Stack

### Software Framework

| Component | Package | Purpose |
|-----------|---------|---------|
| **HTTP Parser** | `httparse` | Zero-copy HTTP request parsing |
| **WebSocket Codec** | `websocket-codec` | Frame encoding/decoding for WebSocket |
| **Path Router** | `matchit` | Radix-tree based HTTP path routing |
| **SHA-1** | `sha1_smol` | WebSocket handshake key hashing (RFC 6455) |
| **Base64** | `base64` | WebSocket key encoding for HTTP response |
| **Structured Logging** | `tracing` | Application event tracing |

### Async Runtime / I/O

| Component | Package | Purpose |
|-----------|---------|---------|
| **io_uring** | `io-uring` (Linux only) | Kernel asynchronous I/O interface |
| **Socket APIs** | `socket2` | Cross-platform TCP socket creation with SO_REUSEPORT |
| **System Calls** | `libc` | Low-level POSIX system calls (setsockopt, etc.) |
| **Slab Allocator** | `slab` | Efficient connection ID allocation and storage |

---

## Architecture Overview

```
┌─────────────────────────────────────────────────────────────────┐
│                         main.rs (Binary)                         │
│  - Initializes logging (tracing-subscriber)                      │
│  - Creates MatchitHttpAdapter router                             │
│  - Implements WsHandler (EchoWsHandler example)                  │
│  - Calls server::start() to bind and listen                      │
└────────────────────────┬────────────────────────────────────────┘
                         │
                         ▼
        ┌────────────────────────────────────┐
        │         net/server.rs              │
        │  - TCP socket creation (SO_REUSEPORT) │
        │  - Thread pool + ConnManager spawning  │
        │  - ServerConfig, start() API          │
        └────────────┬───────────────────────┘
                     │
                     ▼ (spawns N threads)
        ┌────────────────────────────────────┐
        │    net/conn_manager.rs (Linux)     │
        │  - Event loop (io_uring)           │
        │  - Accept new connections          │
        │  - Route to HttpHandler / WsHandler│
        │  - Manages Connection state machine│
        └────────────┬───────────────────────┘
                     │
         ┌───────────┴──────────────┐
         │                          │
         ▼                          ▼
    ┌─────────────────┐     ┌──────────────────┐
    │  Connection     │     │  IoUringRuntime  │
    │  (State)        │     │  - submit_op()   │
    │  - Awaiting     │     │  - wait_compl()  │
    │  - Http         │     │  - submit_read   │
    │  - Upgrading    │     │  - submit_write  │
    │  - WebSocket    │     └──────────────────┘
    └────────┬────────┘
             │
    ┌────────┴───────────┐
    │                    │
    ▼                    ▼
┌──────────────┐   ┌──────────────┐
│ protocol/    │   │ adapter/     │
│ http.rs      │   │ matchit_    │
│ ws.rs        │   │ router.rs    │
│              │   │              │
│ Parsing &    │   │ HTTP routing │
│ frame codec  │   │ + handler    │
└──────────────┘   │ dispatch     │
                   └──────────────┘
```

---

## Project Layout

| Path | Purpose |
|------|---------|
| `src/lib.rs` | Library root; exports all public modules |
| `src/main.rs` | Binary entry point; example server with logging and routing |
| **`src/adapter/`** | External crate adapters (trait impl for third-party libraries) |
| `src/adapter/matchit_router.rs` | HTTP router adapter: wraps `matchit` crate, implements `HttpHandler` |
| **`src/net/`** | Core networking layer (TCP, connections, dispatching) |
| `src/net/handler.rs` | Handler trait definitions (`HttpHandler`, `WsHandler`, `WsSender`) |
| `src/net/server.rs` | Server config, socket creation, thread spawning (`start()` function) |
| `src/net/conn.rs` | Single connection state machine (HTTP/WS parsing, frame handling) |
| `src/net/conn_manager.rs` | Event loop manager (Linux only); io_uring integration |
| **`src/protocol/`** | Protocol parsers (HTTP 1.1, WebSocket RFC 6455) |
| `src/protocol/http.rs` | HTTP request/response parsing and serialization |
| `src/protocol/ws.rs` | WebSocket frame codec and handshake (RFC 6455) |
| **`src/runtime/`** | Low-level async runtime (io_uring wrapper) |
| `src/runtime/io_uring.rs` | `IoUringRuntime`: async I/O operations (read, write, accept, close) |

---

## Core Components

### 1. Handler Traits (`net/handler.rs`)

These traits define the extension points for custom business logic:

```rust
pub enum HttpAction {
    Response(HttpResponse),     // Send HTTP response
    UpgradeWebSocket,           // Upgrade to WebSocket
    Close,                      // Close connection
}

pub trait HttpHandler: Send + Sync {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction;
}

pub trait WsSender: Send + Sync {
    fn send(&self, message: &Message);
    fn close(&self);
    fn conn_id(&self) -> usize;
}

pub trait WsHandler: Send + Sync {
    fn on_open(&self, sender: Box<dyn WsSender>);
    fn on_message(&self, conn_id: usize, message: &Message);
    fn on_close(&self, conn_id: usize);
}
```

**Usage:** Library users implement these traits to handle HTTP requests and WebSocket events.

---

### 2. Connection State Machine (`net/conn.rs`)

```
┌─────────────┐
│  Awaiting   │  Initial state; waiting for HTTP request
└──────┬──────┘
       │ (complete HTTP request received)
       ▼
┌─────────────┐
│  Http       │  HTTP request ready; awaiting handler decision
└──────┬──────┘
       │
       ├─ (HttpAction::Response) ──→ send response ──→ back to Awaiting
       │
       ├─ (HttpAction::UpgradeWebSocket)
       │                     ▼
       │            ┌──────────────────┐
       │            │ UpgradingWS      │  101 response being sent
       │            └────────┬─────────┘
       │                     │ (upgrade response sent)
       │                     ▼
       └──────────→ ┌──────────────────┐
                    │  WebSocket       │  WebSocket frames (read/write)
                    └──────────────────┘
```

**Key fields:**
- `state: ConnectionState` — current state
- `read_buffer: Vec<u8>` — incomplete request/frame data
- `write_queue: Vec<u8>` — queued response data

---

### 3. Event Loop (`net/conn_manager.rs` + `runtime/io_uring.rs`)

The `ConnManager` drives the async event loop on Linux via `io_uring`:

```
Loop iteration:
  1. wait_completions() – block until I/O events or timeout
  2. Process completions:
     - Accept: create new Connection, submit read
     - Read: feed data to Connection, dispatch to handlers
     - Write: advance state machine
     - Timeout: re-submit for periodic house-keeping
  3. Drain pending writes from handler queues
  4. Re-submit timeout
```

**Connection Lifecycle:**
- Accept → create Connection with id, add to Slab
- Read → on_data() returns actions → process_actions()
- Write → on write completion, move to next state
- Close → remove from Slab, call ws_handler.on_close() if WS active

---

### 4. HTTP & WebSocket Protocol (`protocol/http.rs`, `protocol/ws.rs`)

**HttpRequest:**
```rust
pub struct HttpRequest {
    pub method: String,           // "GET", "POST", etc.
    pub path: String,             // "/path?query"
    pub version: u8,              // HTTP/1.0 → 0, HTTP/1.1 → 1
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub params: HashMap<String, String>, // Path params from router
}
```

**WebSocket Frame:**
- Masked/unmasked frames (RFC 6455)
- Text, binary, ping, pong, close frames
- Encoder: `encode_ws_frame(Message) → Vec<u8>`
- Decoder: `parse_ws_frame(&[u8]) → (Message, consumed_bytes)`

**Handshake (RFC 6455):**
1. Client sends HTTP upgrade request with `Sec-WebSocket-Key`
2. Server computes SHA-1 hash + base64 of key
3. Server responds with HTTP 101 + `Sec-WebSocket-Accept`
4. Upgrade to bidirectional frame exchange

---

### 5. HTTP Router Adapter (`adapter/matchit_router.rs`)

A thin wrapper around the `matchit` crate (radix tree path matching):

```rust
pub struct MatchitHttpAdapter {
    trees: HashMap<String, MatchitRouter<RouteHandler>>,
    // One MatchitRouter per HTTP method (GET, POST, etc.)
}

impl MatchitHttpAdapter {
    pub fn insert(
        self,
        method: &str,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self { ... }
}

impl HttpHandler for MatchitHttpAdapter {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
        // Lookup method → path → extract params → call handler
    }
}
```

**Pattern Syntax:** `/users/{id}`, `/posts/{post_id}/comments/{cid}`, etc.

---

### 6. io_uring Runtime (`runtime/io_uring.rs`)

Wraps the Linux `io_uring` syscall interface:

```rust
pub struct IoUringRuntime {
    ring: IoUring,
    // Squared buffer pool, completion queue, etc.
}

impl IoUringRuntime {
    pub fn submit_read(&mut self, fd: RawFd, size: usize) -> io::Result<()>
    pub fn submit_write(&mut self, fd: RawFd, data: Vec<u8>) -> io::Result<()>
    pub fn submit_accept(&mut self, listen_fd: RawFd) -> io::Result<()>
    pub fn wait_completions(&mut self, min_complete: u32) -> io::Result<Vec<Completion>>
    pub fn submit_timeout(&mut self, nanos: u64) -> io::Result<()>
}
```

**Features:**
- Optional SQ polling mode (lower latency, higher CPU; requires CAP_SYS_NICE)
- Optional I/O polling (per-file polled reads; requires CAP_SYS_RESOURCE)
- Configurable ring size, CQ size

---

## Data Flow Diagram

```
TCP Connection Arrives
          │
          ▼
    ┌─────────────┐
    │   Accept    │  (io_uring::OpType::Accept)
    └──────┬──────┘
           │
           ▼
    ┌──────────────────┐
    │ Create Connection │  State: Awaiting
    │ Slab[id] = conn  │  Submit first read
    └──────┬───────────┘
           │
           ▼
      ┌──────────┐
      │  Read    │  (io_uring::OpType::Read)
      └────┬─────┘
           │
           ▼
    ┌─────────────────┐
    │ conn.on_data()  │  Feed bytes → ConnectionAction(s)
    └────────┬────────┘
             │
    ┌────────┴───────────────────────────┐
    │                                     │
    ▼                                     ▼
┌─────────────────────┐        ┌──────────────────┐
│ NeedMoreData(size)  │        │ HttpRequestReady │
│ → submit read       │        │ → call handler   │
└─────────────────────┘        └─────┬────────────┘
                                     │
                          ┌──────────┴──────────┐
                          │                     │
                          ▼                     ▼
                    ┌──────────────┐   ┌─────────────────┐
                    │ HttpAction:: │   │ HttpAction::    │
                    │ Response     │   │ UpgradeWebSocket│
                    └─────┬────────┘   └────────┬────────┘
                          │                     │
                   serialize HTTP          Compute Accept
                   response bytes          key, send 101
                          │                     │
                          ├─────────┬───────────┤
                          │         │           │
                          ▼         ▼           ▼
                    ┌────────────────────┐
                    │ conn.submit_write()│
                    │ (io_uring::Write)  │
                    └─────────┬──────────┘
                              │
                    ┌─────────┴─────────┐
                    │                   │
                    ▼                   ▼
            Reset to Awaiting    Transition to WebSocket
            (keep-alive HTTP)    → on_open() handler
                                 → submit next read
                                 → parse frames...
```

---

## Request Handling Sequence (HTTP → Handler → Response)

```
1. TCP connection accepted
   └─ spawn ConnManager event loop

2. Client sends HTTP request "GET /health HTTP/1.1\r\n..."
   └─ io_uring delivers bytes via Read completion

3. ConnManager.process_actions() receives bytes
   └─ conn.on_data() parses HTTP
   └─ emits HttpRequestReady(HttpRequest)

4. http_handler.on_request(conn_id, &request) called
   └─ router.on_request() looks up path in radix tree
   └─ extracts params (e.g., request.params["id"] = "42")
   └─ calls matched handler closure

5. Handler returns HttpAction
   └─ if Response: serialize HttpResponse, submit write
   └─ if UpgradeWebSocket: compute handshake, submit write

6. io_uring Write completion
   └─ transition state (Awaiting or WebSocket)
   └─ submit next read

7. Loop repeats
```

---

## WebSocket Upgrade Sequence

```
1. Client sends: GET /ws HTTP/1.1
                 Upgrade: websocket
                 Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==
                 ...

2. Handler returns: HttpAction::UpgradeWebSocket

3. ConnManager:
   a. Computes SHA-1("dGhlIHNhbXBsZSBub25jZQ==" + GUID)
   b. Base64-encodes result
   c. Builds HTTP 101 response with Sec-WebSocket-Accept
   d. Submits write via io_uring

4. Write completes
   a. Connection transitions to WebSocket state
   b. Creates WsSenderImpl, calls ws_handler.on_open()
   c. Submits read for first frame

5. Frame arrives
   a. Parses WebSocket frame
   b. Calls ws_handler.on_message()
   c. Handler may call sender.send() → queues write
   d. Pending writes drained after handler returns
   e. Submits next read

6. Connection closed
   a. Transition to closed state
   b. Remove from Slab
   c. Call ws_handler.on_close()
```

---

## Threading Model

```
┌──────────────────────────────────────┐
│         main.rs                      │
│  - Initialize router, handlers       │
│  - Call server::start()              │
└─────────────┬────────────────────────┘
              │
              ▼
    ┌─────────────────────────┐
    │ server::start()         │
    │ (creates N listeners)   │
    └────────┬────────────────┘
             │
   ┌─────────┴─────────┬─────────────┐
   │                   │             │
   ▼                   ▼             ▼
┌──────────┐ ┌──────────────┐ ┌──────────┐
│ Thread 0 │ │  Thread 1    │ │ Thread N │
│ ConnMgr  │ │  ConnMgr     │ │  ConnMgr │
│ (Linux)  │ │  (Linux)     │ │  (Linux) │
│          │ │              │ │          │
│ Accept   │ │  Accept      │ │  Accept  │
│ Read/Wr  │ │  Read/Wr     │ │  Read/Wr │
│ Dispatch │ │  Dispatch    │ │ Dispatch │
└──────────┘ └──────────────┘ └──────────┘
    │             │                │
    │ (each has its own io_uring)  │
    │             │                │
    └─────────────┴────────────────┘
         Shared HttpHandler + WsHandler
         (Arc<Impl> passed to each thread)
```

**Key characteristics:**
- Each thread owns a separate io_uring instance
- All threads listen on the same socket (SO_REUSEPORT allows this)
- HttpHandler + WsHandler shared via Arc (must be Send + Sync)
- No global locks; each connection pinned to one thread

---

## Logging Architecture

The project uses the `tracing` crate for structured event logging:

| Component | Log Level | Events |
|-----------|-----------|--------|
| `main.rs` | info | Server startup, WS connection open/close |
| `net/server.rs` | info | Thread spawn, listener creation |
| `net/conn_manager.rs` | error, warn | I/O failures, missing upgrade keys |
| `protocol/http.rs` | debug | HTTP header parsing |

**Subscriber:** Optional `tracing-subscriber` (default feature; library consumers can disable).

---

## Feature Flags

| Flag | Default | Purpose |
|------|---------|---------|
| `tracing-subscriber` | Yes | Optional: includes tracing subscriber for binary logging. Library consumers can disable via `default-features = false`. |

---

## Extension Points

### Custom HTTP Handler

```rust
use minato::net::handler::{HttpHandler, HttpAction};
use minato::protocol::http::HttpRequest;

struct MyHandler;

impl HttpHandler for MyHandler {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/api/users/:id") => {
                let id = request.params["id"].clone();
                HttpAction::Response(/* build response */)
            }
            _ => HttpAction::Response(HttpResponse::not_found(request)),
        }
    }
}
```

### Custom WebSocket Handler

```rust
use minato::net::handler::{WsHandler, WsSender};
use std::sync::Mutex;
use std::collections::HashMap;

struct MyWsHandler {
    senders: Mutex<HashMap<usize, Box<dyn WsSender>>>,
}

impl WsHandler for MyWsHandler {
    fn on_open(&self, sender: Box<dyn WsSender>) {
        self.senders.lock().unwrap().insert(sender.conn_id(), sender);
    }

    fn on_message(&self, conn_id: usize, message: &Message) {
        // Echo back, or broadcast, or process...
    }

    fn on_close(&self, conn_id: usize) {
        self.senders.lock().unwrap().remove(&conn_id);
    }
}
```

### Custom Router

Use `adapter/matchit_router.rs` or implement `HttpHandler` directly:

```rust
let router = MatchitHttpAdapter::new()
    .insert("GET", "/health", |_, req| {
        HttpAction::Response(HttpResponse::ok(req).text("ok"))
    })
    .insert("GET", "/users/{id}", |_, req| {
        let id = req.params.get("id").unwrap();
        // custom logic
    });
```

---

## Known Limitations & Future Work

1. **Linux-only (io_uring):** Currently requires Linux 5.1+. macOS/Windows require alternative async runtime.
2. **HTTP/1.1 only:** No HTTP/2 or HTTP/3 support yet.
3. **No TLS/SSL:** Raw TCP sockets; would need rustls or openssl integration.
4. **Single-service:** Designed as a library, not a distributed system.
5. **No persistence:** No built-in database or message queue integration.

---

## Dependencies Overview

- **Socket/IO:** `socket2`, `libc`, `io-uring`
- **Parsing:** `httparse`, `websocket-codec`
- **Routing:** `matchit` (radix tree)
- **Crypto:** `sha1_smol`, `base64`
- **Memory:** `slab` (pre-allocated ID → object mapping)
- **Utilities:** `bytes`, `tokio-util`
- **Logging:** `tracing`, `tracing-subscriber` (optional)

---

## Performance Characteristics

- **Connection Overhead:** O(1) per connection (slab-allocated)
- **Request Latency:** Single-digit microseconds (zero-copy parsing + async I/O)
- **Memory Usage:** Minimal; slab + fixed buffer pools
- **Scalability:** Limited by kernel file descriptor limits (typically 65K+)
- **CPU Efficiency:** Non-blocking I/O reduces context switching

---

## Testing

Unit tests are co-located with modules:
- `protocol/http.rs::tests` — HTTP parsing edge cases
- `protocol/ws.rs::tests` — WebSocket frame codec
- `net/conn.rs::tests` — Connection state machine
- `adapter/matchit_router.rs::tests` — Router path matching

Run with: `cargo test`

---

## Development

**Build:** `cargo build`
**Run (Linux only):** `cargo run`
**Test:** `cargo test`
**Docs:** `cargo doc --open`

See `main.rs` for a working example server with echo WebSocket handler and HTTP routing.
