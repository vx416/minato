use socket2::{Domain, Protocol, Socket, Type};
use std::io;
use std::net::{SocketAddr, TcpListener};
use crate::protocol::http::{HttpRequest, HttpResponse};
use crate::runtime::io_uring::IoUringConfig;
use websocket_codec::Message;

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

/// Create N reusable TCP listeners, one per thread, each with SO_REUSEPORT.
/// Each listener binds to the same address so the kernel distributes
/// incoming connections across threads.
pub fn create_listeners(config: &ServerConfig) -> io::Result<Vec<TcpListener>> {
    let mut listeners = Vec::with_capacity(config.num_threads);
    for _ in 0..config.num_threads {
        let socket = create_reusable_socket(config.addr)?;
        let listener: TcpListener = socket.into();
        listeners.push(listener);
    }
    Ok(listeners)
}

/// Create listeners, spawn threads, each running a ConnManager with the handlers.
/// Blocks until all threads complete (i.e., the server shuts down).
#[cfg(target_os = "linux")]
pub fn start<H, W>(config: ServerConfig, http_handler: H, ws_handler: W) -> io::Result<()>
where
    H: HttpHandler + 'static,
    W: WsHandler + 'static,
{
    use super::conn_manager::ConnManager;
    use std::sync::Arc;
    use std::thread;

    let listeners = create_listeners(&config)?;
    let http_handler = Arc::new(http_handler);
    let ws_handler = Arc::new(ws_handler);
    let mut handles = Vec::with_capacity(config.num_threads);

    println!(
        "Starting server on {}, {} threads",
        config.addr, config.num_threads
    );

    for (thread_id, listener) in listeners.into_iter().enumerate() {
        let io_uring_config = config.io_uring_config.clone();
        let http_h = Arc::clone(&http_handler);
        let ws_h = Arc::clone(&ws_handler);

        let handle = thread::spawn(move || {
            println!("Thread {} starting ConnManager", thread_id);
            let mut conn_manager = ConnManager::new(io_uring_config, listener)
                .expect(&format!("Thread {} failed to create ConnManager", thread_id));
            conn_manager.run(http_h.as_ref(), ws_h.as_ref());
        });

        handles.push(handle);
    }

    for handle in handles {
        handle.join().expect("Thread panicked");
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_server_config_default() {
        let config = ServerConfig::default();
        assert_eq!(config.addr, "127.0.0.1:8080".parse::<SocketAddr>().unwrap());
        assert_eq!(config.num_threads, 4);
    }
}
