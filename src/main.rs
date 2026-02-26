use minato::net::server::{start_multi_threaded_server,  EchoHandler, TcpServerConfig};

fn main() {
    let config = TcpServerConfig {
        addr: "127.0.0.1:8080".parse().unwrap(),
        num_threads: 4, // 4 个线程，每个都绑定相同的端口
    };

    println!("启动多线程 TCP 服务器 (使用 SO_REUSEPORT)...");

    // 方式 1: 使用函数作为 handler
    // if let Err(e) = start_multi_threaded_server(config, echo_handler) {
    //     eprintln!("服务器错误: {}", e);
    // }

    // 方式 2: 使用实现了 ConnectionHandler trait 的 struct
    let handler = EchoHandler::new(2048);
    if let Err(e) = start_multi_threaded_server(config, handler) {
        eprintln!("服务器错误: {}", e);
    }

    // 方式 3: 使用闭包
    // if let Err(e) = start_multi_threaded_server(config, |stream| {
    //     use std::io::{Read, Write};
    //     let mut buffer = [0u8; 1024];
    //     match stream.read(&mut buffer) {
    //         Ok(n) if n > 0 => stream.write_all(&buffer[..n]),
    //         _ => Ok(()),
    //     }
    // }) {
    //     eprintln!("服务器错误: {}", e);
    // }
}
