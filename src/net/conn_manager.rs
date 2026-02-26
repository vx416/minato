#[cfg(target_os = "linux")]
use super::conn::{Connection, ConnectionAction, ConnectionState};
#[cfg(target_os = "linux")]
use super::handler::{HttpAction, HttpHandler, WsHandler, WsSender};
#[cfg(target_os = "linux")]
use crate::protocol::ws::encode_ws_frame;
#[cfg(target_os = "linux")]
use crate::queue::MpscQueue;
#[cfg(target_os = "linux")]
use crate::runtime::io_uring::{IoUringConfig, IoUringRuntime, OpContext, OpType};
#[cfg(target_os = "linux")]
use slab::Slab;
#[cfg(target_os = "linux")]
use std::io;
#[cfg(target_os = "linux")]
use std::os::fd::AsRawFd;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "linux")]
use std::sync::Arc;
#[cfg(target_os = "linux")]
use websocket_codec::Message;

/// Shared pending-writes queue: (conn_id, data_bytes).
#[cfg(target_os = "linux")]
pub type PendingWrites = Arc<dyn MpscQueue<(usize, Vec<u8>)>>;

/// Sentinel conn_id for eventfd wakeup completions.
#[cfg(target_os = "linux")]
const WAKEUP_CONN_ID: i64 = -2;

/// WsSender implementation that encodes WS frames, pushes to the shared queue,
/// and signals the event loop via eventfd.
#[cfg(target_os = "linux")]
pub struct WsSenderImpl {
    id: usize,
    pending_writes: PendingWrites,
    wakeup_fd: std::os::unix::io::RawFd,
}

#[cfg(target_os = "linux")]
impl WsSenderImpl {
    /// Signal the event loop to drain pending writes.
    fn wake(&self) {
        let val: u64 = 1;
        unsafe {
            libc::write(
                self.wakeup_fd,
                &val as *const u64 as *const libc::c_void,
                8,
            );
        }
    }
}

#[cfg(target_os = "linux")]
impl WsSender for WsSenderImpl {
    fn send(&self, message: &Message) {
        let encoded = encode_ws_frame(message);
        self.pending_writes.push(self.id, (self.id, encoded));
        self.wake();
    }

    fn close(&self) {
        use crate::protocol::ws::close_message;
        let close = close_message(Some(1000), "");
        let encoded = encode_ws_frame(&close);
        self.pending_writes.push(self.id, (self.id, encoded));
        self.wake();
    }

    fn conn_id(&self) -> usize {
        self.id
    }
}

#[cfg(target_os = "linux")]
pub struct ConnManager {
    connections: Slab<Connection>,
    io_uring_runtime: IoUringRuntime,
    shutdown: Arc<AtomicBool>,
    tcp_listener: std::net::TcpListener,
    pending_writes: PendingWrites,
    next_generation: u64,
    wakeup_fd: std::os::unix::io::RawFd,
}

#[cfg(target_os = "linux")]
impl ConnManager {
    pub fn new(
        io_uring_config: IoUringConfig,
        tcp_listener: std::net::TcpListener,
        pending_writes: PendingWrites,
    ) -> io::Result<Self> {
        let io_uring_runtime = IoUringRuntime::with_config(io_uring_config)?;

        let wakeup_fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK) };
        if wakeup_fd < 0 {
            return Err(io::Error::last_os_error());
        }

        Ok(ConnManager {
            connections: Slab::new(),
            io_uring_runtime,
            shutdown: Arc::new(AtomicBool::new(false)),
            tcp_listener,
            pending_writes,
            next_generation: 1,
            wakeup_fd,
        })
    }

    pub fn close(&mut self) {
        let fd = self.tcp_listener.as_raw_fd();
        let _ = self.io_uring_runtime.submit_close(fd);
        self.shutdown.store(true, Ordering::SeqCst);
    }

    /// Main event loop: accept, read, write via io_uring, dispatch to handlers
    pub fn run(&mut self, http_handler: &dyn HttpHandler, ws_handler: &dyn WsHandler) {
        let listener_fd = self.tcp_listener.as_raw_fd();
        self.io_uring_runtime
            .submit_accept(listener_fd)
            .expect("Failed to submit initial accept");

        // Submit initial eventfd read so external thread writes wake the loop
        self.submit_wakeup_read()
            .expect("Failed to submit initial wakeup read");

        // Fallback timeout for shutdown checks (eventfd is the primary wakeup)
        let _ = self.io_uring_runtime.submit_timeout(100_000_000); // 100ms

        tracing::info!("ConnManager event loop started");

        while !self.shutdown.load(Ordering::SeqCst) {
            let completions = match self.io_uring_runtime.wait_completions(1) {
                Ok(c) => c,
                Err(e) => {
                    tracing::error!(error = %e, "wait_completions error");
                    continue;
                }
            };

            for completion in completions {
                match completion.op_type {
                    OpType::Accept => {
                        if !completion.is_success() {
                            tracing::error!(error = ?completion.error(), "Accept failed");
                            continue;
                        }

                        let new_fd =
                            completion.result_size as std::os::unix::io::RawFd;
                        let generation = self.next_generation;
                        self.next_generation += 1;
                        match Connection::new_from_fd(new_fd, generation) {
                            Ok(conn) => {
                                if let Err(e) = self.add_connection(conn) {
                                    tracing::error!(error = %e, "Failed to add connection");
                                }
                            }
                            Err(e) => {
                                tracing::error!(error = %e, "Failed to create connection from fd");
                            }
                        }

                        // Re-submit accept for the next connection
                        if let Err(e) =
                            self.io_uring_runtime.submit_accept(listener_fd)
                        {
                            tracing::error!(error = %e, "Failed to re-submit accept");
                        }
                    }

                    OpType::Read => {
                        let conn_id = match completion.conn_id {
                            Some(WAKEUP_CONN_ID) => {
                                // eventfd wakeup: drain pending writes and re-arm
                                self.drain_pending_writes();
                                let _ = self.submit_wakeup_read();
                                continue;
                            }
                            Some(id) if id >= 0 => id as usize,
                            _ => continue,
                        };

                        // Skip stale completions from connections that were
                        // already removed (slab slot may have been reused)
                        if !self.connections.contains(conn_id)
                            || self.connections[conn_id].generation() != completion.generation
                        {
                            continue;
                        }

                        if !completion.is_success() {
                            self.remove_connection(conn_id, ws_handler);
                            continue;
                        }

                        // Check for EOF (0 bytes read)
                        if let Some(0) = completion.bytes() {
                            self.remove_connection(conn_id, ws_handler);
                            continue;
                        }

                        if let Some(data) = completion.valid_data() {
                            // Feed data into the connection state machine
                            let data_owned = data.to_vec();
                            let actions =
                                self.connections[conn_id].on_data(&data_owned);

                            self.process_actions(
                                conn_id,
                                actions,
                                http_handler,
                                ws_handler,
                            );
                        }

                        // Drain any writes queued by handlers
                        self.drain_pending_writes();
                    }

                    OpType::Write => {
                        let conn_id = match completion.conn_id {
                            Some(id) if id >= 0 => id as usize,
                            _ => continue,
                        };

                        // Skip stale completions from connections that were
                        // already removed (slab slot may have been reused)
                        if !self.connections.contains(conn_id)
                            || self.connections[conn_id].generation() != completion.generation
                        {
                            continue;
                        }

                        if !completion.is_success() {
                            self.remove_connection(conn_id, ws_handler);
                            continue;
                        }

                        // Check if this write completed the WS upgrade (101 response sent)
                        if matches!(
                            self.connections[conn_id].state(),
                            ConnectionState::UpgradingWebSocket { .. }
                        ) {
                            // 101 response sent successfully — transition to WS
                            self.connections[conn_id].complete_upgrade();

                            // Submit the first read for incoming WS frames
                            if let Err(e) = self.submit_read(conn_id, 8192) {
                                tracing::error!(conn_id, error = %e, "Failed to submit initial WS read");
                            }

                            // Create WsSender and call on_open
                            let sender = Box::new(WsSenderImpl {
                                id: conn_id,
                                pending_writes: Arc::clone(&self.pending_writes),
                                wakeup_fd: self.wakeup_fd,
                            });
                            ws_handler.on_open(sender);

                            // Drain any writes queued by on_open
                            self.drain_pending_writes();
                        } else if self.connections.contains(conn_id)
                            && !self.connections[conn_id].is_ws_active()
                        {
                            // HTTP keep-alive: submit next read for the next request.
                            // WS connections manage their own reads via NeedMoreData,
                            // so we must NOT submit extra reads here — multiple
                            // concurrent reads on the same fd corrupt frame parsing.
                            if let Err(e) = self.submit_read(conn_id, 8192) {
                                tracing::error!(conn_id, error = %e, "Failed to submit read after write");
                            }
                        }
                    }

                    _ => {
                        // Timeout or other: fallback drain + re-arm timeout
                        self.drain_pending_writes();
                        let _ = self.io_uring_runtime.submit_timeout(100_000_000); // 100ms
                    }
                }
            }
        }
    }

    /// Process a list of ConnectionActions for a given connection
    fn process_actions(
        &mut self,
        conn_id: usize,
        actions: Vec<ConnectionAction>,
        http_handler: &dyn HttpHandler,
        ws_handler: &dyn WsHandler,
    ) {
        for action in actions {
            if !self.connections.contains(conn_id) {
                break;
            }

            match action {
                ConnectionAction::NeedMoreData(size) => {
                    if let Err(e) = self.submit_read(conn_id, size) {
                        tracing::error!(conn_id, error = %e, "Failed to submit read");
                    }
                }

                ConnectionAction::HttpRequestReady(request) => {
                    let http_action =
                        http_handler.on_request(conn_id, &request);

                    match http_action {
                        HttpAction::Response(response) => {
                            let bytes = response.to_bytes();
                            if let Err(e) = self.submit_write(conn_id, bytes) {
                                tracing::error!(conn_id, error = %e, "Failed to submit HTTP response write");
                            }
                            // Reset to awaiting for keep-alive
                            self.connections[conn_id].reset_to_awaiting();
                        }

                        HttpAction::UpgradeWebSocket => {
                            // Build the 101 response; prepare_upgrade transitions
                            // state to UpgradingWebSocket
                            let upgrade_bytes =
                                self.connections[conn_id].prepare_upgrade(&request);
                            if let Some(response_bytes) = upgrade_bytes {
                                if let Err(e) =
                                    self.submit_write(conn_id, response_bytes)
                                {
                                    tracing::error!(conn_id, error = %e, "Failed to submit upgrade write");
                                }
                            } else {
                                tracing::warn!(conn_id, "Upgrade requested but no Sec-WebSocket-Key");
                                self.remove_connection(conn_id, ws_handler);
                            }
                        }

                        HttpAction::Close => {
                            self.remove_connection(conn_id, ws_handler);
                        }
                    }
                }

                ConnectionAction::SendData(data) => {
                    if let Err(e) = self.submit_write(conn_id, data) {
                        tracing::error!(conn_id, error = %e, "Failed to submit data write");
                    }
                }

                ConnectionAction::UpgradeToWebSocket(data) => {
                    if let Err(e) = self.submit_write(conn_id, data) {
                        tracing::error!(conn_id, error = %e, "Failed to submit upgrade write");
                    }
                }

                ConnectionAction::WsFrameReady(message) => {
                    ws_handler.on_message(conn_id, &message);
                    // Drain writes after handler call
                    self.drain_pending_writes();
                }

                ConnectionAction::Close => {
                    self.remove_connection(conn_id, ws_handler);
                }
            }
        }
    }

    fn add_connection(&mut self, conn: Connection) -> io::Result<usize> {
        let entry = self.connections.vacant_entry();
        let conn_id = entry.key();
        entry.insert(conn);

        self.submit_read(conn_id, 8192)?;
        Ok(conn_id)
    }

    /// Submit an io_uring read on the eventfd so completions wake the loop.
    fn submit_wakeup_read(&mut self) -> io::Result<()> {
        let op_ctx = OpContext {
            conn_id: WAKEUP_CONN_ID,
            generation: 0,
            op_type: OpType::Read,
            data: vec![0u8; 8], // eventfd always reads 8 bytes (u64)
        };
        self.io_uring_runtime.submit_op(self.wakeup_fd, op_ctx, 0)
    }

    fn submit_read(&mut self, conn_id: usize, size: usize) -> io::Result<()> {
        let fd = self.connections[conn_id].get_raw_fd();
        let generation = self.connections[conn_id].generation();
        let op_ctx = OpContext {
            conn_id: conn_id as i64,
            generation,
            data: vec![0u8; size],
            op_type: OpType::Read,
        };
        self.io_uring_runtime.submit_op(fd, op_ctx, 0)
    }

    fn submit_write(&mut self, conn_id: usize, data: Vec<u8>) -> io::Result<()> {
        let fd = self.connections[conn_id].get_raw_fd();
        let generation = self.connections[conn_id].generation();
        let op_ctx = OpContext {
            conn_id: conn_id as i64,
            generation,
            data,
            op_type: OpType::Write,
        };
        self.io_uring_runtime.submit_op(fd, op_ctx, 0)
    }

    /// Drain pending writes from the shared queue and submit them to io_uring.
    /// Flushes the SQ to the kernel when it approaches capacity to avoid overflow.
    fn drain_pending_writes(&mut self) {
        let mut writes = Vec::new();
        self.pending_writes.drain_to(-1, &mut writes);
        for (conn_id, data) in writes {
            if self.connections.contains(conn_id) {
                // Flush SQ before it overflows
                if self.io_uring_runtime.sq_is_full() {
                    let _ = self.io_uring_runtime.submit();
                }
                if let Err(e) = self.submit_write(conn_id, data) {
                    tracing::error!(conn_id, error = %e, "Failed to submit drained write");
                }
            }
        }
    }

    fn remove_connection(&mut self, conn_id: usize, ws_handler: &dyn WsHandler) {
        if !self.connections.contains(conn_id) {
            return;
        }

        let state = self.connections[conn_id].state();
        let was_ws = matches!(
            state,
            ConnectionState::WebSocketActive | ConnectionState::Closing
        );
        self.connections[conn_id].close();
        self.connections.remove(conn_id);

        if was_ws {
            ws_handler.on_close(conn_id);
            // Drain any writes queued by on_close
            self.drain_pending_writes();
        }
    }
}

#[cfg(target_os = "linux")]
impl Drop for ConnManager {
    fn drop(&mut self) {
        unsafe { libc::close(self.wakeup_fd) };
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::protocol::http::{HttpRequest, HttpResponse};
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::AtomicUsize;
    use std::thread;
    use std::time::Duration;

    /// Simple HttpHandler for testing: returns 200 OK, or upgrades on /ws
    struct TestHttpHandler;

    impl HttpHandler for TestHttpHandler {
        fn on_request(&self, _conn_id: usize, request: &HttpRequest) -> HttpAction {
            if let Some(upgrade) = request.header("upgrade") {
                if upgrade.eq_ignore_ascii_case("websocket") {
                    return HttpAction::UpgradeWebSocket;
                }
            }
            let response = HttpResponse::ok(request).text("OK");
            HttpAction::Response(response)
        }
    }

    /// Simple WsHandler for testing: tracks open/close/message counts
    struct TestWsHandler {
        open_count: AtomicUsize,
        message_count: AtomicUsize,
        close_count: AtomicUsize,
    }

    impl TestWsHandler {
        fn new() -> Self {
            Self {
                open_count: AtomicUsize::new(0),
                message_count: AtomicUsize::new(0),
                close_count: AtomicUsize::new(0),
            }
        }
    }

    impl WsHandler for TestWsHandler {
        fn on_open(&self, _sender: Box<dyn WsSender>) {
            self.open_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }

        fn on_message(&self, _conn_id: usize, _message: &Message) {
            self.message_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }

        fn on_close(&self, _conn_id: usize) {
            self.close_count
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[test]
    fn test_conn_manager_http_request() {
        let listener =
            TcpListener::bind("127.0.0.1:0").expect("Failed to bind");
        let addr = listener.local_addr().unwrap();

        let config = IoUringConfig {
            sq_poll: false,
            ..IoUringConfig::default()
        };
        let mut manager =
            ConnManager::new(
                config,
                listener,
                Arc::new(crate::queue::RingBuffer::new(4096, 256)),
            ).expect("Failed to create ConnManager");

        let http_handler = TestHttpHandler;
        let ws_handler = TestWsHandler::new();

        // Run manager in a thread
        let shutdown = Arc::clone(&manager.shutdown);
        let manager_thread = thread::spawn(move || {
            manager.run(&http_handler, &ws_handler);
        });

        // Give the manager time to start
        thread::sleep(Duration::from_millis(100));

        // Connect and send HTTP request
        let mut client = TcpStream::connect(addr).expect("Failed to connect");
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        let request = "GET /test HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n";
        client.write_all(request.as_bytes()).unwrap();

        // Read response
        let mut response = vec![0u8; 4096];
        let n = client.read(&mut response).unwrap();
        let response_str = String::from_utf8_lossy(&response[..n]);

        assert!(
            response_str.contains("200 OK"),
            "Expected 200 OK in response: {}",
            response_str
        );
        assert!(
            response_str.contains("OK"),
            "Expected body 'OK' in response: {}",
            response_str
        );

        // Shutdown
        drop(client);
        shutdown.store(true, Ordering::SeqCst);
        // The thread will exit on next wait_completions timeout/error
    }

    #[test]
    fn test_conn_manager_ws_upgrade() {
        let listener =
            TcpListener::bind("127.0.0.1:0").expect("Failed to bind");
        let addr = listener.local_addr().unwrap();

        let config = IoUringConfig {
            sq_poll: false,
            ..IoUringConfig::default()
        };
        let mut manager =
            ConnManager::new(
                config,
                listener,
                Arc::new(crate::queue::RingBuffer::new(4096, 256)),
            ).expect("Failed to create ConnManager");

        let http_handler = TestHttpHandler;
        let ws_handler = TestWsHandler::new();

        let shutdown = Arc::clone(&manager.shutdown);
        let manager_thread = thread::spawn(move || {
            manager.run(&http_handler, &ws_handler);
        });

        thread::sleep(Duration::from_millis(100));

        let mut client = TcpStream::connect(addr).expect("Failed to connect");
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        // Send WebSocket upgrade request
        let request = "GET /ws HTTP/1.1\r\n\
                       Host: localhost\r\n\
                       Upgrade: websocket\r\n\
                       Connection: Upgrade\r\n\
                       Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
                       Sec-WebSocket-Version: 13\r\n\
                       Content-Length: 0\r\n\r\n";
        client.write_all(request.as_bytes()).unwrap();

        // Read 101 response
        let mut response = vec![0u8; 4096];
        let n = client.read(&mut response).unwrap();
        let response_str = String::from_utf8_lossy(&response[..n]);

        assert!(
            response_str.contains("101 Switching Protocols"),
            "Expected 101 in response: {}",
            response_str
        );
        assert!(
            response_str.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="),
            "Expected correct accept key in response: {}",
            response_str
        );

        // Shutdown
        drop(client);
        shutdown.store(true, Ordering::SeqCst);
    }
}
