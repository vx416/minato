use crate::protocol::http::{HttpRequest, HttpResponse};
use websocket_codec::Message;

/// Action returned by HttpHandler to indicate how to handle the request
pub enum HttpAction {
    /// Send an HTTP response
    Response(HttpResponse),
    /// Upgrade this connection to WebSocket
    UpgradeWebSocket,
    /// Close the connection
    Close,
}

/// Handler for HTTP requests
pub trait HttpHandler: Send + Sync {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction;
}

/// Sender interface for writing to a WebSocket connection.
/// Send + Sync so it can be stored in thread-safe collections.
pub trait WsSender: Send + Sync {
    fn send(&self, message: &Message);
    fn close(&self);
    fn conn_id(&self) -> usize;
}

/// Handler for WebSocket events
pub trait WsHandler: Send + Sync {
    /// Called when a WebSocket connection is established.
    /// The handler should store the sender for later use (e.g., in on_message).
    fn on_open(&self, sender: Box<dyn WsSender>);
    /// Called when a WebSocket message is received
    fn on_message(&self, conn_id: usize, message: &Message);
    /// Called when a WebSocket connection is closed.
    /// The handler should remove the stored sender.
    fn on_close(&self, conn_id: usize);
}
