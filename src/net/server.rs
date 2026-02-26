use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::thread;
use crate::protocol::http::{HttpRequest, HttpResponse};
use crate::runtime::io_uring::IoUringConfig;
use websocket_codec::Message;

// implementation: refactor-net-module_task_2 — Handler traits, ServerConfig, create_listeners, start

// ============================================================================
// Socket helpers (kept from original)
// ============================================================================

#[cfg(unix)]
fn set_reuse_port(socket: &Socket) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let fd = socket.as_raw_fd();
    let optval: libc::c_int = 1;
    let ret = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEPORT,
            &optval as *const _ as *const libc::c_void,
            std::mem::size_of_val(&optval) as libc::socklen_t,
        )
    };
    if ret != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(unix)]
fn set_reuse_address(socket: &Socket) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;
    let fd = socket.as_raw_fd();
    let optval: libc::c_int = 1;
    let ret = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            &optval as *const _ as *const libc::c_void,
            std::mem::size_of_val(&optval) as libc::socklen_t,
        )
    };
    if ret != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_reuse_port(_socket: &Socket) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "SO_REUSEPORT is not supported on this platform",
    ))
}

#[cfg(not(unix))]
fn set_reuse_address(_socket: &Socket) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "SO_REUSEADDR is not supported on this platform",
    ))
}

fn create_reusable_socket(addr: SocketAddr) -> io::Result<Socket> {
    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };
    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;
    set_reuse_address(&socket)?;
    set_reuse_port(&socket)?;
    socket.set_nonblocking(false)?;
    socket.bind(&addr.into())?;
    socket.listen(128)?;
    Ok(socket)
}

// ============================================================================
// Handler traits
// ============================================================================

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

/// Sender interface for writing to a WebSocket connection
pub trait WsSender {
    fn send(&self, message: &Message);
    fn close(&self);
    fn conn_id(&self) -> usize;
}

/// Handler for WebSocket events
pub trait WsHandler: Send + Sync {
    /// Called when a WebSocket connection is established
    fn on_open(&self, sender: Box<dyn WsSender>);
    /// Called when a WebSocket message is received
    fn on_message(&self, conn_id: usize, message: &Message);
    /// Called when a WebSocket connection is closed
    fn on_close(&self, conn_id: usize);
}

// ============================================================================
// Server configuration
// ============================================================================

/// Server configuration
pub struct ServerConfig {
    pub addr: SocketAddr,
    pub num_threads: usize,
    pub io_uring_config: IoUringConfig,
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            addr: "127.0.0.1:8080".parse().unwrap(),
            num_threads: 4,
            io_uring_config: IoUringConfig::default(),
        }
    }
}

// ============================================================================
// Server functions
// ============================================================================

/// Create N reusable TCP listeners, one per thread, each with SO_REUSEPORT
pub fn create_listeners(config: &ServerConfig) -> io::Result<Vec<TcpListener>> {
    // implementation: refactor-net-module_task_2
    todo!("create_listeners")
}

/// Create listeners, spawn threads, each running a ConnManager with the handlers
#[cfg(target_os = "linux")]
pub fn start<H, W>(config: ServerConfig, http_handler: H, ws_handler: W) -> io::Result<()>
where
    H: HttpHandler + 'static,
    W: WsHandler + 'static,
{
    // implementation: refactor-net-module_task_2
    todo!("start server")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_create_listeners() {
        // implementation: refactor-net-module_task_5
        todo!("test create_listeners")
    }
}
