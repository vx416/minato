use super::conn::Connection;
use crate::protocol::http::{HttpRequest, parse_request_length};
use crate::runtime::io_uring::{IoUringConfig, IoUringRuntime, OpContext, OpType};
use libc::sleep;
use slab::Slab;
use std::io;
use std::os::fd::{AsFd, AsRawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct ConnManager {
    connections: Slab<Connection>,
    io_uring_runtime: IoUringRuntime,
    shutdown: Arc<AtomicBool>,
    tcp_listener: std::net::TcpListener,
}

impl ConnManager {
    pub fn new(
        io_uring_config: IoUringConfig,
        tcp_listener: std::net::TcpListener,
    ) -> io::Result<Self> {
        let io_uring_runtime = IoUringRuntime::with_config(io_uring_config)?;

        Ok(ConnManager {
            connections: Slab::new(),
            io_uring_runtime: io_uring_runtime,
            shutdown: Arc::new(AtomicBool::new(false)),
            tcp_listener,
        })
    }

    /// 關閉 ConnManager，停止 run loop
    pub fn close(&mut self) {
        let fd = self.tcp_listener.as_raw_fd();
        self.io_uring_runtime.submit_close(fd).unwrap();

        self.shutdown.store(true, Ordering::SeqCst);
    }

    pub fn get_cq_length(&mut self) -> usize {
        self.io_uring_runtime.sq_pending()
    }

    pub fn run(&mut self) {
        let fd = self.tcp_listener.as_raw_fd();
        self.io_uring_runtime.submit_accept(fd).unwrap();

        println!("ConnManager run loop started");

        while !self.shutdown.load(Ordering::SeqCst) {
            // 提交所有待處理的操作
            // println!("Submitted io_uring operations");
            // self.io_uring_runtime.submit().unwrap();
            // std::thread::sleep(std::time::Duration::from_secs(1));
            // println!("Waiting for completions... {}", self.get_cq_length());

            // peek CQ 取得完成的操作
            let completions = self.io_uring_runtime.wait_completions(1);
            if !completions.is_ok() {
                continue;
            }

            for completion in completions.unwrap() {
                if completion.op_type == OpType::Accept {
                    if !completion.is_success() {
                        eprintln!("Accept failed: {:?}", completion.error());
                        continue;
                    }

                    // 新連線建立
                    let new_fd = completion.result_size as std::os::unix::io::RawFd;
                    println!("Accepted new connection with fd {}", new_fd);
                    let conn = Connection::new_from_fd(new_fd).unwrap();
                    self.add_connection(conn).unwrap();

                    // 繼續提交 accept 操作
                    if let Err(e) = self.io_uring_runtime.submit_accept(fd) {
                        eprintln!("Failed to submit accept op: {}", e);
                    }
                    continue;
                }

                let conn_id = match completion.conn_id {
                    Some(id) if id >= 0 => id as usize,
                    _ => continue,
                };

                // 確認 connection 還存在
                if !self.connections.contains(conn_id) {
                    continue;
                }

                println!("Connection {}: Flag {:?}", conn_id, completion.op_type);

                if !completion.is_success() {
                    eprintln!(
                        "Operation failed for conn {}: {:?}",
                        conn_id,
                        completion.error()
                    );
                    self.connections.remove(conn_id);
                    continue;
                }

                match completion.op_type {
                    OpType::Read => {
                        if let Some(data) = completion.bytes()
                            && data == 0
                        {
                            // 連線已關閉
                            println!("Connection {} closed by peer", conn_id);
                            self.connections[conn_id].close();
                            self.connections.remove(conn_id);
                            continue;
                        }
                        // Read 操作完成，把資料 append 到 connection 的 buffer
                        let mut next_size = 8192;
                        if let Some(data) = completion.valid_data() {
                            println!("Connection {}: Read {} bytes", conn_id, data.len());
                            match self.connections[conn_id].append_data(data) {
                                Some(Ok(body_length)) if body_length > 0 => {
                                    next_size = body_length;
                                }
                                Some(Err(e)) => {
                                    eprintln!(
                                        "Connection {}: Failed to parse body length: {}",
                                        conn_id, e
                                    );
                                }
                                _ => {}
                            }

                            if let Some(req) = self.connections[conn_id].read_request() {
                                println!(
                                    "Connection {}: Received HTTP request: {:?}",
                                    conn_id, req
                                );

                                next_size = 8192; // 處理完請求後，重設讀取大小
                            }

                            // 重新提交下一次 read 操作
                            let fd = self.connections[conn_id].get_raw_fd();
                            let op_ctx = OpContext {
                                conn_id: conn_id as i64,
                                data: vec![0u8; next_size],
                                op_type: OpType::Read,
                            };
                            if let Err(e) = self.io_uring_runtime.submit_op(fd, op_ctx, 0) {
                                eprintln!("Failed to submit read op for conn {}: {}", conn_id, e);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    pub fn add_connection(&mut self, conn: Connection) -> io::Result<()> {
        println!("Adding new connection");
        let entry = self.connections.vacant_entry();
        let key = entry.key();
        entry.insert(conn);

        let fd = self.connections[key].get_raw_fd();
        let op_ctx = OpContext {
            conn_id: key as i64,
            data: vec![0u8; 8192],
            op_type: OpType::Read,
        };
        self.io_uring_runtime.submit_op(fd, op_ctx, 0)?;
        Ok(())
    }
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use crate::net::conn::new_connection;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Duration;

    #[test]
    fn test_conn_manager_with_http_request() {
        // 1. 建立 TCP server
        let listener = TcpListener::bind("127.0.0.1:0").expect("Failed to bind TCP listener");
        let addr = listener.local_addr().unwrap();
        println!("TCP server listening on {}", addr);

        // 2. 建立 ConnManager
        let config = IoUringConfig::default();
        let mut conn_manager = ConnManager::new(config, listener).expect("Failed to create ConnManager");
        // let clone_manager = conn_manager.clone();
        // 3. 在另一個執行緒中啟動 ConnManager
        let manager_thread = thread::spawn(move || {
            conn_manager.run();
        });

        // 4. 在主執行緒中建立 client 並發送 HTTP GET 請求
        thread::sleep(Duration::from_millis(100)); // 等待 server 啟動

        let mut client = TcpStream::connect(addr).expect("Failed to connect to server");
        client
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        client
            .set_write_timeout(Some(Duration::from_secs(2)))
            .unwrap();

        // 發送 HTTP GET 請求
        let http_request = "GET /test HTTP/1.1\r\nHost: localhost\r\nContent-Length: 0\r\n\r\n";
        client
            .write_all(http_request.as_bytes())
            .expect("Failed to send HTTP request");
        println!("Sent HTTP request:\n{}", http_request);

        // 等待一下讓 ConnManager 處理請求
        thread::sleep(Duration::from_millis(500));

        // 5. 關閉連線並停止 ConnManager
        drop(client);
        println!("Client connection closed");

        // // 6. 觸發 shutdown
        // clone_manager.close();
        // println!("Shutdown signal sent");

        // // 7. 等待 manager thread 結束
        // manager_thread.join().expect("Manager thread panicked");
        // println!("Test completed successfully!");
    }
}
