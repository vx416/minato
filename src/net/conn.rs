use crate::protocol::http::{HttpRequest, parse_http_request};
use crate::protocol::ws::{parse_ws_frame, encode_ws_frame, pong_message, WsParseError};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use websocket_codec::{Message, Opcode};
use std::io;

/// WebSocket GUID per RFC 6455
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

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
    let mut m = sha1_smol::Sha1::new();
    m.update(client_key.as_bytes());
    m.update(WS_GUID.as_bytes());
    let hash = m.digest().bytes();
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
    use std::collections::HashMap;
    use std::net::TcpListener;

    /// Create a dummy Connection backed by a real socket pair for testing
    fn make_test_connection() -> Connection {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let client = std::net::TcpStream::connect(addr).unwrap();
        let (_server_stream, _) = listener.accept().unwrap();
        Connection::new_connection(client)
    }

    #[test]
    fn test_compute_ws_accept_key() {
        // RFC 6455 Section 4.2.2 example
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let accept = compute_ws_accept_key(key);
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn test_on_data_http_request() {
        let mut conn = make_test_connection();
        let request = b"GET /test HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n";
        let actions = conn.on_data(request);

        assert_eq!(actions.len(), 1);
        match &actions[0] {
            ConnectionAction::HttpRequestReady(req) => {
                assert_eq!(req.method, "GET");
                assert_eq!(req.path, "/test");
                assert_eq!(req.header("host"), Some("localhost"));
            }
            _ => panic!("Expected HttpRequestReady"),
        }

        // State should be ProcessingHttp
        assert!(matches!(conn.state(), ConnectionState::ProcessingHttp(_)));
    }

    #[test]
    fn test_on_data_incomplete() {
        let mut conn = make_test_connection();
        // Send partial HTTP request (no \r\n\r\n terminator)
        let partial = b"GET /test HTTP/1.1\r\nHost: localhost";
        let actions = conn.on_data(partial);

        assert_eq!(actions.len(), 1);
        assert!(matches!(actions[0], ConnectionAction::NeedMoreData(_)));
        assert!(matches!(conn.state(), ConnectionState::AwaitingRequest));
    }

    #[test]
    fn test_on_data_ws_frame() {
        let mut conn = make_test_connection();
        // Manually set state to WebSocketActive
        conn.state = ConnectionState::WebSocketActive;

        // Unmasked text frame: "Hello"
        let frame = [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f];
        let actions = conn.on_data(&frame);

        // Should get WsFrameReady + NeedMoreData
        let mut found_frame = false;
        let mut found_need_more = false;
        for action in &actions {
            match action {
                ConnectionAction::WsFrameReady(msg) => {
                    assert_eq!(msg.data().as_ref(), b"Hello");
                    found_frame = true;
                }
                ConnectionAction::NeedMoreData(_) => {
                    found_need_more = true;
                }
                _ => {}
            }
        }
        assert!(found_frame, "Expected WsFrameReady action");
        assert!(found_need_more, "Expected NeedMoreData action");
    }

    #[test]
    fn test_on_data_ws_ping() {
        let mut conn = make_test_connection();
        conn.state = ConnectionState::WebSocketActive;

        // Ping frame with "ping" payload
        let frame = [0x89, 0x04, 0x70, 0x69, 0x6e, 0x67];
        let actions = conn.on_data(&frame);

        // Should auto-respond with pong (SendData) + NeedMoreData
        let mut found_send = false;
        for action in &actions {
            match action {
                ConnectionAction::SendData(_) => {
                    found_send = true;
                }
                _ => {}
            }
        }
        assert!(found_send, "Expected auto-pong SendData action");
    }

    #[test]
    fn test_on_data_ws_close() {
        let mut conn = make_test_connection();
        conn.state = ConnectionState::WebSocketActive;

        // Close frame (no payload)
        let frame = [0x88, 0x00];
        let actions = conn.on_data(&frame);

        // Should get SendData (echo close) + Close
        let mut found_close = false;
        for action in &actions {
            match action {
                ConnectionAction::Close => {
                    found_close = true;
                }
                _ => {}
            }
        }
        assert!(found_close, "Expected Close action");
        assert!(matches!(conn.state(), ConnectionState::Closing));
    }

    #[test]
    fn test_prepare_upgrade() {
        let mut conn = make_test_connection();

        let mut headers = HashMap::new();
        headers.insert("upgrade".to_string(), "websocket".to_string());
        headers.insert("connection".to_string(), "Upgrade".to_string());
        headers.insert(
            "sec-websocket-key".to_string(),
            "dGhlIHNhbXBsZSBub25jZQ==".to_string(),
        );
        headers.insert("sec-websocket-version".to_string(), "13".to_string());

        let request = HttpRequest {
            method: "GET".to_string(),
            path: "/ws".to_string(),
            version: 1,
            headers,
            body: Vec::new(),
        };

        let response_bytes = conn.prepare_upgrade(&request);
        assert!(response_bytes.is_some());

        let response = String::from_utf8(response_bytes.unwrap()).unwrap();
        assert!(response.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
        assert!(response.contains("Upgrade: websocket\r\n"));
        assert!(response.contains("Connection: Upgrade\r\n"));
        assert!(response.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

        // State should be UpgradingWebSocket
        assert!(matches!(
            conn.state(),
            ConnectionState::UpgradingWebSocket { .. }
        ));
    }

    #[test]
    fn test_prepare_upgrade_missing_key() {
        let mut conn = make_test_connection();

        let request = HttpRequest {
            method: "GET".to_string(),
            path: "/ws".to_string(),
            version: 1,
            headers: HashMap::new(), // No sec-websocket-key
            body: Vec::new(),
        };

        let response_bytes = conn.prepare_upgrade(&request);
        assert!(response_bytes.is_none());
    }

    #[test]
    fn test_complete_upgrade() {
        let mut conn = make_test_connection();
        conn.state = ConnectionState::UpgradingWebSocket {
            accept_key: "test".to_string(),
        };
        conn.complete_upgrade();
        assert!(matches!(conn.state(), ConnectionState::WebSocketActive));
    }

    #[test]
    fn test_build_upgrade_response() {
        let response = build_upgrade_response("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let response_str = String::from_utf8(response).unwrap();
        assert!(response_str.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
        assert!(response_str.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
        assert!(response_str.ends_with("\r\n\r\n"));
    }
}
