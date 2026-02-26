use socket2::{Domain, Protocol, Socket, Type};
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::thread;
use super::conn::{Connection, new_connection};


// set SO_REUSEPORT on the socket, only on Unix-like systems
#[cfg(unix)]
fn set_reuse_port(socket: &Socket) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;

    let fd = socket.as_raw_fd();
    let optval: libc::c_int = 1;

    // https://man7.org/linux/man-pages/man3/setsockopt.3p.html
    let ret = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET, // Socket Option Level: define this option is for the socket itself, not for a specific protocol (such as TCP or IP)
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

// set SO_REUSEADDR on the socket, only on Unix-like systems
#[cfg(unix)]
fn set_reuse_address(socket: &Socket) -> io::Result<()> {
    use std::os::unix::io::AsRawFd;

    let fd = socket.as_raw_fd();
    let optval: libc::c_int = 1;

    // https://man7.org/linux/man-pages/man3/setsockopt.3p.html
    let ret = unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET, // Socket Option Level: define this option is for the socket itself, not for a specific protocol (such as TCP or IP)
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

// create a TCP socket with SO_REUSEADDR and SO_REUSEPORT options set
fn create_reusable_socket(addr: SocketAddr) -> io::Result<Socket> {
    let domain = if addr.is_ipv4() {
        Domain::IPV4
    } else {
        Domain::IPV6
    };

    let socket = Socket::new(domain, Type::STREAM, Some(Protocol::TCP))?;

    
    set_reuse_address(&socket)?;

    set_reuse_port(&socket)?;

    // set blocking mode
    socket.set_nonblocking(false)?;

    socket.bind(&addr.into())?;
    socket.listen(128)?;

    Ok(socket)
}

/// Handler trait for processing TCP connections
pub trait ConnectionHandler: Send + Sync {
    /// Handle a single TCP connection
    fn handle(&self, stream: &mut Connection) -> io::Result<()>;
}

/// Implement ConnectionHandler for function pointers and closures
impl<F> ConnectionHandler for F
where
    F: Fn(&mut Connection) -> io::Result<()> + Send + Sync,
{
    fn handle(&self, stream: &mut Connection) -> io::Result<()> {
        self(stream)
    }
}

/// TCP server configuration
pub struct TcpServerConfig {
    pub addr: SocketAddr,
    pub num_threads: usize,
}

impl Default for TcpServerConfig {
    fn default() -> Self {
        Self {
            addr: "127.0.0.1:8080".parse().unwrap(),
            num_threads: 4,
        }
    }
}

/// start a multi-threaded TCP server with SO_REUSEPORT and SO_REUSEADDR enabled
pub fn start_multi_threaded_server<H>(config: TcpServerConfig, handler: H) -> io::Result<()>
where
    H: ConnectionHandler + 'static,
{
    let handler = Arc::new(handler);
    let mut handles = vec![];

    println!(
        "启动 TCP 服务器，监听地址: {}，线程数: {}",
        config.addr, config.num_threads
    );

    for thread_id in 0..config.num_threads {
        let addr = config.addr;
        let handler = Arc::clone(&handler);

        let handle = thread::spawn(move || {
            // 每个线程都创建自己的 socket，绑定相同的端口
            let socket = create_reusable_socket(addr)
                .expect(&format!("线程 {} 创建 socket 失败", thread_id));

            // 转换为标准的 TcpListener
            let listener: TcpListener = socket.into();

            println!("线程 {} 开始监听 {}", thread_id, addr);

            // 接受连接并处理
            for stream in listener.incoming() {
                match stream {
                    Ok(mut stream) => {
                        println!(
                            "线程 {} 接受连接: {:?}",
                            thread_id,
                            stream.peer_addr()
                        );
                        let mut connection = new_connection(stream);
                        if let Err(e) = handler.handle(&mut connection) {
                            eprintln!("线程 {} 处理连接错误: {}", thread_id, e);
                        }
                    }
                    Err(e) => {
                        eprintln!("线程 {} 接受连接失败: {}", thread_id, e);
                    }
                }
            }
        });

        handles.push(handle);
    }

    // 等待所有线程完成
    for handle in handles {
        handle.join().expect("线程 panic");
    }

    Ok(())
}

/// 简单的 Echo 服务器示例（函数形式）
pub fn echo_handler(stream: &mut Connection) -> io::Result<()> {
    let mut buffer = [0u8; 1024];

    loop {
        match stream.tcp_stream.read(&mut buffer) {
            Ok(0) => {
                // 连接关闭
                println!("客户端断开连接: {:?}", stream.tcp_stream.peer_addr());
                break;
            }
            Ok(n) => {
                // Echo 回数据
                stream.tcp_stream.write_all(&buffer[..n])?;
            }
            Err(e) => {
                eprintln!("读取错误: {}", e);
                return Err(e);
            }
        }
    }

    Ok(())
}

/// Echo Handler 实现（struct 形式，可以携带状态）
pub struct EchoHandler {
    pub buffer_size: usize,
}

impl EchoHandler {
    pub fn new(buffer_size: usize) -> Self {
        Self { buffer_size }
    }
}

impl ConnectionHandler for EchoHandler {
    fn handle(&self, stream: &mut Connection) -> io::Result<()> {
        let mut buffer = vec![0u8; self.buffer_size];

        loop {
            match stream.tcp_stream.read(&mut buffer) {
                Ok(0) => {
                    println!("客户端断开连接: {:?}", stream.tcp_stream.peer_addr());
                    break;
                }
                Ok(n) => {
                    stream.tcp_stream.write_all(&buffer[..n])?;
                }
                Err(e) => {
                    eprintln!("读取错误: {}", e);
                    return Err(e);
                }
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore] // 需要手动运行测试
    fn test_multi_threaded_server() {
        let config = TcpServerConfig {
            addr: "127.0.0.1:9090".parse().unwrap(),
            num_threads: 4,
        };

        start_multi_threaded_server(config, echo_handler).unwrap();
    }
}
