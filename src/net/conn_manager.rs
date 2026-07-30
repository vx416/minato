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
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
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
    /// Shared flag to coalesce eventfd wakes.
    /// When true, a wake is already pending — skip the syscall.
    wake_pending: Arc<AtomicBool>,
}

#[cfg(target_os = "linux")]
impl WsSenderImpl {
    /// Signal the event loop to drain pending writes.
    /// Uses an AtomicBool to coalesce multiple wakes into a single eventfd
    /// syscall — if a wake is already pending, the syscall is skipped.
    fn wake(&self) {
        // swap returns the previous value; if it was already true, someone
        // else already signaled and we can skip the syscall.
        if self.wake_pending.swap(true, Ordering::Release) {
            return;
        }
        let val: u64 = 1;
        unsafe {
            libc::write(self.wakeup_fd, &val as *const u64 as *const libc::c_void, 8);
        }
    }
}

#[cfg(target_os = "linux")]
impl WsSender for WsSenderImpl {
    fn send(&self, message: &Message) {
        let encoded = encode_ws_frame(message);
        self.wake();
        self.pending_writes.push(self.id, (self.id, encoded));
        self.wake();
    }

    fn close(&self) {
        use crate::protocol::ws::close_message;
        let close = close_message(Some(1000), "");
        let encoded = encode_ws_frame(&close);
        self.wake();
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
    /// Shared with WsSenderImpl to coalesce eventfd wakes.
    wake_pending: Arc<AtomicBool>,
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
            wake_pending: Arc::new(AtomicBool::new(false)),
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

        loop {
            if self.shutdown.load(Ordering::SeqCst) {
                // Drain any remaining writes so in-flight messages are not lost.
                self.drain_pending_writes();
                break;
            }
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

                        let new_fd = completion.result_size as std::os::unix::io::RawFd;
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
                        if let Err(e) = self.io_uring_runtime.submit_accept(listener_fd) {
                            tracing::error!(error = %e, "Failed to re-submit accept");
                        }
                    }

                    OpType::Read => {
                        let conn_id = match completion.conn_id {
                            Some(WAKEUP_CONN_ID) => {
                                // eventfd wakeup: clear the coalescing flag so
                                // new sends will trigger another eventfd write,
                                // then drain all queued writes.
                                self.wake_pending.store(false, Ordering::Release);
                                self.drain_pending_writes();
                                if let Err(e) = self.submit_wakeup_read() {
                                    tracing::error!(error = %e, "Failed to re-arm eventfd read");
                                }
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
                            let actions = self.connections[conn_id].on_data(&data_owned);

                            self.process_actions(conn_id, actions, http_handler, ws_handler);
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
                                wake_pending: Arc::clone(&self.wake_pending),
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
                    let http_action = http_handler.on_request(conn_id, &request);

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
                            let upgrade_bytes = self.connections[conn_id].prepare_upgrade(&request);
                            if let Some(response_bytes) = upgrade_bytes {
                                if let Err(e) = self.submit_write(conn_id, response_bytes) {
                                    tracing::error!(conn_id, error = %e, "Failed to submit upgrade write");
                                }
                            } else {
                                tracing::warn!(
                                    conn_id,
                                    "Upgrade requested but no Sec-WebSocket-Key"
                                );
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
    ///
    /// Must flush the SQ after pushing SQEs — otherwise the eventfd read
    /// re-armed by the caller may fail to be submitted (SQ full), causing
    /// the event loop to miss all subsequent wakeups.
    fn drain_pending_writes(&mut self) {
        let mut writes = Vec::new();
        self.pending_writes.drain_to(-1, &mut writes);
        if writes.is_empty() {
            return;
        }
        for (conn_id, data) in writes {
            if self.connections.contains(conn_id) {
                if let Err(e) = self.submit_write(conn_id, data) {
                    tracing::error!(conn_id, error = %e, "Failed to submit drained write");
                }
            }
        }
        let _ = self.io_uring_runtime.submit();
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
        let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind");
        let addr = listener.local_addr().unwrap();

        let config = IoUringConfig {
            sq_poll: false,
            ..IoUringConfig::default()
        };
        let mut manager = ConnManager::new(
            config,
            listener,
            Arc::new(crate::queue::RingBuffer::new(4096)),
        )
        .expect("Failed to create ConnManager");

        let http_handler = TestHttpHandler;
        let ws_handler = TestWsHandler::new();

        // Run manager in a thread
        let shutdown = Arc::clone(&manager.shutdown);
        let _manager_thread = thread::spawn(move || {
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

    /// Multiple threads write to the same WS connection concurrently.
    /// Messages may arrive out of order, but every message must be
    /// delivered exactly once with correct content.
    #[test]
    fn test_concurrent_ws_writes_same_conn() {
        use crate::protocol::ws::text_message;
        use std::collections::HashMap;
        use std::sync::Mutex;

        let n_threads = 8;
        let n_messages_per_thread = 100;

        // WsHandler that stores the sender so writer threads can grab it
        struct SenderStashHandler {
            sender: Mutex<Option<Arc<dyn WsSender>>>,
        }

        impl WsHandler for SenderStashHandler {
            fn on_open(&self, sender: Box<dyn WsSender>) {
                *self.sender.lock().unwrap() = Some(Arc::from(sender));
            }
            fn on_message(&self, _conn_id: usize, _message: &Message) {}
            fn on_close(&self, _conn_id: usize) {
                *self.sender.lock().unwrap() = None;
            }
        }

        let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind");
        let addr = listener.local_addr().unwrap();

        let config = IoUringConfig {
            sq_poll: false,
            ..IoUringConfig::default()
        };
        let ws_handler = Arc::new(SenderStashHandler {
            sender: Mutex::new(None),
        });
        let ws_handler_ref = Arc::clone(&ws_handler);

        let mut manager = ConnManager::new(
            config,
            listener,
            Arc::new(crate::queue::RingBuffer::new(4096)),
        )
        .expect("Failed to create ConnManager");
        let shutdown = Arc::clone(&manager.shutdown);

        let manager_thread = thread::spawn(move || {
            let http_handler = TestHttpHandler;
            manager.run(&http_handler, ws_handler_ref.as_ref());
        });

        thread::sleep(Duration::from_millis(100));

        // --- establish WS connection via raw TCP handshake ---
        let mut client = TcpStream::connect(addr).expect("Failed to connect");
        client
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();

        let upgrade_req = "GET /ws HTTP/1.1\r\n\
                           Host: localhost\r\n\
                           Upgrade: websocket\r\n\
                           Connection: Upgrade\r\n\
                           Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
                           Sec-WebSocket-Version: 13\r\n\
                           Content-Length: 0\r\n\r\n";
        client.write_all(upgrade_req.as_bytes()).unwrap();

        let mut resp_buf = vec![0u8; 4096];
        let n = client.read(&mut resp_buf).unwrap();
        let resp = String::from_utf8_lossy(&resp_buf[..n]);
        assert!(
            resp.contains("101 Switching Protocols"),
            "Expected 101: {}",
            resp
        );

        // Wait for on_open to fire
        thread::sleep(Duration::from_millis(100));
        let sender = ws_handler
            .sender
            .lock()
            .unwrap()
            .clone()
            .expect("sender should be set after on_open");

        // --- spawn writer threads: all write to the SAME connection ---
        let barrier = Arc::new(std::sync::Barrier::new(n_threads + 1));
        let mut handles = Vec::new();
        for tid in 0..n_threads {
            let sender = Arc::clone(&sender);
            let barrier = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                barrier.wait();
                for i in 0..n_messages_per_thread {
                    let msg = text_message(&format!("t{}-m{}", tid, i));
                    sender.send(&msg);
                }
            }));
        }
        barrier.wait(); // release all writers

        // --- read all frames from client side ---
        let total_expected = n_threads * n_messages_per_thread;
        let mut received: Vec<String> = Vec::with_capacity(total_expected);
        let mut buf = vec![0u8; 65536];
        let mut pending = Vec::<u8>::new();

        while received.len() < total_expected {
            let n = client.read(&mut buf).expect("read failed");
            if n == 0 {
                break;
            }
            pending.extend_from_slice(&buf[..n]);

            // Parse WS frames out of pending buffer.
            // Server sends unmasked text frames: [0x81, len, payload...]
            while pending.len() >= 2 {
                let payload_len;
                let header_len;
                let b1 = pending[1] & 0x7F;
                if b1 <= 125 {
                    payload_len = b1 as usize;
                    header_len = 2;
                } else if b1 == 126 {
                    if pending.len() < 4 {
                        break;
                    }
                    payload_len = u16::from_be_bytes([pending[2], pending[3]]) as usize;
                    header_len = 4;
                } else {
                    // 127: 8-byte extended length (not expected in this test)
                    panic!("unexpected 64-bit length frame");
                }

                let frame_len = header_len + payload_len;
                if pending.len() < frame_len {
                    break;
                }

                let payload = String::from_utf8(pending[header_len..frame_len].to_vec())
                    .expect("invalid utf8 in frame");
                received.push(payload);
                pending.drain(..frame_len);
            }
        }

        // --- verify: all messages present, correct content ---
        assert_eq!(
            received.len(),
            total_expected,
            "expected {} messages, got {}",
            total_expected,
            received.len()
        );

        // Group by thread id and verify per-thread message set
        let mut per_thread: HashMap<usize, Vec<usize>> = HashMap::new();
        for msg in &received {
            // format: "t{tid}-m{seq}"
            let parts: Vec<&str> = msg.split('-').collect();
            let tid: usize = parts[0][1..].parse().expect("bad tid");
            let seq: usize = parts[1][1..].parse().expect("bad seq");
            per_thread.entry(tid).or_default().push(seq);
        }

        assert_eq!(
            per_thread.len(),
            n_threads,
            "expected messages from {} threads, got {}",
            n_threads,
            per_thread.len()
        );

        for tid in 0..n_threads {
            let mut seqs = per_thread.get(&tid).unwrap().clone();
            seqs.sort();
            let expected: Vec<usize> = (0..n_messages_per_thread).collect();
            assert_eq!(
                seqs, expected,
                "thread {} missing or duplicate messages",
                tid
            );
        }

        // Shutdown
        drop(client);
        shutdown.store(true, Ordering::SeqCst);
        let _ = manager_thread.join();
    }

    #[test]
    fn test_conn_manager_ws_upgrade() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind");
        let addr = listener.local_addr().unwrap();

        let config = IoUringConfig {
            sq_poll: false,
            ..IoUringConfig::default()
        };
        let mut manager = ConnManager::new(
            config,
            listener,
            Arc::new(crate::queue::RingBuffer::new(4096)),
        )
        .expect("Failed to create ConnManager");

        let http_handler = TestHttpHandler;
        let ws_handler = TestWsHandler::new();

        let shutdown = Arc::clone(&manager.shutdown);
        let _manager_thread = thread::spawn(move || {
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
