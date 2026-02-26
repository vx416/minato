// implementation: examples-i18n-benchmark_task_3
//
// Criterion benchmark: WebSocket server performance.
//
// Groups:
//   - ws_single_conn:  1 connection, 100 ping/pong round-trips
//   - ws_multi_conn:  10 connections, 100 ping/pong round-trips each
//   - ws_broadcast:   10 connections, 10 threads each push 100 messages
//                     via WsSender concurrently (true MPSC contention)
//
// Compares:
//   - axum (epoll/tokio) — cross-platform baseline
//   - minato_ringbuf (io_uring + RingBuffer queue) — Linux only
//   - minato_mutex (io_uring + MutexVec queue) — Linux only

use criterion::{criterion_group, criterion_main, Criterion};
use futures_util::{SinkExt, StreamExt};

type WsSink = futures_util::stream::SplitSink<
    tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    tungstenite::Message,
>;
type WsStream = futures_util::stream::SplitStream<
    tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
>;

// ---------------------------------------------------------------------------
// Axum echo WS server
// ---------------------------------------------------------------------------

fn start_axum_echo_server() -> std::net::SocketAddr {
    use std::net::TcpListener;

    let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind");
    let addr = listener.local_addr().unwrap();

    std::thread::spawn(move || {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async move {
            use axum::{
                extract::ws::{Message, WebSocket, WebSocketUpgrade},
                response::IntoResponse,
                routing::get,
                Router,
            };

            async fn ws_handler(ws: WebSocketUpgrade) -> impl IntoResponse {
                ws.on_upgrade(handle_socket)
            }

            async fn handle_socket(mut socket: WebSocket) {
                while let Some(Ok(msg)) = socket.recv().await {
                    match msg {
                        Message::Text(_) | Message::Binary(_) => {
                            if socket.send(msg).await.is_err() {
                                break;
                            }
                        }
                        Message::Close(_) => break,
                        _ => {}
                    }
                }
            }

            let app = Router::new().route("/", get(ws_handler));
            let listener = tokio::net::TcpListener::from_std(listener).unwrap();
            axum::serve(listener, app).await.unwrap();
        });
    });

    std::thread::sleep(std::time::Duration::from_millis(50));
    addr
}

// ---------------------------------------------------------------------------
// minato echo server (Linux only)
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn start_minato_echo_server(
    pending_writes: std::sync::Arc<dyn minato::queue::MpscQueue<(usize, Vec<u8>)>>,
) -> std::net::SocketAddr {
    use minato::adapter::matchit_router::MatchitHttpAdapter;
    use minato::net::conn_manager::ConnManager;
    use minato::net::handler::{HttpAction, WsHandler, WsSender};
    use minato::net::server::{create_listeners, ServerConfig};
    use minato::protocol::http::HttpResponse;
    use minato::protocol::ws::text_message;
    use minato::runtime::io_uring::IoUringConfig;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use websocket_codec::Message;

    let tmp_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = tmp_listener.local_addr().unwrap();
    drop(tmp_listener);

    let config = ServerConfig {
        addr,
        num_threads: 1,
        io_uring_config: IoUringConfig {
            sq_poll: false,
            ..IoUringConfig::default()
        },
    };

    let router = MatchitHttpAdapter::new().insert("GET", "/", |_conn_id, req| {
        if let Some(upgrade) = req.header("upgrade") {
            if upgrade.eq_ignore_ascii_case("websocket") {
                return HttpAction::UpgradeWebSocket;
            }
        }
        HttpAction::Response(HttpResponse::ok(req).text("ws endpoint"))
    });

    struct EchoWsHandler {
        senders: Mutex<HashMap<usize, Box<dyn WsSender>>>,
    }

    impl WsHandler for EchoWsHandler {
        fn on_open(&self, sender: Box<dyn WsSender>) {
            let id = sender.conn_id();
            self.senders.lock().unwrap().insert(id, sender);
        }
        fn on_message(&self, conn_id: usize, message: &Message) {
            let senders = self.senders.lock().unwrap();
            if let Some(sender) = senders.get(&conn_id) {
                let echo = text_message(&String::from_utf8_lossy(message.data()));
                sender.send(&echo);
            }
        }
        fn on_close(&self, conn_id: usize) {
            self.senders.lock().unwrap().remove(&conn_id);
        }
    }

    let router = Arc::new(router);
    let ws_handler = Arc::new(EchoWsHandler {
        senders: Mutex::new(HashMap::new()),
    });

    let listeners = create_listeners(&config).expect("Failed to create listeners");

    for listener in listeners {
        let io_uring_config = config.io_uring_config.clone();
        let http_h = Arc::clone(&router);
        let ws_h = Arc::clone(&ws_handler);
        let pw = Arc::clone(&pending_writes);

        std::thread::spawn(move || {
            let mut conn_manager =
                ConnManager::new(io_uring_config, listener, pw)
                    .expect("Failed to create ConnManager");
            conn_manager.run(http_h.as_ref(), ws_h.as_ref());
        });
    }

    std::thread::sleep(std::time::Duration::from_millis(200));
    addr
}

// ---------------------------------------------------------------------------
// minato broadcast server (Linux only)
//
// Returns (addr, shared_senders) so the bench can grab senders and push
// from external threads — creating real MPSC contention on the queue.
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
type SharedSenders = std::sync::Arc<
    std::sync::Mutex<std::collections::HashMap<usize, std::sync::Arc<dyn minato::net::handler::WsSender>>>,
>;

#[cfg(target_os = "linux")]
fn start_minato_broadcast_server(
    pending_writes: std::sync::Arc<dyn minato::queue::MpscQueue<(usize, Vec<u8>)>>,
) -> (std::net::SocketAddr, SharedSenders) {
    use minato::adapter::matchit_router::MatchitHttpAdapter;
    use minato::net::conn_manager::ConnManager;
    use minato::net::handler::{HttpAction, WsHandler, WsSender};
    use minato::net::server::{create_listeners, ServerConfig};
    use minato::protocol::http::HttpResponse;
    use minato::runtime::io_uring::IoUringConfig;
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};
    use websocket_codec::Message;

    let tmp_listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = tmp_listener.local_addr().unwrap();
    drop(tmp_listener);

    let config = ServerConfig {
        addr,
        num_threads: 1,
        io_uring_config: IoUringConfig {
            sq_poll: false,
            ..IoUringConfig::default()
        },
    };

    let router = MatchitHttpAdapter::new().insert("GET", "/", |_conn_id, req| {
        if let Some(upgrade) = req.header("upgrade") {
            if upgrade.eq_ignore_ascii_case("websocket") {
                return HttpAction::UpgradeWebSocket;
            }
        }
        HttpAction::Response(HttpResponse::ok(req).text("ws endpoint"))
    });

    struct BroadcastWsHandler {
        senders: SharedSenders,
    }

    impl WsHandler for BroadcastWsHandler {
        fn on_open(&self, sender: Box<dyn WsSender>) {
            let id = sender.conn_id();
            let arc_sender: Arc<dyn WsSender> = Arc::from(sender);
            self.senders.lock().unwrap().insert(id, arc_sender);
        }
        fn on_message(&self, _conn_id: usize, _message: &Message) {
            // No-op: broadcast is driven externally by bench threads
        }
        fn on_close(&self, conn_id: usize) {
            self.senders.lock().unwrap().remove(&conn_id);
        }
    }

    let shared_senders: SharedSenders = Arc::new(Mutex::new(HashMap::new()));

    let router = Arc::new(router);
    let ws_handler = Arc::new(BroadcastWsHandler {
        senders: Arc::clone(&shared_senders),
    });

    let listeners = create_listeners(&config).expect("Failed to create listeners");

    for listener in listeners {
        let io_uring_config = config.io_uring_config.clone();
        let http_h = Arc::clone(&router);
        let ws_h = Arc::clone(&ws_handler);
        let pw = Arc::clone(&pending_writes);

        std::thread::spawn(move || {
            let mut conn_manager =
                ConnManager::new(io_uring_config, listener, pw)
                    .expect("Failed to create ConnManager");
            conn_manager.run(http_h.as_ref(), ws_h.as_ref());
        });
    }

    std::thread::sleep(std::time::Duration::from_millis(200));
    (addr, shared_senders)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn ws_connect(
    rt: &tokio::runtime::Runtime,
    addr: std::net::SocketAddr,
) -> (WsSink, WsStream) {
    rt.block_on(async move {
        use tokio_tungstenite::connect_async;
        let url = format!("ws://{}/", addr);
        let (ws, _) = connect_async(&url)
            .await
            .unwrap_or_else(|e| panic!("Failed to connect to {}: {}", url, e));
        ws.split()
    })
}

fn ws_connect_many(
    rt: &tokio::runtime::Runtime,
    addr: std::net::SocketAddr,
    n: usize,
) -> Vec<(WsSink, WsStream)> {
    (0..n).map(|_| ws_connect(rt, addr)).collect()
}

// ---------------------------------------------------------------------------
// Criterion benchmarks
// ---------------------------------------------------------------------------

fn bench_ws_pingpong(c: &mut Criterion) {

    let n_messages: usize = 100;
    let n_conns: usize = 10;
    let rt = tokio::runtime::Runtime::new().unwrap();

    // === Single connection ping/pong ===
    {
        let mut group = c.benchmark_group("ws_single_conn");

        let axum_addr = start_axum_echo_server();
        let (mut axum_sink, mut axum_stream) = ws_connect(&rt, axum_addr);
        group.bench_function("axum", |b| {
            b.iter(|| {
                rt.block_on(async {
                    for i in 0..n_messages {
                        let msg = tungstenite::Message::Text(format!("ping-{}", i));
                        axum_sink.send(msg).await.unwrap();
                        let _reply = axum_stream.next().await.unwrap().unwrap();
                    }
                });
            });
        });

        #[cfg(target_os = "linux")]
        {
            let rb_addr = start_minato_echo_server(
                std::sync::Arc::new(minato::queue::RingBuffer::new(4096, 4096)),
            );
            let (mut rb_sink, mut rb_stream) = ws_connect(&rt, rb_addr);
            group.bench_function("minato_ringbuf", |b| {
                b.iter(|| {
                    rt.block_on(async {
                        for i in 0..n_messages {
                            let msg = tungstenite::Message::Text(format!("ping-{}", i));
                            rb_sink.send(msg).await.unwrap();
                            let _reply = rb_stream.next().await.unwrap().unwrap();
                        }
                    });
                });
            });

            let mv_addr = start_minato_echo_server(
                std::sync::Arc::new(minato::queue::MutexVecQueue::new(4096)),
            );
            let (mut mv_sink, mut mv_stream) = ws_connect(&rt, mv_addr);
            group.bench_function("minato_mutex", |b| {
                b.iter(|| {
                    rt.block_on(async {
                        for i in 0..n_messages {
                            let msg = tungstenite::Message::Text(format!("ping-{}", i));
                            mv_sink.send(msg).await.unwrap();
                            let _reply = mv_stream.next().await.unwrap().unwrap();
                        }
                    });
                });
            });
        }

        group.finish();
    }

    // === Multi connection ping/pong ===
    {
        let mut group = c.benchmark_group("ws_multi_conn");

        let axum_addr = start_axum_echo_server();
        let mut axum_conns = ws_connect_many(&rt, axum_addr, n_conns);
        group.bench_function("axum", |b| {
            b.iter(|| {
                rt.block_on(async {
                    for i in 0..n_messages {
                        let msg_text = format!("ping-{}", i);
                        for (sink, stream) in axum_conns.iter_mut() {
                            let msg = tungstenite::Message::Text(msg_text.clone());
                            sink.send(msg).await.unwrap();
                            let _reply = stream.next().await.unwrap().unwrap();
                        }
                    }
                });
            });
        });

        #[cfg(target_os = "linux")]
        {
            let rb_addr = start_minato_echo_server(
                std::sync::Arc::new(minato::queue::RingBuffer::new(4096, 4096)),
            );
            let mut rb_conns = ws_connect_many(&rt, rb_addr, n_conns);
            group.bench_function("minato_ringbuf", |b| {
                b.iter(|| {
                    rt.block_on(async {
                        for i in 0..n_messages {
                            let msg_text = format!("ping-{}", i);
                            for (sink, stream) in rb_conns.iter_mut() {
                                let msg = tungstenite::Message::Text(msg_text.clone());
                                sink.send(msg).await.unwrap();
                                let _reply = stream.next().await.unwrap().unwrap();
                            }
                        }
                    });
                });
            });

            let mv_addr = start_minato_echo_server(
                std::sync::Arc::new(minato::queue::MutexVecQueue::new(4096)),
            );
            let mut mv_conns = ws_connect_many(&rt, mv_addr, n_conns);
            group.bench_function("minato_mutex", |b| {
                b.iter(|| {
                    rt.block_on(async {
                        for i in 0..n_messages {
                            let msg_text = format!("ping-{}", i);
                            for (sink, stream) in mv_conns.iter_mut() {
                                let msg = tungstenite::Message::Text(msg_text.clone());
                                sink.send(msg).await.unwrap();
                                let _reply = stream.next().await.unwrap().unwrap();
                            }
                        }
                    });
                });
            });
        }

        group.finish();
    }
}

/// Broadcast benchmark: 10 connections, 10 threads push concurrently.
/// Each thread grabs a WsSender and pushes 100 messages — true MPSC contention.
/// Clients drain in background to avoid backpressure on the TCP write buffer.
#[cfg(target_os = "linux")]
fn bench_ws_broadcast(c: &mut Criterion) {
    use minato::protocol::ws::text_message;
    use std::sync::{Arc, Barrier};

    let n_conns: usize = 10;
    let n_messages: usize = 100;
    let rt = tokio::runtime::Runtime::new().unwrap();

    let mut group = c.benchmark_group("ws_broadcast");

    // Helper: run one broadcast iteration
    // - senders: Arc<WsSender> per connection, grabbed from shared state
    // - streams: client-side readers draining in background
    fn run_broadcast(
        rt: &tokio::runtime::Runtime,
        senders: &[std::sync::Arc<dyn minato::net::handler::WsSender>],
        streams: &mut [WsStream],
        n_messages: usize,
    ) {
        use futures_util::stream::select_all::SelectAll;

        let n = senders.len();
        let total_expected = n * n_messages;
        let barrier = Arc::new(Barrier::new(n + 1)); // n writers + 1 main

        // Spawn writer threads: each thread sends n_messages to its connection
        let mut handles = Vec::new();
        for sender in senders.iter() {
            let sender = Arc::clone(sender);
            let barrier = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                let messages: Vec<websocket_codec::Message> = (0..n_messages)
                    .map(|i| text_message(&format!("broadcast-{}", i)))
                    .collect();

                barrier.wait(); // sync start

                for msg in &messages {
                    sender.send(msg);
                }
            }));
        }

        // Start all writers simultaneously
        barrier.wait();

        // Drain client-side: multiplex all streams with select_all
        // This reads from whichever stream has data ready, avoiding
        // sequential polling and TCP flow control deadlocks.
        let mut received = 0usize;
        rt.block_on(async {
            let mut merged = SelectAll::new();
            for stream in streams.iter_mut() {
                merged.push(stream);
            }
            while received < total_expected {
                if let Some(Ok(_msg)) = merged.next().await {
                    received += 1;
                }
            }
        });

        for h in handles {
            h.join().unwrap();
        }
    }

    // --- minato with RingBuffer ---
    {
        let (rb_addr, rb_senders_map) = start_minato_broadcast_server(
            Arc::new(minato::queue::RingBuffer::new(4096, 4096)),
        );
        let mut rb_conns = ws_connect_many(&rt, rb_addr, n_conns);

        // Wait for all on_open callbacks
        std::thread::sleep(std::time::Duration::from_millis(100));

        let rb_senders: Vec<Arc<dyn minato::net::handler::WsSender>> = {
            rb_senders_map.lock().unwrap().values().cloned().collect()
        };
        assert_eq!(rb_senders.len(), n_conns, "Not all ringbuf connections registered");

        let mut rb_streams: Vec<WsStream> = rb_conns.drain(..).map(|(_, s)| s).collect();

        group.bench_function("minato_ringbuf", |b| {
            b.iter(|| {
                run_broadcast(&rt, &rb_senders, &mut rb_streams, n_messages);
            });
        });
    }

    // --- minato with MutexVec ---
    {
        let (mv_addr, mv_senders_map) = start_minato_broadcast_server(
            Arc::new(minato::queue::MutexVecQueue::new(4096)),
        );
        let mut mv_conns = ws_connect_many(&rt, mv_addr, n_conns);

        std::thread::sleep(std::time::Duration::from_millis(100));

        let mv_senders: Vec<Arc<dyn minato::net::handler::WsSender>> = {
            mv_senders_map.lock().unwrap().values().cloned().collect()
        };
        assert_eq!(mv_senders.len(), n_conns, "Not all mutex connections registered");

        let mut mv_streams: Vec<WsStream> = mv_conns.drain(..).map(|(_, s)| s).collect();

        group.bench_function("minato_mutex", |b| {
            b.iter(|| {
                run_broadcast(&rt, &mv_senders, &mut mv_streams, n_messages);
            });
        });
    }

    group.finish();
}

#[cfg(not(target_os = "linux"))]
fn bench_ws_broadcast(_c: &mut Criterion) {
    // broadcast bench is Linux-only (requires minato/io_uring)
}

criterion_group!(benches, bench_ws_pingpong, bench_ws_broadcast);
criterion_main!(benches);
