use bytes::BytesMut;
use websocket_codec::{Message, MessageCodec, Opcode};
use tokio_util::codec::Decoder;

/// WebSocket parse error
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WsParseError {
    Incomplete,
    InvalidFrame,
    IoError(String),
}

/// WebSocket parse result
pub type WsParseResult = Result<(Message, usize), WsParseError>;

/// Parse a WebSocket frame using websocket-codec
pub fn parse_ws_frame(buffer: &[u8]) -> WsParseResult {
    let mut buf = BytesMut::from(buffer);
    let original_len = buf.len();
    let mut codec = MessageCodec::server();

    match codec.decode(&mut buf) {
        Ok(Some(message)) => {
            let consumed = original_len - buf.len();
            Ok((message, consumed))
        }
        Ok(None) => Err(WsParseError::Incomplete),
        Err(e) => Err(WsParseError::IoError(e.to_string())),
    }
}

/// Encode a Message to bytes (server-side sending)
pub fn encode_ws_frame(message: &Message) -> Vec<u8> {
    use tokio_util::codec::Encoder;
    let mut codec = MessageCodec::server();
    let mut buf = BytesMut::new();
    codec.encode(message.clone(), &mut buf).unwrap();
    buf.to_vec()
}

/// Create a text message
pub fn text_message(data: &str) -> Message {
    Message::text(data)
}

/// Create a binary message
pub fn binary_message(data: Vec<u8>) -> Message {
    Message::binary(data)
}

/// Create a close message
pub fn close_message(code: Option<u16>, reason: &str) -> Message {
    match code {
        Some(c) => Message::close(Some((c, reason.to_string()))),
        None => Message::close(None),
    }
}

/// Create a ping message
pub fn ping_message(data: Vec<u8>) -> Message {
    Message::ping(data)
}

/// Create a pong message
pub fn pong_message(data: Vec<u8>) -> Message {
    Message::pong(data)
}

/// WebSocket GUID per RFC 6455
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Compute the Sec-WebSocket-Accept value per RFC 6455
pub fn compute_ws_accept_key(client_key: &str) -> String {
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD as BASE64;
    let mut m = sha1_smol::Sha1::new();
    m.update(client_key.as_bytes());
    m.update(WS_GUID.as_bytes());
    let hash = m.digest().bytes();
    BASE64.encode(hash)
}

/// Build the HTTP 101 Switching Protocols response for WebSocket upgrade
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

/// Check if the message is a control frame
pub fn is_control_frame(message: &Message) -> bool {
    matches!(
        message.opcode(),
        Opcode::Close | Opcode::Ping | Opcode::Pong
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_unmasked_text_frame() {
        // FIN=1, Opcode=1 (text), Mask=0, Len=5, "Hello"
        let frame = [0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f];
        let result = parse_ws_frame(&frame);
        assert!(result.is_ok());

        let (msg, consumed) = result.unwrap();
        assert_eq!(msg.opcode(), Opcode::Text);
        assert_eq!(msg.data().as_ref(), b"Hello");
        assert_eq!(consumed, 7);
    }

    #[test]
    fn test_parse_masked_text_frame() {
        // FIN=1, Opcode=1 (text), Mask=1, Len=5, MaskKey=[0x37,0xfa,0x21,0x3d], "Hello" masked
        let mut frame = vec![0x81, 0x85, 0x37, 0xfa, 0x21, 0x3d];
        let payload = b"Hello";
        let mask_key = [0x37, 0xfa, 0x21, 0x3d];
        for (i, &byte) in payload.iter().enumerate() {
            frame.push(byte ^ mask_key[i % 4]);
        }

        let result = parse_ws_frame(&frame);
        assert!(result.is_ok());

        let (msg, consumed) = result.unwrap();
        assert_eq!(msg.opcode(), Opcode::Text);
        assert_eq!(msg.data().as_ref(), b"Hello");
        assert_eq!(consumed, frame.len());
    }

    #[test]
    fn test_parse_ping_frame() {
        // FIN=1, Opcode=9 (ping), Mask=0, Len=4, "ping"
        let frame = [0x89, 0x04, 0x70, 0x69, 0x6e, 0x67];
        let result = parse_ws_frame(&frame);
        assert!(result.is_ok());

        let (msg, _) = result.unwrap();
        assert_eq!(msg.opcode(), Opcode::Ping);
        assert_eq!(msg.data().as_ref(), b"ping");
    }

    #[test]
    fn test_incomplete_frame() {
        let frame = [0x81, 0x05, 0x48]; // Missing payload
        let result = parse_ws_frame(&frame);
        assert_eq!(result, Err(WsParseError::Incomplete));
    }

    #[test]
    fn test_encode_text_frame() {
        let msg = text_message("Hello");
        let encoded = encode_ws_frame(&msg);
        assert_eq!(encoded, vec![0x81, 0x05, 0x48, 0x65, 0x6c, 0x6c, 0x6f]);
    }

    #[test]
    fn test_compute_ws_accept_key() {
        // RFC 6455 Section 4.2.2 example
        let key = "dGhlIHNhbXBsZSBub25jZQ==";
        let accept = compute_ws_accept_key(key);
        assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    #[test]
    fn test_build_upgrade_response() {
        let response = build_upgrade_response("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let response_str = String::from_utf8(response).unwrap();
        assert!(response_str.starts_with("HTTP/1.1 101 Switching Protocols\r\n"));
        assert!(response_str.contains("Sec-WebSocket-Accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"));
        assert!(response_str.ends_with("\r\n\r\n"));
    }

    #[test]
    fn test_is_control_frame() {
        assert!(is_control_frame(&ping_message(vec![])));
        assert!(is_control_frame(&pong_message(vec![])));
        assert!(is_control_frame(&close_message(None, "")));
        assert!(!is_control_frame(&text_message("hello")));
        assert!(!is_control_frame(&binary_message(vec![1, 2, 3])));
    }
}
