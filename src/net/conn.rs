use crate::protocol::http::{HttpRequest, parse_request_length};
use std::num::ParseIntError;
use std::io;


pub fn new_connection(tcp_stream: std::net::TcpStream) -> Connection {
    Connection {
        tcp_stream,
        read_buffer: Vec::new(),
        protocol: ConnectionProtocol::HTTP,
        current_request_length: None,
    }
}

pub struct Connection {
    pub tcp_stream: std::net::TcpStream,
    read_buffer: Vec<u8>,
    protocol: ConnectionProtocol,
    current_request_length: Option<usize>,
}

impl Connection {
    pub fn new_from_fd(fd: std::os::unix::io::RawFd) -> io::Result<Self> {
        use std::os::unix::io::FromRawFd;
        let tcp_stream = unsafe { std::net::TcpStream::from_raw_fd(fd) };
        tcp_stream.set_nonblocking(true)?;
        Ok(Connection {
            tcp_stream,
            read_buffer: Vec::new(),
            protocol: ConnectionProtocol::HTTP,
            current_request_length: None,
        })
    }


    pub fn close(&self) {
        let _ = self.tcp_stream.shutdown(std::net::Shutdown::Both);
        println!("Connection closed");
    }

    pub fn get_raw_stream(&self) -> &std::net::TcpStream {
        &self.tcp_stream
    }

    pub fn get_raw_fd(&self) -> std::os::unix::io::RawFd {
        use std::os::unix::io::AsRawFd;
        self.tcp_stream.as_raw_fd()
    }

    /// 將資料 append 到 read buffer
    pub fn append_data(&mut self, data: &[u8]) -> Option<Result<usize, ParseIntError>> {
        self.read_buffer.extend_from_slice(data);
        println!("Appended {} bytes to read buffer", data.len());
        if self.protocol == ConnectionProtocol::HTTP {
            println!("Protocol is HTTP, attempting to parse body length");
            match parse_request_length(&self.read_buffer) {
                Some((Ok(body_len), header_len)) => {
                    let total_len = header_len + body_len;
                    println!(
                        "Parsed header_len: {}, body_len: {}, total: {}",
                        header_len, body_len, total_len
                    );
                    self.current_request_length = Some(total_len);
                    Some(Ok(total_len))
                }
                Some((Err(e), _)) => {
                    println!("Failed to parse Content-Length: {}", e);
                    Some(Err(e))
                }
                None => None,
            }
        } else {
            println!("Protocol is not HTTP, cannot parse body length");
            None
        }
    }

    pub fn read_request(&mut self) -> Option<HttpRequest> {
        if self.protocol == ConnectionProtocol::HTTP {
            match self.current_request_length {
                Some(req_length) if req_length <= self.read_buffer.len() => {
                    self.reset_current_request_length();
                    return HttpRequest::from_bytes(&self.read_buffer[..req_length]);
                }
                _ => None
            }
        } else {
            None
        }
    }

    pub fn reset_current_request_length(&mut self) {
        self.current_request_length = None;
    }

    pub fn set_protocol_http(&mut self) {
        self.protocol = ConnectionProtocol::HTTP;
    }

    /// 取得 read buffer 的參考
    pub fn read_buffer(&self) -> &[u8] {
        &self.read_buffer
    }

    /// 清空 read buffer 並回傳資料
    pub fn take_read_buffer(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.read_buffer)
    }
}

#[derive(Debug, Clone, PartialEq)]

enum ConnectionProtocol {
    HTTP,
    WS,
}
