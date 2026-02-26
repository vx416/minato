fn main() {
    println!("Starting minato server...");

    #[cfg(target_os = "linux")]
    {
        use minato::net::server::{
            start, HttpAction, HttpHandler, ServerConfig, WsHandler, WsSender,
        };
        use minato::protocol::http::{HttpRequest, HttpResponse};
        use websocket_codec::Message;

        struct SampleHttpHandler;

        impl HttpHandler for SampleHttpHandler {
            fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
                if let Some(upgrade) = request.header("upgrade") {
                    if upgrade.eq_ignore_ascii_case("websocket") {
                        println!("Conn {}: upgrading to WebSocket", conn_id);
                        return HttpAction::UpgradeWebSocket;
                    }
                }

                println!(
                    "Conn {}: {} {}",
                    conn_id, request.method, request.path
                );
                let response = HttpResponse::ok(request)
                    .text(&format!("Hello from minato! Path: {}", request.path));
                HttpAction::Response(response)
            }
        }

        struct EchoWsHandler;

        impl WsHandler for EchoWsHandler {
            fn on_open(&self, sender: Box<dyn WsSender>) {
                println!("WebSocket conn {} opened", sender.conn_id());
                let _ = sender;
            }

            fn on_message(&self, conn_id: usize, message: &Message) {
                println!(
                    "WebSocket conn {}: received message ({} bytes)",
                    conn_id,
                    message.data().len()
                );
            }

            fn on_close(&self, conn_id: usize) {
                println!("WebSocket conn {} closed", conn_id);
            }
        }

        let config = ServerConfig {
            addr: "127.0.0.1:8080".parse().unwrap(),
            num_threads: 4,
            ..Default::default()
        };

        if let Err(e) = start(config, SampleHttpHandler, EchoWsHandler) {
            eprintln!("Server error: {}", e);
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        eprintln!("This server requires Linux (io_uring)");
    }
}
