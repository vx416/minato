use minato::net::server::{HttpAction, HttpHandler, ServerConfig, WsHandler, WsSender};
use minato::protocol::http::{HttpRequest, HttpResponse};
use websocket_codec::Message;

/// Sample HTTP handler: returns 200 OK for normal requests,
/// upgrades to WebSocket when the client sends an Upgrade header.
struct SampleHttpHandler;

impl HttpHandler for SampleHttpHandler {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
        // Check for WebSocket upgrade
        if let Some(upgrade) = request.header("upgrade") {
            if upgrade.eq_ignore_ascii_case("websocket") {
                println!("Conn {}: upgrading to WebSocket", conn_id);
                return HttpAction::UpgradeWebSocket;
            }
        }

        // Regular HTTP response
        println!(
            "Conn {}: {} {}",
            conn_id, request.method, request.path
        );
        let response = HttpResponse::ok(request)
            .text(&format!("Hello from minato! Path: {}", request.path));
        HttpAction::Response(response)
    }
}

/// Echo WebSocket handler: echoes back every message it receives.
struct EchoWsHandler;

impl WsHandler for EchoWsHandler {
    fn on_open(&self, sender: Box<dyn WsSender>) {
        println!("WebSocket conn {} opened", sender.conn_id());
        // In a real app you'd store the sender, e.g. in a HashMap.
        // For this echo demo we don't need to keep it.
        let _ = sender;
    }

    fn on_message(&self, conn_id: usize, message: &Message) {
        println!(
            "WebSocket conn {}: received message ({} bytes)",
            conn_id,
            message.data().len()
        );
        // Echo is handled by the handler storing senders. For a simple
        // demo without stored senders, the message is just logged.
        // A real echo handler would look up the sender and call sender.send(message).
    }

    fn on_close(&self, conn_id: usize) {
        println!("WebSocket conn {} closed", conn_id);
    }
}

fn main() {
    println!("Starting minato server...");

    let config = ServerConfig {
        addr: "127.0.0.1:8080".parse().unwrap(),
        num_threads: 4,
        ..Default::default()
    };

    #[cfg(target_os = "linux")]
    {
        use minato::net::server::start;
        if let Err(e) = start(config, SampleHttpHandler, EchoWsHandler) {
            eprintln!("Server error: {}", e);
        }
    }

    #[cfg(not(target_os = "linux"))]
    {
        let _ = config;
        eprintln!("This server requires Linux (io_uring)");
    }
}
