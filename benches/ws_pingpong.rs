// implementation: examples-i18n-benchmark_task_3
//
// Criterion benchmark: WebSocket ping/pong round-trip latency.
//
// Benchmarks:
//   - single_conn:  1 connection,  100 msg round-trips per iteration
//   - multi_conn:  10 connections, 100 msg round-trips each per iteration
//
// Compares:
//   - minato (io_uring) — Linux only, skipped gracefully on other platforms
//   - axum (epoll/tokio) — cross-platform baseline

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
// Axum echo WS server (epoll/tokio baseline, works on all platforms)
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
fn start_minato_echo_server() -> std::net::SocketAddr {
    use minato::adapter::matchit_router::MatchitHttpAdapter;
    use minato::net::handler::{HttpAction, WsHandler, WsSender};
    use minato::net::server::{create_listeners, ServerConfig};
    use minato::net::conn_manager::ConnManager;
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

    struct BenchWsHandler {
        senders: Mutex<HashMap<usize, Box<dyn WsSender>>>,
    }

    impl WsHandler for BenchWsHandler {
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
    let ws_handler = Arc::new(BenchWsHandler {
        senders: Mutex::new(HashMap::new()),
    });

    let listeners = create_listeners(&config).expect("Failed to create listeners");

    for listener in listeners {
        let io_uring_config = config.io_uring_config.clone();
        let http_h = Arc::clone(&router);
        let ws_h = Arc::clone(&ws_handler);

        std::thread::spawn(move || {
            let mut conn_manager =
                ConnManager::new(io_uring_config, listener).expect("Failed to create ConnManager");
            conn_manager.run(http_h.as_ref(), ws_h.as_ref());
        });
    }

    std::thread::sleep(std::time::Duration::from_millis(200));
    addr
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
    let _ = tracing_subscriber::fmt::try_init();

    let n_messages: usize = 100;
    let n_conns: usize = 10;
    let rt = tokio::runtime::Runtime::new().unwrap();

    // === Single connection ===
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
            let minato_addr = start_minato_echo_server();
            let (mut minato_sink, mut minato_stream) = ws_connect(&rt, minato_addr);
            group.bench_function("minato", |b| {
                b.iter(|| {
                    rt.block_on(async {
                        for i in 0..n_messages {
                            let msg = tungstenite::Message::Text(format!("ping-{}", i));
                            minato_sink.send(msg).await.unwrap();
                            let _reply = minato_stream.next().await.unwrap().unwrap();
                        }
                    });
                });
            });
        }

        group.finish();
    }

    // === Multiple connections (10 concurrent) ===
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
            let minato_addr = start_minato_echo_server();
            let mut minato_conns = ws_connect_many(&rt, minato_addr, n_conns);
            group.bench_function("minato", |b| {
                b.iter(|| {
                    rt.block_on(async {
                        for i in 0..n_messages {
                            let msg_text = format!("ping-{}", i);
                            for (sink, stream) in minato_conns.iter_mut() {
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

criterion_group!(benches, bench_ws_pingpong);
criterion_main!(benches);
