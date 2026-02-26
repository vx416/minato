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
//   # => {"id":"42","name":"User 42"}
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
    // Initialize tracing subscriber for structured logging
    #[cfg(feature = "tracing-subscriber")]
    tracing_subscriber::fmt::init();

    tracing::info!("Starting minato example HTTP + WebSocket server...");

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

        // ---------------------------------------------------------------
        // HTTP Router: define routes using MatchitHttpAdapter
        // ---------------------------------------------------------------
        let router = MatchitHttpAdapter::new()
            // Health check endpoint
            .insert("GET", "/health", |_conn_id, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            })
            // User lookup endpoint with path parameter extraction
            .insert("GET", "/users/{id}", |_conn_id, req| {
                let id = req.params.get("id").unwrap();
                HttpAction::Response(
                    HttpResponse::ok(req)
                        .json(&format!(r#"{{"id":"{}","name":"User {}"}}"#, id, id)),
                )
            })
            // WebSocket upgrade endpoint
            .insert("GET", "/ws", |conn_id, req| {
                // Check for the Upgrade: websocket header
                if let Some(upgrade) = req.header("upgrade") {
                    if upgrade.eq_ignore_ascii_case("websocket") {
                        tracing::info!(conn_id, "Upgrading connection to WebSocket");
                        return HttpAction::UpgradeWebSocket;
                    }
                }
                // If not a proper upgrade request, return a helpful message
                HttpAction::Response(
                    HttpResponse::ok(req)
                        .text("This is the WebSocket endpoint. Connect with a WS client."),
                )
            })
            // Echo endpoint: returns the request body as-is
            .insert("POST", "/api/echo", |_conn_id, req| {
                HttpAction::Response(
                    HttpResponse::ok(req)
                        .content_type("application/octet-stream")
                        .body(req.body.clone()),
                )
            });

        // ---------------------------------------------------------------
        // WebSocket Handler: PingPongWsHandler echoes every message
        // ---------------------------------------------------------------
        struct PingPongWsHandler {
            /// Stores active senders keyed by connection id.
            /// Used to echo messages back to the originating client.
            senders: Mutex<HashMap<usize, Box<dyn WsSender>>>,
        }

        impl PingPongWsHandler {
            fn new() -> Self {
                Self {
                    senders: Mutex::new(HashMap::new()),
                }
            }
        }

        impl WsHandler for PingPongWsHandler {
            fn on_open(&self, sender: Box<dyn WsSender>) {
                let conn_id = sender.conn_id();
                tracing::info!(conn_id, "WebSocket connection opened");
                self.senders.lock().unwrap().insert(conn_id, sender);
            }

            fn on_message(&self, conn_id: usize, message: &Message) {
                let data = String::from_utf8_lossy(message.data());
                tracing::debug!(conn_id, msg = %data, "Received WS message, echoing back");

                let senders = self.senders.lock().unwrap();
                if let Some(sender) = senders.get(&conn_id) {
                    // Echo the message back to the sender
                    let echo = text_message(&data);
                    sender.send(&echo);
                }
            }

            fn on_close(&self, conn_id: usize) {
                tracing::info!(conn_id, "WebSocket connection closed");
                self.senders.lock().unwrap().remove(&conn_id);
            }
        }

        // ---------------------------------------------------------------
        // Server configuration and startup
        // ---------------------------------------------------------------
        let config = ServerConfig {
            addr: "127.0.0.1:8080".parse().unwrap(),
            num_threads: 4,
            ..Default::default()
        };

        tracing::info!(
            addr = %config.addr,
            threads = config.num_threads,
            "Server configuration"
        );

        if let Err(e) = start(config, router, PingPongWsHandler::new()) {
            tracing::error!(error = %e, "Server error");
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        tracing::error!(
            "This example requires Linux (io_uring). \
             On macOS/Windows, it compiles but cannot run the server."
        );
    }
}
