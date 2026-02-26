// implementation: examples-i18n-benchmark_task_2
//
// A complete HTTP + WebSocket server built on minato.
//
// HTTP routes:
//   GET  /health        -> 200 "ok"
//   GET  /users/{id}    -> 200 JSON with user id
//   GET  /ws            -> WebSocket upgrade (echo)
//   POST /api/echo      -> 200 echo request body
//
// WebSocket behavior:
//   On message received -> echo back the same message (ping/pong)
//
// Run with:
//   cargo run --example http_ws_server
//
// Test HTTP endpoints:
//
//   # Health check
//   curl -i http://127.0.0.1:8080/health
//   # => HTTP/1.1 200 OK
//   # => ok
//
//   # User lookup with path parameter
//   curl -i http://127.0.0.1:8080/users/42
//   # => HTTP/1.1 200 OK
//   # => {"id":"42"}
//
//   # Echo endpoint (returns request body as-is)
//   curl -i -X POST -H 'Content-Type: text/plain' -d 'hello world' http://127.0.0.1:8080/api/echo
//   # => HTTP/1.1 200 OK
//   # => hello world
//
//   # 404 for unknown routes
//   curl -i http://127.0.0.1:8080/unknown
//   # => HTTP/1.1 404 Not Found
//
// Test WebSocket (requires websocat or wscat):
//   websocat ws://127.0.0.1:8080/ws
//   wscat -c ws://127.0.0.1:8080/ws

fn main() {
    #[cfg(feature = "tracing-subscriber")]
    tracing_subscriber::fmt::init();
    tracing::info!("Starting minato server...");

    #[cfg(target_os = "linux")]
    {
        use minato::adapter::matchit_router::MatchitHttpAdapter;
        use minato::net::handler::{HttpAction, WsHandler, WsSender};
        use minato::net::server::{start, ServerConfig};
        use minato::protocol::http::HttpResponse;
        use minato::protocol::ws::text_message;
        use std::collections::HashMap;
        use std::sync::Mutex;
        use websocket_codec::Message;

        let router = MatchitHttpAdapter::new()
            .insert("GET", "/ws", |conn_id, req| {
                if let Some(upgrade) = req.header("upgrade") {
                    if upgrade.eq_ignore_ascii_case("websocket") {
                        tracing::info!(conn_id, "upgrading to WebSocket");
                        return HttpAction::UpgradeWebSocket;
                    }
                }
                HttpAction::Response(HttpResponse::ok(req).text("WebSocket endpoint"))
            })
            .insert("GET", "/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            })
            .insert("GET", "/users/{id}", |_, req| {
                let id = req.params.get("id").unwrap();
                HttpAction::Response(
                    HttpResponse::ok(req)
                        .json(&format!(r#"{{"id":"{}"}}"#, id)),
                )
            })
            .insert("POST", "/api/echo", |_, req| {
                HttpAction::Response(
                    HttpResponse::ok(req).body(req.body.clone()),
                )
            });

        struct EchoWsHandler {
            senders: Mutex<HashMap<usize, Box<dyn WsSender>>>,
        }

        impl EchoWsHandler {
            fn new() -> Self {
                Self {
                    senders: Mutex::new(HashMap::new()),
                }
            }
        }

        impl WsHandler for EchoWsHandler {
            fn on_open(&self, sender: Box<dyn WsSender>) {
                let conn_id = sender.conn_id();
                tracing::info!(conn_id, "WebSocket opened");
                self.senders.lock().unwrap().insert(conn_id, sender);
            }

            fn on_message(&self, conn_id: usize, message: &Message) {
                tracing::debug!(conn_id, bytes = message.data().len(), "WebSocket message received, echoing back");
                let senders = self.senders.lock().unwrap();
                if let Some(sender) = senders.get(&conn_id) {
                    let echo = text_message(
                        &String::from_utf8_lossy(message.data()),
                    );
                    sender.send(&echo);
                }
            }

            fn on_close(&self, conn_id: usize) {
                tracing::info!(conn_id, "WebSocket closed");
                self.senders.lock().unwrap().remove(&conn_id);
            }
        }

        let config = ServerConfig {
            addr: "127.0.0.1:8080".parse().unwrap(),
            num_threads: 4,
            ..Default::default()
        };

        let pending_writes: std::sync::Arc<dyn minato::queue::MpscQueue<(usize, Vec<u8>)>> =
            std::sync::Arc::new(minato::queue::RingBuffer::new(4096, 256));

        if let Err(e) = start(config, router, EchoWsHandler::new(), pending_writes) {
            tracing::error!(error = %e, "Server error");
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        tracing::error!("This server requires Linux (io_uring)");
    }
}
