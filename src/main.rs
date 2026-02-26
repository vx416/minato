fn main() {
    println!("Starting minato server...");

    #[cfg(target_os = "linux")]
    {
        use minato::net::router::Router;
        use minato::net::server::{
            start, HttpAction, ServerConfig, WsHandler, WsSender,
        };
        use minato::protocol::http::HttpResponse;
        use minato::protocol::ws::text_message;
        use std::collections::HashMap;
        use std::sync::Mutex;
        use websocket_codec::Message;

        // Build the router with route handlers
        let router = Router::new()
            .get("/ws", |conn_id, req| {
                // Check for WebSocket upgrade header
                if let Some(upgrade) = req.header("upgrade") {
                    if upgrade.eq_ignore_ascii_case("websocket") {
                        println!("Conn {}: upgrading to WebSocket", conn_id);
                        return HttpAction::UpgradeWebSocket;
                    }
                }
                HttpAction::Response(HttpResponse::ok(req).text("WebSocket endpoint"))
            })
            .get("/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            })
            .get("/users/{id}", |_, req| {
                let id = req.params.get("id").unwrap();
                HttpAction::Response(
                    HttpResponse::ok(req)
                        .json(&format!(r#"{{"id":"{}"}}"#, id)),
                )
            })
            .post("/api/echo", |_, req| {
                HttpAction::Response(
                    HttpResponse::ok(req).body(req.body.clone()),
                )
            });

        /// Echo WebSocket handler: stores senders and echoes back every message.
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
                println!("WebSocket conn {} opened", conn_id);
                self.senders.lock().unwrap().insert(conn_id, sender);
            }

            fn on_message(&self, conn_id: usize, message: &Message) {
                println!(
                    "WebSocket conn {}: received ({} bytes), echoing back",
                    conn_id,
                    message.data().len()
                );
                let senders = self.senders.lock().unwrap();
                if let Some(sender) = senders.get(&conn_id) {
                    let echo = text_message(
                        &String::from_utf8_lossy(message.data()),
                    );
                    sender.send(&echo);
                }
            }

            fn on_close(&self, conn_id: usize) {
                println!("WebSocket conn {} closed", conn_id);
                self.senders.lock().unwrap().remove(&conn_id);
            }
        }

        let config = ServerConfig {
            addr: "127.0.0.1:8080".parse().unwrap(),
            num_threads: 4,
            ..Default::default()
        };

        if let Err(e) = start(config, router, EchoWsHandler::new()) {
            eprintln!("Server error: {}", e);
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("This server requires Linux (io_uring)");
    }
}
