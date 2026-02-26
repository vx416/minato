// implementation: refactor-net-module_task_4 — Sample HttpHandler + WsHandler

use minato::net::server::{ServerConfig, HttpHandler, HttpAction, WsHandler, WsSender};
use minato::protocol::http::{HttpRequest, HttpResponse};
use websocket_codec::Message;

/// Sample HTTP handler that returns 200 OK or upgrades to WebSocket
struct SampleHttpHandler;

impl HttpHandler for SampleHttpHandler {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
        // implementation: refactor-net-module_task_4
        todo!("SampleHttpHandler::on_request")
    }
}

/// Echo WebSocket handler
struct EchoWsHandler;

impl WsHandler for EchoWsHandler {
    fn on_open(&self, sender: Box<dyn WsSender>) {
        // implementation: refactor-net-module_task_4
        todo!("EchoWsHandler::on_open")
    }

    fn on_message(&self, conn_id: usize, message: &Message) {
        // implementation: refactor-net-module_task_4
        todo!("EchoWsHandler::on_message")
    }

    fn on_close(&self, conn_id: usize) {
        // implementation: refactor-net-module_task_4
        todo!("EchoWsHandler::on_close")
    }
}

fn main() {
    // implementation: refactor-net-module_task_4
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
        eprintln!("This server requires Linux (io_uring)");
    }
}
