use httparse::Status;
use std::collections::HashMap;
use std::fmt::Write as FmtWrite;
use std::num::ParseIntError;

pub const MAX_HEADERS: usize = 64;

/// HTTP status code
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpStatus {
    // 1xx Informational
    Continue = 100,
    SwitchingProtocols = 101,

    // 2xx Success
    Ok = 200,
    Created = 201,
    Accepted = 202,
    NoContent = 204,

    // 3xx Redirection
    MovedPermanently = 301,
    Found = 302,
    NotModified = 304,
    TemporaryRedirect = 307,
    PermanentRedirect = 308,

    // 4xx Client Error
    BadRequest = 400,
    Unauthorized = 401,
    Forbidden = 403,
    NotFound = 404,
    MethodNotAllowed = 405,
    RequestTimeout = 408,
    Conflict = 409,
    Gone = 410,
    LengthRequired = 411,
    PayloadTooLarge = 413,
    UriTooLong = 414,
    UnsupportedMediaType = 415,
    TooManyRequests = 429,

    // 5xx Server Error
    InternalServerError = 500,
    NotImplemented = 501,
    BadGateway = 502,
    ServiceUnavailable = 503,
    GatewayTimeout = 504,
    HttpVersionNotSupported = 505,
}

impl HttpStatus {
    /// Get the reason phrase for this status code
    pub fn reason_phrase(&self) -> &'static str {
        match self {
            HttpStatus::Continue => "Continue",
            HttpStatus::SwitchingProtocols => "Switching Protocols",
            HttpStatus::Ok => "OK",
            HttpStatus::Created => "Created",
            HttpStatus::Accepted => "Accepted",
            HttpStatus::NoContent => "No Content",
            HttpStatus::MovedPermanently => "Moved Permanently",
            HttpStatus::Found => "Found",
            HttpStatus::NotModified => "Not Modified",
            HttpStatus::TemporaryRedirect => "Temporary Redirect",
            HttpStatus::PermanentRedirect => "Permanent Redirect",
            HttpStatus::BadRequest => "Bad Request",
            HttpStatus::Unauthorized => "Unauthorized",
            HttpStatus::Forbidden => "Forbidden",
            HttpStatus::NotFound => "Not Found",
            HttpStatus::MethodNotAllowed => "Method Not Allowed",
            HttpStatus::RequestTimeout => "Request Timeout",
            HttpStatus::Conflict => "Conflict",
            HttpStatus::Gone => "Gone",
            HttpStatus::LengthRequired => "Length Required",
            HttpStatus::PayloadTooLarge => "Payload Too Large",
            HttpStatus::UriTooLong => "URI Too Long",
            HttpStatus::UnsupportedMediaType => "Unsupported Media Type",
            HttpStatus::TooManyRequests => "Too Many Requests",
            HttpStatus::InternalServerError => "Internal Server Error",
            HttpStatus::NotImplemented => "Not Implemented",
            HttpStatus::BadGateway => "Bad Gateway",
            HttpStatus::ServiceUnavailable => "Service Unavailable",
            HttpStatus::GatewayTimeout => "Gateway Timeout",
            HttpStatus::HttpVersionNotSupported => "HTTP Version Not Supported",
        }
    }

    /// Get the numeric status code value
    pub fn code(&self) -> u16 {
        *self as u16
    }

    /// Create a status code from a numeric value
    pub fn from_code(code: u16) -> Option<Self> {
        match code {
            100 => Some(HttpStatus::Continue),
            101 => Some(HttpStatus::SwitchingProtocols),
            200 => Some(HttpStatus::Ok),
            201 => Some(HttpStatus::Created),
            202 => Some(HttpStatus::Accepted),
            204 => Some(HttpStatus::NoContent),
            301 => Some(HttpStatus::MovedPermanently),
            302 => Some(HttpStatus::Found),
            304 => Some(HttpStatus::NotModified),
            307 => Some(HttpStatus::TemporaryRedirect),
            308 => Some(HttpStatus::PermanentRedirect),
            400 => Some(HttpStatus::BadRequest),
            401 => Some(HttpStatus::Unauthorized),
            403 => Some(HttpStatus::Forbidden),
            404 => Some(HttpStatus::NotFound),
            405 => Some(HttpStatus::MethodNotAllowed),
            408 => Some(HttpStatus::RequestTimeout),
            409 => Some(HttpStatus::Conflict),
            410 => Some(HttpStatus::Gone),
            411 => Some(HttpStatus::LengthRequired),
            413 => Some(HttpStatus::PayloadTooLarge),
            414 => Some(HttpStatus::UriTooLong),
            415 => Some(HttpStatus::UnsupportedMediaType),
            429 => Some(HttpStatus::TooManyRequests),
            500 => Some(HttpStatus::InternalServerError),
            501 => Some(HttpStatus::NotImplemented),
            502 => Some(HttpStatus::BadGateway),
            503 => Some(HttpStatus::ServiceUnavailable),
            504 => Some(HttpStatus::GatewayTimeout),
            505 => Some(HttpStatus::HttpVersionNotSupported),
            _ => None,
        }
    }
}

/// HTTP response structure
#[derive(Debug, Clone)]
pub struct HttpResponse {
    /// HTTP version (1 = HTTP/1.1, 0 = HTTP/1.0)
    pub version: u8,
    /// Status code
    pub status: HttpStatus,
    /// Custom status code (used when status cannot represent it)
    pub status_code: Option<u16>,
    /// Custom reason phrase
    pub reason: Option<String>,
    /// Headers (keys are lowercased)
    pub headers: HashMap<String, String>,
    /// Body
    pub body: Vec<u8>,
}

impl HttpResponse {
    /// Create a new response
    pub fn new(request: &HttpRequest, status: HttpStatus) -> Self {
        Self {
            version: request.version,
            status,
            status_code: Some(status.code()),
            reason: Some(status.reason_phrase().to_string()),
            headers: HashMap::new(),
            body: Vec::new(),
        }
    }

    /// Create a response with a custom status code
    pub fn with_status_code(request: &HttpRequest, code: u16, reason: &str) -> Self {
        Self {
            version: request.version,
            status: HttpStatus::from_code(code).unwrap_or(HttpStatus::Ok),
            status_code: Some(code),
            reason: Some(reason.to_string()),
            headers: HashMap::new(),
            body: Vec::new(),
        }
    }

    /// Create a 200 OK response
    pub fn ok(request: &HttpRequest) -> Self {
        Self::new(request, HttpStatus::Ok)
    }

    /// Create a 404 Not Found response
    pub fn not_found(request: &HttpRequest) -> Self {
        Self::new(request, HttpStatus::NotFound)
    }

    /// Create a 400 Bad Request response
    pub fn bad_request(request: &HttpRequest) -> Self {
        Self::new(request, HttpStatus::BadRequest)
    }

    /// Create a 500 Internal Server Error response
    pub fn internal_error(request: &HttpRequest) -> Self {
        Self::new(request, HttpStatus::InternalServerError)
    }

    /// Set the HTTP version
    pub fn version(mut self, version: u8) -> Self {
        self.version = version;
        self
    }

    /// Set a header (key is automatically lowercased)
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.insert(name.to_ascii_lowercase(), value.to_string());
        self
    }

    /// Set multiple headers
    pub fn headers(mut self, headers: impl IntoIterator<Item = (&'static str, String)>) -> Self {
        for (name, value) in headers {
            self.headers.insert(name.to_ascii_lowercase(), value);
        }
        self
    }

    /// Set the Content-Type
    pub fn content_type(self, content_type: &str) -> Self {
        self.header("content-type", content_type)
    }

    /// Set the body (Content-Length is set automatically)
    pub fn body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }

    /// Set a text body (UTF-8)
    pub fn text(self, text: &str) -> Self {
        self.content_type("text/plain; charset=utf-8")
            .body(text.as_bytes().to_vec())
    }

    /// Set an HTML body
    pub fn html(self, html: &str) -> Self {
        self.content_type("text/html; charset=utf-8")
            .body(html.as_bytes().to_vec())
    }

    /// Set a JSON body
    pub fn json(self, json: &str) -> Self {
        self.content_type("application/json; charset=utf-8")
            .body(json.as_bytes().to_vec())
    }

    /// Get a header (case-insensitive key lookup)
    pub fn get_header(&self, name: &str) -> Option<&str> {
        self.headers.get(&name.to_ascii_lowercase()).map(|s| s.as_str())
    }

    /// Get the actual numeric status code
    pub fn get_status_code(&self) -> u16 {
        self.status_code.unwrap_or(self.status.code())
    }

    /// Get the reason phrase
    pub fn get_reason(&self) -> &str {
        self.reason.as_deref().unwrap_or(self.status.reason_phrase())
    }

    /// Serialize to bytes
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut buf = String::new();

        // Status line
        let _ = write!(
            buf,
            "HTTP/1.{} {} {}\r\n",
            self.version,
            self.get_status_code(),
            self.get_reason()
        );

        // Headers
        for (name, value) in &self.headers {
            let _ = write!(buf, "{}: {}\r\n", name, value);
        }

        // Content-Length (if not set and body is present)
        if !self.headers.contains_key("content-length") && !self.body.is_empty() {
            let _ = write!(buf, "content-length: {}\r\n", self.body.len());
        }

        // End of headers
        buf.push_str("\r\n");

        // Body
        let mut result = buf.into_bytes();
        result.extend_from_slice(&self.body);
        result
    }

    /// Serialize only the headers (without body)
    pub fn headers_to_bytes(&self) -> Vec<u8> {
        let mut buf = String::new();

        // Status line
        let _ = write!(
            buf,
            "HTTP/1.{} {} {}\r\n",
            self.version,
            self.get_status_code(),
            self.get_reason()
        );

        // Headers
        for (name, value) in &self.headers {
            let _ = write!(buf, "{}: {}\r\n", name, value);
        }

        // Content-Length
        if !self.headers.contains_key("content-length") {
            let _ = write!(buf, "content-length: {}\r\n", self.body.len());
        }

        // End of headers
        buf.push_str("\r\n");

        buf.into_bytes()
    }
}

// implementation: http-router-adapter_task_1
/// HTTP request structure
#[derive(Debug, Clone)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub version: u8,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub params: HashMap<String, String>,
}

impl HttpRequest {
    pub fn from_bytes(buffer: &[u8]) -> Option<Self> {
        let (req, _) = parse_http_request(buffer)?;
        Some(req)
    }

    /// Get a header (case-insensitive key lookup)
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(|s| s.as_str())
    }

    /// Get the Content-Length
    pub fn content_length(&self) -> Option<usize> {
        self.header("content-length").and_then(|v| v.parse().ok())
    }
}

/// Check if the buffer starts with an HTTP request method
pub fn is_http_request(buffer: &[u8]) -> bool {
    const METHODS: &[&[u8]] = &[
        b"GET ",
        b"POST ",
        b"PUT ",
        b"DELETE ",
        b"HEAD ",
        b"OPTIONS ",
        b"PATCH ",
        b"CONNECT ",
        b"TRACE ",
    ];
    METHODS.iter().any(|m| buffer.starts_with(m))
}

/// Check if the buffer contains a complete HTTP header (ending with \r\n\r\n)
pub fn is_http_header_complete(buffer: &[u8]) -> bool {
    buffer.windows(4).any(|w| w == b"\r\n\r\n")
}



/// Parse HTTP request headers into a HashMap (keys lowercased).
/// Supports a complete HTTP request (including the request line).
pub fn parse_headers_to_map(buffer: &[u8]) -> Option<(HashMap<String, String>, usize)> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut req = httparse::Request::new(&mut headers);

    match req.parse(buffer) {
        Ok(Status::Complete(len)) => {
            tracing::debug!(count = req.headers.len(), "Parsed headers");
            let map: HashMap<String, String> = req
                .headers
                .iter()
                .map(|h| {
                    (
                        h.name.to_ascii_lowercase(),
                        String::from_utf8_lossy(h.value).into_owned(),
                    )
                })
                .collect();
            Some((map, len))
        }
        _ => {
            tracing::debug!("Failed to parse HTTP headers");
            None
        }
    }
}


/// HTTP request length result type
pub type RequestLength = (Result<usize, ParseIntError>, usize); // (body_length, header_length)

/// Parse the header length and body length of an HTTP request.
/// Returns (body_length, header_length).
/// - body_length: Ok(len) or Err if Content-Length is invalid; Ok(0) when no Content-Length
/// - header_length: byte length of the headers
/// Returns None if the headers are not yet complete.
pub fn parse_request_length(buffer: &[u8]) -> Option<RequestLength> {
    let (headers_map, header_len) = parse_headers_to_map(buffer)?;

    let body_len = headers_map
        .get("content-length")
        .map(|v| v.parse::<usize>())
        .unwrap_or(Ok(0)); // No Content-Length means no body

    Some((body_len, header_len))
}

/// Parse a complete HTTP request (header + body), returns (HttpRequest, total_length)
pub fn parse_http_request(buffer: &[u8]) -> Option<(HttpRequest, usize)> {
    let mut headers = [httparse::EMPTY_HEADER; MAX_HEADERS];
    let mut req = httparse::Request::new(&mut headers);

    let header_len = match req.parse(buffer) {
        Ok(Status::Complete(len)) => len,
        _ => return None,
    };

    let method = req.method?.to_string();
    let path = req.path?.to_string();
    let version = req.version?;

    let headers_map: HashMap<String, String> = req
        .headers
        .iter()
        .map(|h| {
            (
                h.name.to_ascii_lowercase(),
                String::from_utf8_lossy(h.value).into_owned(),
            )
        })
        .collect();

    // Calculate body length
    let content_length: usize = headers_map
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);

    let total_len = header_len + content_length;

    // Ensure the buffer contains the complete body
    if buffer.len() < total_len {
        return None;
    }

    let body = buffer[header_len..total_len].to_vec();

    Some((
        HttpRequest {
            method,
            path,
            version,
            headers: headers_map,
            body,
            params: HashMap::new(),
        },
        total_len,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_http_request() {
        assert!(is_http_request(b"GET / HTTP/1.1\r\n"));
        assert!(is_http_request(b"POST /api HTTP/1.1\r\n"));
        assert!(is_http_request(b"CONNECT example.com:443 HTTP/1.1\r\n"));
        assert!(!is_http_request(b"INVALID /path HTTP/1.1\r\n"));
        assert!(!is_http_request(b"random data"));
    }

    #[test]
    fn test_is_http_header_complete() {
        assert!(is_http_header_complete(
            b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n"
        ));
        assert!(!is_http_header_complete(
            b"GET / HTTP/1.1\r\nHost: example.com\r\n"
        ));
        assert!(!is_http_header_complete(b"GET / HTTP/1.1\r\n"));
    }

    #[test]
    fn test_parse_http_request() {
        let request = b"GET /path HTTP/1.1\r\nHost: example.com\r\n\r\n";
        let result = parse_http_request(request);
        assert!(result.is_some());

        let (req, len) = result.unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/path");
        assert_eq!(req.version, 1);
        assert_eq!(req.header("host"), Some("example.com"));
        assert!(req.body.is_empty());
        assert_eq!(len, request.len());
    }

    #[test]
    fn test_parse_post_with_body() {
        let request =
            b"POST /api HTTP/1.1\r\nHost: example.com\r\nContent-Length: 13\r\n\r\nHello, World!";
        let result = parse_http_request(request);
        assert!(result.is_some());

        let (req, len) = result.unwrap();
        assert_eq!(req.method, "POST");
        assert_eq!(req.body, b"Hello, World!");
        assert_eq!(req.content_length(), Some(13));
        assert_eq!(len, request.len());
    }

    #[test]
    fn test_incomplete_header() {
        let request = b"GET /path HTTP/1.1\r\nHost: example";
        let result = parse_http_request(request);
        assert!(result.is_none());
    }

    #[test]
    fn test_incomplete_body() {
        let request = b"POST /api HTTP/1.1\r\nContent-Length: 100\r\n\r\nshort";
        let result = parse_http_request(request);
        assert!(result.is_none());
    }

    #[test]
    fn test_parse_headers_to_map_with_full_request() {
        // parse_headers_to_map can now handle a complete HTTP request
        let full_request = b"GET /test HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n";
        let result = parse_headers_to_map(full_request);
        assert!(result.is_some());

        let (map, len) = result.unwrap();
        assert_eq!(map.get("host"), Some(&"localhost".to_string()));
        assert_eq!(map.get("content-length"), Some(&"0".to_string()));
        assert_eq!(len, full_request.len());
    }

    #[test]
    fn test_parse_http_request_simple_get() {
        // For a complete HTTP request, use parse_http_request
        let full_request = b"GET /test HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n";
        let result = parse_http_request(full_request);
        assert!(result.is_some());

        let (req, len) = result.unwrap();
        assert_eq!(req.method, "GET");
        assert_eq!(req.path, "/test");
        assert_eq!(req.header("host"), Some("localhost"));
        assert_eq!(req.content_length(), Some(0));
        assert_eq!(len, full_request.len());
    }

    #[test]
    fn test_websocket_upgrade_request() {
        let request = b"GET /ws HTTP/1.1\r\n\
            Host: example.com\r\n\
            Upgrade: websocket\r\n\
            Connection: Upgrade\r\n\
            Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
            Sec-WebSocket-Version: 13\r\n\r\n";

        let result = parse_http_request(request);
        assert!(result.is_some());

        let (req, _) = result.unwrap();
        assert_eq!(req.header("upgrade"), Some("websocket"));
        assert_eq!(
            req.header("sec-websocket-key"),
            Some("dGhlIHNhbXBsZSBub25jZQ==")
        );
    }

    // ==================== HttpResponse Tests ====================

    fn make_request(version: u8) -> HttpRequest {
        HttpRequest {
            method: "GET".to_string(),
            path: "/".to_string(),
            version,
            headers: HashMap::new(),
            body: Vec::new(),
            params: HashMap::new(),
        }
    }

    #[test]
    fn test_response_ok() {
        let request = make_request(1);
        let response = HttpResponse::ok(&request);
        assert_eq!(response.get_status_code(), 200);
        assert_eq!(response.get_reason(), "OK");
    }

    #[test]
    fn test_response_not_found() {
        let request = make_request(1);
        let response = HttpResponse::not_found(&request);
        assert_eq!(response.get_status_code(), 404);
        assert_eq!(response.get_reason(), "Not Found");
    }

    #[test]
    fn test_response_with_body() {
        let request = make_request(1);
        let response = HttpResponse::ok(&request).text("Hello, World!");
        let bytes = response.to_bytes();
        let response_str = String::from_utf8_lossy(&bytes);

        assert!(response_str.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(response_str.contains("content-type: text/plain; charset=utf-8\r\n"));
        assert!(response_str.contains("content-length: 13\r\n"));
        assert!(response_str.ends_with("\r\n\r\nHello, World!"));
    }

    #[test]
    fn test_response_json() {
        let request = make_request(1);
        let response = HttpResponse::ok(&request).json(r#"{"key": "value"}"#);
        let bytes = response.to_bytes();
        let response_str = String::from_utf8_lossy(&bytes);

        assert!(response_str.contains("content-type: application/json; charset=utf-8\r\n"));
        assert!(response_str.ends_with(r#"{"key": "value"}"#));
    }

    #[test]
    fn test_response_html() {
        let request = make_request(1);
        let response = HttpResponse::ok(&request).html("<html><body>Hello</body></html>");
        let bytes = response.to_bytes();
        let response_str = String::from_utf8_lossy(&bytes);

        assert!(response_str.contains("content-type: text/html; charset=utf-8\r\n"));
    }

    #[test]
    fn test_response_custom_headers() {
        let request = make_request(1);
        let response = HttpResponse::ok(&request)
            .header("X-Custom-Header", "custom-value")
            .header("Cache-Control", "no-cache")
            .text("test");
        let bytes = response.to_bytes();
        let response_str = String::from_utf8_lossy(&bytes);

        assert!(response_str.contains("x-custom-header: custom-value\r\n"));
        assert!(response_str.contains("cache-control: no-cache\r\n"));
    }

    #[test]
    fn test_response_custom_status_code() {
        let request = make_request(1);
        let response = HttpResponse::with_status_code(&request, 418, "I'm a teapot");
        assert_eq!(response.get_status_code(), 418);
        assert_eq!(response.get_reason(), "I'm a teapot");

        let bytes = response.to_bytes();
        let response_str = String::from_utf8_lossy(&bytes);
        assert!(response_str.starts_with("HTTP/1.1 418 I'm a teapot\r\n"));
    }

    #[test]
    fn test_http_status_from_code() {
        assert_eq!(HttpStatus::from_code(200), Some(HttpStatus::Ok));
        assert_eq!(HttpStatus::from_code(404), Some(HttpStatus::NotFound));
        assert_eq!(HttpStatus::from_code(500), Some(HttpStatus::InternalServerError));
        assert_eq!(HttpStatus::from_code(999), None);
    }

    #[test]
    fn test_response_headers_only() {
        let request = make_request(1);
        let response = HttpResponse::ok(&request).body(vec![1, 2, 3, 4, 5]);
        let headers = response.headers_to_bytes();
        let headers_str = String::from_utf8_lossy(&headers);

        assert!(headers_str.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(headers_str.contains("content-length: 5\r\n"));
        assert!(headers_str.ends_with("\r\n\r\n"));
        // Should not contain the body
        assert!(!headers_str.contains("\x01\x02\x03"));
    }
}
