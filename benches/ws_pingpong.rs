// implementation: examples-i18n-benchmark_task_3
//
// Criterion benchmark: WebSocket ping/pong round-trip latency.
//
// Compares:
//   - minato (io_uring) — Linux only, skipped gracefully on other platforms
//   - axum (epoll/tokio) — cross-platform baseline
//
// Each benchmark:
//   1. Starts an echo WS server on a random port
//   2. Connects a client
//   3. Sends N text messages, reads N echoed replies
//   4. Measures total round-trip time

use criterion::{criterion_group, criterion_main, Criterion};

// ---------------------------------------------------------------------------
// Axum echo WS server (epoll/tokio baseline, works on all platforms)
// ---------------------------------------------------------------------------

/// Start an Axum WebSocket echo server on a random port.
/// Returns the server address.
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

    // Give the server a moment to start listening
    std::thread::sleep(std::time::Duration::from_millis(50));
    addr
}

/// Connect a tungstenite client, return split (sink, stream) for reuse across iterations.
fn ws_connect(
    rt: &tokio::runtime::Runtime,
    addr: std::net::SocketAddr,
) -> (
    futures_util::stream::SplitSink<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        tungstenite::Message,
    >,
    futures_util::stream::SplitStream<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
    >,
) {
    rt.block_on(async move {
        use futures_util::StreamExt;
        use tokio_tungstenite::connect_async;

        let url = format!("ws://{}/", addr);
        let (ws_stream, _) = connect_async(&url)
            .await
            .unwrap_or_else(|e| panic!("Failed to connect to {}: {}", url, e));
        ws_stream.split()
    })
}

// ---------------------------------------------------------------------------
// minato echo benchmark (Linux only)
// ---------------------------------------------------------------------------

/// Start a minato echo WS server on a random port.
/// Returns the server address.
/// Only available on Linux where io_uring is supported.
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

    // Bind to a random port to get the address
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

    let router = MatchitHttpAdapter::new().insert("GET", "/", |conn_id, req| {
        tracing::info!(conn_id, path = %req.path, "HTTP handler called");
        if let Some(upgrade) = req.header("upgrade") {
            tracing::info!(conn_id, upgrade = %upgrade, "Found upgrade header");
            if upgrade.eq_ignore_ascii_case("websocket") {
                let has_key = req.header("sec-websocket-key").is_some();
                tracing::info!(conn_id, has_key, "Returning UpgradeWebSocket");
                return HttpAction::UpgradeWebSocket;
            }
        } else {
            tracing::warn!(conn_id, "No upgrade header found");
            let headers: Vec<_> = req.headers.keys().collect();
            tracing::info!(conn_id, ?headers, "Request headers");
        }
        HttpAction::Response(HttpResponse::ok(req).text("ws endpoint"))
    });

    struct BenchWsHandler {
        senders: Mutex<HashMap<usize, Box<dyn WsSender>>>,
    }

    impl WsHandler for BenchWsHandler {
        fn on_open(&self, sender: Box<dyn WsSender>) {
            let id = sender.conn_id();
            tracing::info!(conn_id = id, "WS on_open");
            self.senders.lock().unwrap().insert(id, sender);
        }
        fn on_message(&self, conn_id: usize, message: &Message) {
            tracing::debug!(conn_id, len = message.data().len(), "WS on_message");
            let senders = self.senders.lock().unwrap();
            if let Some(sender) = senders.get(&conn_id) {
                let echo = text_message(&String::from_utf8_lossy(message.data()));
                sender.send(&echo);
            } else {
                tracing::warn!(conn_id, "No sender found for conn_id");
            }
        }
        fn on_close(&self, conn_id: usize) {
            tracing::info!(conn_id, "WS on_close");
            self.senders.lock().unwrap().remove(&conn_id);
        }
    }

    let router = Arc::new(router);
    let ws_handler = Arc::new(BenchWsHandler {
        senders: Mutex::new(HashMap::new()),
    });

    // Create listeners and spawn threads
    tracing::info!(%addr, "Creating minato listeners");
    let listeners = create_listeners(&config).expect("Failed to create listeners");
    tracing::info!(count = listeners.len(), "Listeners created");

    for (i, listener) in listeners.into_iter().enumerate() {
        let io_uring_config = config.io_uring_config.clone();
        let http_h = Arc::clone(&router);
        let ws_h = Arc::clone(&ws_handler);

        std::thread::spawn(move || {
            tracing::info!(thread = i, "ConnManager starting");
            let mut conn_manager =
                ConnManager::new(io_uring_config, listener).expect("Failed to create ConnManager");
            tracing::info!(thread = i, "ConnManager running");
            conn_manager.run(http_h.as_ref(), ws_h.as_ref());
        });
    }

    // Give the server time to start
    std::thread::sleep(std::time::Duration::from_millis(200));
    tracing::info!(%addr, "Minato echo server started");
    addr
}

// ---------------------------------------------------------------------------
// Criterion benchmark functions
// ---------------------------------------------------------------------------

fn bench_ws_pingpong(c: &mut Criterion) {
    // Initialize tracing so we can see minato server logs
    let _ = tracing_subscriber::fmt::try_init();

    let mut group = c.benchmark_group("ws_pingpong");
    let n_messages: usize = 100;

    // Create a shared tokio runtime for the client side (avoids per-iteration overhead)
    let rt = tokio::runtime::Runtime::new().unwrap();

    // Axum (epoll/tokio) benchmark — works on all platforms
    let axum_addr = start_axum_echo_server();
    let (mut axum_sink, mut axum_stream) = ws_connect(&rt, axum_addr);
    group.bench_function("axum_echo", |b| {
        b.iter(|| {
            rt.block_on(async {
                use futures_util::{SinkExt, StreamExt};
                for i in 0..n_messages {
                    let msg = tungstenite::Message::Text(format!("ping-{}", i));
                    axum_sink.send(msg).await.unwrap();
                    let _reply = axum_stream.next().await.unwrap().unwrap();
                }
            });
        });
    });

    // minato (io_uring) benchmark — Linux only
    #[cfg(target_os = "linux")]
    {
        let minato_addr = start_minato_echo_server();
        let (mut minato_sink, mut minato_stream) = ws_connect(&rt, minato_addr);
        group.bench_function("minato_echo", |b| {
            b.iter(|| {
                rt.block_on(async {
                    use futures_util::{SinkExt, StreamExt};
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

criterion_group!(benches, bench_ws_pingpong);
criterion_main!(benches);
