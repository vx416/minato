use crate::protocol::http::{HttpRequest, parse_http_request};
use crate::protocol::ws::{parse_ws_frame, encode_ws_frame, WsParseError};
use sha1::{Sha1, Digest};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use websocket_codec::Message;
use std::io;

/// WebSocket GUID per RFC 6455
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-5AB5DC76E5B3";

/// Connection state machine states
#[derive(Debug)]
pub enum ConnectionState {
    AwaitingRequest,
    ProcessingHttp(HttpRequest),
    UpgradingWebSocket { accept_key: String },
    WebSocketActive,
    Closing,
}

/// Actions produced by the connection state machine
pub enum ConnectionAction {
    /// Need more data; hint for buffer size
    NeedMoreData(usize),
    /// A complete HTTP request is ready for dispatch
    HttpRequestReady(HttpRequest),
    /// Raw bytes to send on the socket
    SendData(Vec<u8>),
    /// Send the 101 upgrade response, then transition to WebSocket
    UpgradeToWebSocket(Vec<u8>),
    /// A decoded WebSocket message ready for dispatch
    WsFrameReady(Message),
    /// Connection should be closed
    Close,
}

pub struct Connection {
    pub tcp_stream: std::net::TcpStream,
    read_buffer: Vec<u8>,
    state: ConnectionState,
}

// implementation: refactor-net-module_task_1 — Connection state machine methods

impl Connection {
    pub fn new_from_fd(fd: std::os::unix::io::RawFd) -> io::Result<Self> {
        use std::os::unix::io::FromRawFd;
        let tcp_stream = unsafe { std::net::TcpStream::from_raw_fd(fd) };
        tcp_stream.set_nonblocking(true)?;
        Ok(Connection {
            tcp_stream,
            read_buffer: Vec::new(),
            state: ConnectionState::AwaitingRequest,
        })
    }

    pub fn new_connection(tcp_stream: std::net::TcpStream) -> Self {
        Connection {
            tcp_stream,
            read_buffer: Vec::new(),
            state: ConnectionState::AwaitingRequest,
        }
    }

    pub fn close(&self) {
        let _ = self.tcp_stream.shutdown(std::net::Shutdown::Both);
    }

    pub fn get_raw_fd(&self) -> std::os::unix::io::RawFd {
        use std::os::unix::io::AsRawFd;
        self.tcp_stream.as_raw_fd()
    }

    pub fn state(&self) -> &ConnectionState {
        &self.state
    }

    /// Feed data into the connection and get back actions to perform.
    pub fn on_data(&mut self, data: &[u8]) -> Vec<ConnectionAction> {
        // implementation: refactor-net-module_task_1
        todo!("on_data state machine")
    }

    /// Prepare the WebSocket upgrade: compute accept key and build 101 response.
    /// Transitions state to UpgradingWebSocket.
    pub fn prepare_upgrade(&mut self, request: &HttpRequest) -> Option<Vec<u8>> {
        // implementation: refactor-net-module_task_1
        todo!("prepare_upgrade")
    }

    /// Called after the 101 response has been sent. Transitions to WebSocketActive.
    pub fn complete_upgrade(&mut self) {
        // implementation: refactor-net-module_task_1
        todo!("complete_upgrade")
    }

    /// Set state to Closing
    pub fn set_closing(&mut self) {
        self.state = ConnectionState::Closing;
    }
}

/// Compute the Sec-WebSocket-Accept value per RFC 6455
pub fn compute_ws_accept_key(client_key: &str) -> String {
    // implementation: refactor-net-module_task_1
    todo!("compute_ws_accept_key")
}

/// Build the HTTP 101 Switching Protocols response
pub fn build_upgrade_response(accept_key: &str) -> Vec<u8> {
    // implementation: refactor-net-module_task_1
    todo!("build_upgrade_response")
}

#[cfg(test)]
mod tests {
    use super::*;

    // implementation: refactor-net-module_task_5 — Connection state machine tests

    #[test]
    fn test_compute_ws_accept_key() {
        // implementation: refactor-net-module_task_5
        todo!("test ws accept key with RFC 6455 test vector")
    }

    #[test]
    fn test_on_data_http_request() {
        // implementation: refactor-net-module_task_5
        todo!("test on_data with complete HTTP request")
    }

    #[test]
    fn test_on_data_incomplete() {
        // implementation: refactor-net-module_task_5
        todo!("test on_data with incomplete data")
    }

    #[test]
    fn test_on_data_ws_frame() {
        // implementation: refactor-net-module_task_5
        todo!("test on_data in WebSocketActive state")
    }

    #[test]
    fn test_prepare_upgrade() {
        // implementation: refactor-net-module_task_5
        todo!("test prepare_upgrade builds correct 101 response")
    }
}
