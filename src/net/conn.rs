use crate::protocol::http::{HttpRequest, parse_http_request};
use crate::protocol::ws::{parse_ws_frame, encode_ws_frame, pong_message, WsParseError};
use sha1::{Sha1, Digest};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use websocket_codec::{Message, Opcode};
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

    pub fn is_ws_active(&self) -> bool {
        matches!(self.state, ConnectionState::WebSocketActive)
    }

    /// Feed data into the connection and get back actions to perform.
    pub fn on_data(&mut self, data: &[u8]) -> Vec<ConnectionAction> {
        self.read_buffer.extend_from_slice(data);
        let mut actions = Vec::new();

        match &self.state {
            ConnectionState::AwaitingRequest => {
                self.process_http_data(&mut actions);
            }
            ConnectionState::WebSocketActive => {
                self.process_ws_data(&mut actions);
            }
            ConnectionState::Closing => {
                actions.push(ConnectionAction::Close);
            }
            // ProcessingHttp and UpgradingWebSocket are transient states
            // managed by ConnManager, not by on_data
            _ => {}
        }

        actions
    }

    /// Try to parse a complete HTTP request from the read buffer
    fn process_http_data(&mut self, actions: &mut Vec<ConnectionAction>) {
        match parse_http_request(&self.read_buffer) {
            Some((request, consumed)) => {
                // Remove consumed bytes from read buffer
                self.read_buffer.drain(..consumed);
                self.state = ConnectionState::ProcessingHttp(request.clone());
                actions.push(ConnectionAction::HttpRequestReady(request));
            }
            None => {
                // Need more data to complete the HTTP request
                actions.push(ConnectionAction::NeedMoreData(8192));
            }
        }
    }

    /// Parse WebSocket frames from the read buffer
    fn process_ws_data(&mut self, actions: &mut Vec<ConnectionAction>) {
        loop {
            if self.read_buffer.is_empty() {
                actions.push(ConnectionAction::NeedMoreData(8192));
                break;
            }

            match parse_ws_frame(&self.read_buffer) {
                Ok((message, consumed)) => {
                    self.read_buffer.drain(..consumed);

                    match message.opcode() {
                        Opcode::Ping => {
                            // Auto-respond to ping with pong
                            let pong = pong_message(message.data().to_vec());
                            let encoded = encode_ws_frame(&pong);
                            actions.push(ConnectionAction::SendData(encoded));
                        }
                        Opcode::Pong => {
                            // Pong frames are silently consumed
                        }
                        Opcode::Close => {
                            self.state = ConnectionState::Closing;
                            // Send close frame back
                            let close_frame = encode_ws_frame(&message);
                            actions.push(ConnectionAction::SendData(close_frame));
                            actions.push(ConnectionAction::Close);
                            break;
                        }
                        _ => {
                            // Text, Binary — dispatch to handler
                            actions.push(ConnectionAction::WsFrameReady(message));
                        }
                    }
                }
                Err(WsParseError::Incomplete) => {
                    actions.push(ConnectionAction::NeedMoreData(8192));
                    break;
                }
                Err(_) => {
                    // Invalid frame — close connection
                    self.state = ConnectionState::Closing;
                    actions.push(ConnectionAction::Close);
                    break;
                }
            }
        }
    }

    /// Prepare the WebSocket upgrade: compute accept key and build 101 response.
    /// Transitions state to UpgradingWebSocket.
    /// Returns the 101 response bytes, or None if the request lacks Sec-WebSocket-Key.
    pub fn prepare_upgrade(&mut self, request: &HttpRequest) -> Option<Vec<u8>> {
        let client_key = request.header("sec-websocket-key")?;
        let accept_key = compute_ws_accept_key(client_key);
        let response = build_upgrade_response(&accept_key);
        self.state = ConnectionState::UpgradingWebSocket {
            accept_key: accept_key.clone(),
        };
        Some(response)
    }

    /// Called after the 101 response has been sent. Transitions to WebSocketActive.
    pub fn complete_upgrade(&mut self) {
        self.state = ConnectionState::WebSocketActive;
    }

    /// Reset to AwaitingRequest (for keep-alive after HTTP response)
    pub fn reset_to_awaiting(&mut self) {
        self.state = ConnectionState::AwaitingRequest;
    }

    /// Set state to Closing
    pub fn set_closing(&mut self) {
        self.state = ConnectionState::Closing;
    }
}

/// Compute the Sec-WebSocket-Accept value per RFC 6455
pub fn compute_ws_accept_key(client_key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(client_key.as_bytes());
    hasher.update(WS_GUID.as_bytes());
    let hash = hasher.finalize();
    BASE64.encode(hash)
}

/// Build the HTTP 101 Switching Protocols response
pub fn build_upgrade_response(accept_key: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 101 Switching Protocols\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Accept: {}\r\n\
         \r\n",
        accept_key
    )
    .into_bytes()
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
