// io_uring is only available on Linux

#[cfg(target_os = "linux")]
use io_uring::{IoUring, Probe, opcode, types};

#[cfg(target_os = "linux")]
use slab::Slab;
use std::io;

#[cfg(target_os = "linux")]
use std::os::unix::io::RawFd;

// ============================================================================
// Linux implementation (io_uring available)
// ============================================================================

/// io_uring 配置
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct IoUringConfig {
    /// submission queue 的大小（必须是 2 的幂）
    pub entries: u32,
    /// 是否启用 SQPOLL 模式（内核轮询模式）
    pub sq_poll: bool,
    /// SQPOLL 线程的 idle 超时时间（毫秒）
    pub sq_thread_idle: Option<u32>,
    /// 是否启用 IOPOLL 模式（轮询 IO 完成）
    pub io_poll: bool,
    /// 是否启用 submission queue 和 completion queue 共享同一个环形缓冲区
    pub cq_size: Option<u32>,
}

#[cfg(target_os = "linux")]
impl Default for IoUringConfig {
    fn default() -> Self {
        Self {
            entries: 128,
            sq_poll: true,
            sq_thread_idle: Some(2000), // 2 秒 idle timeout
            io_poll: false,
            cq_size: None,
        }
    }
}

/// io_uring 操作类型标识
#[cfg(target_os = "linux")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpType {
    Read,
    Write,
    Accept,
    Connect,
    Poll,
    Timeout,
    Cancel,
    Other,
}

#[cfg(target_os = "linux")]
#[derive(Debug)]
pub struct OpResult {
    pub conn_id: Option<i64>,
    pub user_data: u64,
    pub result_size: i32,
    pub flags: u32,
    pub data: Option<Vec<u8>>,
    pub op_type: OpType,
}

#[cfg(target_os = "linux")]
impl OpResult {
    /// 判断操作是否成功
    pub fn is_success(&self) -> bool {
        self.result_size >= 0
    }

    /// 获取错误码（如果失败）
    pub fn error(&self) -> Option<io::Error> {
        if self.result_size < 0 {
            Some(io::Error::from_raw_os_error(-self.result_size))
        } else {
            None
        }
    }

    /// 获取成功的字节数
    pub fn bytes(&self) -> Option<usize> {
        if self.result_size >= 0 {
            Some(self.result_size as usize)
        } else {
            None
        }
    }

    /// 消费并获取数据
    pub fn take_data(self) -> Option<Vec<u8>> {
        self.data
    }

    /// 获取数据的引用
    pub fn data(&self) -> Option<&[u8]> {
        self.data.as_deref()
    }

    /// 获取实际有效数据的引用（根据 result_size 截取）
    pub fn valid_data(&self) -> Option<&[u8]> {
        if self.result_size > 0 {
            self.data.as_ref().map(|d| &d[..self.result_size as usize])
        } else {
            None
        }
    }
}

#[cfg(target_os = "linux")]
pub struct OpContext {
    pub conn_id: i64,
    pub op_type: OpType,
    pub data: Vec<u8>,
}

/// io_uring 运行时
#[cfg(target_os = "linux")]
pub struct IoUringRuntime {
    ring: IoUring,
    /// 使用 Slab 管理 buffer，key 作为 user_data
    buffers: Slab<OpContext>,
    /// 是否啟用 SQPOLL 模式
    sq_poll: bool,
}

#[cfg(target_os = "linux")]
impl IoUringRuntime {
    /// 使用默认配置创建 io_uring 实例
    pub fn new() -> io::Result<Self> {
        Self::with_config(IoUringConfig::default())
    }

    /// 使用指定配置创建 io_uring 实例
    pub fn with_config(config: IoUringConfig) -> io::Result<Self> {
        let mut builder = IoUring::builder();

        // 配置 SQPOLL 模式
        if config.sq_poll {
            builder.setup_sqpoll(config.sq_thread_idle.unwrap_or(1000));
        }

        // 配置 IOPOLL 模式
        if config.io_poll {
            builder.setup_iopoll();
        }

        // 配置 CQ 大小
        if let Some(cq_size) = config.cq_size {
            builder.setup_cqsize(cq_size);
        }

        // 构建 io_uring
        let ring = builder.build(config.entries)?;

        Ok(Self {
            ring,
            buffers: Slab::new(),
            sq_poll: config.sq_poll,
        })
    }

    /// 探测当前系统支持的 io_uring 操作
    pub fn probe(&self) -> io::Result<Probe> {
        io::Result::Ok(Probe::new())
    }

    /// 检查是否支持特定操作
    pub fn is_supported(&self, opcode: u8) -> bool {
        if let Ok(probe) = self.probe() {
            probe.is_supported(opcode)
        } else {
            false
        }
    }

    pub fn submit_op(&mut self, fd: RawFd, mut op: OpContext, offset: u64) -> io::Result<()> {
        if op.op_type == OpType::Read {
            let data_len = op.data.len();
            let data_ptr = op.data.as_mut_ptr(); // 獲取底層指標
            let user_data = self.buffers.insert(op) as u64;
            let read_op = opcode::Read::new(types::Fd(fd), data_ptr, data_len as u32)
                .offset(offset)
                .build()
                .user_data(user_data);

            unsafe {
                self.ring.submission().push(&read_op).map_err(|_| {
                    io::Error::new(io::ErrorKind::Other, "submission queue is full")
                })?;
            }
        } else if op.op_type == OpType::Write {
            let data_len = op.data.len();
            let data_ptr = op.data.as_mut_ptr(); // 獲取底層指標
            let user_data = self.buffers.insert(op) as u64;

            let write_op = opcode::Write::new(types::Fd(fd), data_ptr, data_len as u32)
                .offset(offset)
                .build()
                .user_data(user_data);

            unsafe {
                self.ring.submission().push(&write_op).map_err(|_| {
                    io::Error::new(io::ErrorKind::Other, "submission queue is full")
                })?;
            }
        } else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported operation type",
            ));
        }

        Ok(())
    }

    /// 提交一个 close 操作到 SQ（不需要 buffer）
    pub fn submit_close(&mut self, fd: RawFd) -> io::Result<u64> {
        static CLOSE_ID: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(u64::MAX - 1000000);
        let user_data = CLOSE_ID.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);

        let close_op = opcode::Close::new(types::Fd(fd))
            .build()
            .user_data(user_data);

        unsafe {
            self.ring
                .submission()
                .push(&close_op)
                .map_err(|_| io::Error::new(io::ErrorKind::Other, "submission queue is full"))?;
        }

        Ok(user_data)
    }

    /// 提交一个 accept 操作到 SQ（忽略对端地址信息）
    pub fn submit_accept(&mut self, fd: RawFd) -> io::Result<u64> {
        let op_ctx = OpContext {
            conn_id: -1,
            op_type: OpType::Accept,
            data: Vec::new(),
        };
        let user_data = self.buffers.insert(op_ctx) as u64;

        let accept_op =
            opcode::Accept::new(types::Fd(fd), std::ptr::null_mut(), std::ptr::null_mut())
                .build()
                .user_data(user_data);

        unsafe {
            self.ring
                .submission()
                .push(&accept_op)
                .map_err(|_| io::Error::new(io::ErrorKind::Other, "submission queue is full"))?;
        }

        Ok(user_data)
    }

    /// 提交一个超时操作到 SQ（不需要 buffer）
    pub fn submit_timeout(&mut self, duration_ns: u64) -> io::Result<u64> {
        static TIMEOUT_ID: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(u64::MAX - 2000000);
        let user_data = TIMEOUT_ID.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);

        let ts = types::Timespec::new()
            .sec(duration_ns / 1_000_000_000)
            .nsec((duration_ns % 1_000_000_000) as u32);

        let timeout_op = opcode::Timeout::new(&ts as *const types::Timespec)
            .build()
            .user_data(user_data);

        unsafe {
            self.ring
                .submission()
                .push(&timeout_op)
                .map_err(|_| io::Error::new(io::ErrorKind::Other, "submission queue is full"))?;
        }

        Ok(user_data)
    }

    /// 提交 SQ 中的所有操作到内核
    /// 返回成功提交的操作数量
    ///
    /// 注意：在 SQPOLL 模式下，kernel thread 會自動輪詢 SQ，
    /// 但如果 kernel thread 進入睡眠，需要喚醒它
    pub fn submit(&mut self) -> io::Result<usize> {
        if self.sq_poll {
            // SQPOLL 模式：檢查是否需要喚醒 kernel thread
            // 同步 SQ tail，讓 kernel thread 看到新的 entries
            self.ring.submission().sync();

            // 檢查 SQPOLL thread 是否需要喚醒
            if self.ring.submission().need_wakeup() {
                // Kernel thread 進入睡眠，需要透過 enter 喚醒
                self.ring.submit()
            } else {
                // Kernel thread 還在運行，不需要額外操作
                // 返回 pending 的數量作為參考
                Ok(self.ring.submission().len())
            }
        } else {
            self.ring.submit()
        }
    }

    /// 提交并等待至少一个完成事件
    ///
    /// 注意：在 SQPOLL 模式下，此方法仍然有效，會等待 CQ 有完成事件
    pub fn submit_and_wait(&mut self, min_complete: usize) -> io::Result<usize> {
        self.ring.submit_and_wait(min_complete)
    }

    /// 从 CQ 中获取所有可用的完成事件（非阻塞）
    pub fn peek_completions(&mut self) -> Vec<OpResult> {
        let mut results = Vec::new();

        // 先收集所有 cqe 資訊，避免借用衝突
        let cqes: Vec<_> = self
            .ring
            .completion()
            .map(|cqe| (cqe.user_data(), cqe.result(), cqe.flags()))
            .collect();

        for (user_data, result, flags) in cqes {
            if self.buffers.contains(user_data as usize) {
                // 使用 remove 取得所有權並釋放 buffer
                let op_ctx = self.buffers.remove(user_data as usize);
                results.push(OpResult {
                    conn_id: Some(op_ctx.conn_id),
                    user_data,
                    result_size: result,
                    flags,
                    data: Some(op_ctx.data),
                    op_type: op_ctx.op_type,
                });
            } else {
                // 沒有對應 buffer 的完成事件（如 close、timeout）
                results.push(OpResult {
                    conn_id: None,
                    user_data,
                    result_size: result,
                    flags,
                    data: None,
                    op_type: OpType::Other,
                });
            }
        }

        results
    }

    /// 等待并获取至少 min_complete 个完成事件（阻塞）
    pub fn wait_completions(&mut self, min_complete: usize) -> io::Result<Vec<OpResult>> {
        // 先提交所有挂起的操作
        self.submit_and_wait(min_complete)?;

        // 收集完成事件
        Ok(self.peek_completions())
    }

    /// 获取当前 SQ 中等待提交的操作数量
    pub fn sq_pending(&mut self) -> usize {
        self.ring.submission().len()
    }

    /// 获取当前 SQ 的容量
    pub fn sq_capacity(&mut self) -> usize {
        self.ring.submission().capacity()
    }

    /// 获取当前 CQ 中可用的完成事件数量
    pub fn cq_ready(&mut self) -> usize {
        self.ring.completion().len()
    }

    /// 检查 SQ 是否已满
    pub fn sq_is_full(&mut self) -> bool {
        self.ring.submission().is_full()
    }

    /// 檢查是否啟用了 SQPOLL 模式
    pub fn is_sq_poll(&self) -> bool {
        self.sq_poll
    }

    /// 同步 SQ，確保 kernel 可以看到新提交的 entries
    /// 在 SQPOLL 模式下特別重要
    pub fn sync_sq(&mut self) {
        self.ring.submission().sync();
    }
}

// ============================================================================
// Non-Linux platforms (fallback implementation)
// ============================================================================

#[cfg(not(target_os = "linux"))]
/// io_uring 配置（占位符实现）
#[derive(Debug, Clone)]
pub struct IoUringConfig {
    pub entries: u32,
    pub sq_poll: bool,
    pub sq_thread_idle: Option<u32>,
    pub io_poll: bool,
    pub cq_size: Option<u32>,
}

#[cfg(not(target_os = "linux"))]
impl Default for IoUringConfig {
    fn default() -> Self {
        Self {
            entries: 128,
            sq_poll: false,
            sq_thread_idle: None,
            io_poll: false,
            cq_size: None,
        }
    }
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpType {
    Read,
    Write,
    Accept,
    Connect,
    Poll,
    Timeout,
    Cancel,
    Other,
}

#[cfg(not(target_os = "linux"))]
#[derive(Debug)]
pub struct Completion {
    pub user_data: u64,
    pub result: i32,
    pub flags: u32,
}

#[cfg(not(target_os = "linux"))]
impl Completion {
    pub fn is_success(&self) -> bool {
        self.result >= 0
    }

    pub fn error(&self) -> Option<io::Error> {
        if self.result < 0 {
            Some(io::Error::from_raw_os_error(-self.result))
        } else {
            None
        }
    }

    pub fn bytes(&self) -> Option<usize> {
        if self.result >= 0 {
            Some(self.result as usize)
        } else {
            None
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub struct IoUringRuntime;

#[cfg(not(target_os = "linux"))]
impl IoUringRuntime {
    pub fn new() -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "io_uring is only supported on Linux",
        ))
    }

    pub fn with_config(_config: IoUringConfig) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "io_uring is only supported on Linux",
        ))
    }

    pub fn submit_accept(&mut self, _fd: i32) -> io::Result<u64> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "io_uring is only supported on Linux",
        ))
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::fs::File;
    use std::io::Write;
    use std::os::unix::io::AsRawFd;

    #[test]

    fn test_create_runtime() {
        let runtime = IoUringRuntime::new();
        assert!(runtime.is_ok());
    }

    #[test]

    fn test_with_config() {
        let config = IoUringConfig {
            entries: 256,
            sq_poll: false,
            sq_thread_idle: None,
            io_poll: false,
            cq_size: Some(512),
        };

        let runtime = IoUringRuntime::with_config(config);
        assert!(runtime.is_ok());
    }

    #[test]
    fn test_read() {
        let mut runtime = IoUringRuntime::new().unwrap();

        // 创建临时文件
        let mut file = File::create("/tmp/io_uring_test.txt").unwrap();
        file.write_all(b"Hello, io_uring!").unwrap();
        drop(file);

        // 打开文件进行读取
        let file = File::open("/tmp/io_uring_test.txt").unwrap();
        let fd = file.as_raw_fd();

        let op_ctx = OpContext {
            conn_id: 1,
            op_type: OpType::Read,
            data: vec![0u8; 128],
        };
        // 提交读操作（内部会分配 buffer）
        let _user_data = runtime.submit_op(fd, op_ctx, 0).unwrap();

        // 提交操作
        runtime.submit().unwrap();

        // 等待完成
        let completions = runtime.wait_completions(1).unwrap();
        assert_eq!(completions.len(), 1);
        assert!(completions[0].is_success());
        assert_eq!(completions[0].conn_id, Some(1));

        // 数据已经在 completion 中了，使用 result 获取实际读取的字节数
        let data = &completions[0].valid_data().unwrap();
        assert_eq!(data, b"Hello, io_uring!");

        // 清理
        std::fs::remove_file("/tmp/io_uring_test.txt").unwrap();
    }

    #[test]
    fn test_multiple_read() {
        let mut runtime = IoUringRuntime::new().unwrap();

        // 创建多个测试文件
        for i in 1..=3 {
            let filename = format!("/tmp/io_uring_test_{}.txt", i);
            let mut file = File::create(&filename).unwrap();
            file.write_all(format!("Content {}", i).as_bytes()).unwrap();
        }

        // 打开所有文件并保持它们在整个操作期间有效
        let files: Vec<_> = (1..=3)
            .map(|i| {
                let filename = format!("/tmp/io_uring_test_{}.txt", i);
                File::open(&filename).unwrap()
            })
            .collect();

        // 提交多个读操作
        for (i, file) in files.iter().enumerate() {
            let fd = file.as_raw_fd();
            println!("Submitting read for fd: {}", fd);

            let op_ctx = OpContext {
                conn_id: (i + 1) as i64,
                op_type: OpType::Read,
                data: vec![0u8; 128],
            };

            runtime.submit_op(fd, op_ctx, 0).unwrap();
        }

        // 提交所有操作
        runtime.submit().unwrap();

        // 等待所有完成
        let completions = runtime.wait_completions(3).unwrap();
        assert_eq!(completions.len(), 3);

        // 处理每个完成事件
        for completion in completions {
            assert!(
                completion.is_success(),
                "Operation failed, error: {:?}",
                completion.error()
            );
            if let Some(data) = completion.data() {
                println!("Read: {:?}", std::str::from_utf8(data));
            }
            assert!(completion.conn_id.is_some());
            assert!(completion.result_size > 0);
            assert!(completion.data().is_some());
        }

        // 清理
        for i in 1..=3 {
            std::fs::remove_file(&format!("/tmp/io_uring_test_{}.txt", i)).unwrap();
        }
    }

    #[test]
    fn test_write() {
        let mut runtime = IoUringRuntime::new().unwrap();

        // 提交写操作
        let file = File::create("/tmp/io_uring_write_test.txt").unwrap();
        let fd = file.as_raw_fd();

        let data = b"Hello from io_uring write!".to_vec();
        let op_ctx = OpContext {
            conn_id: 1,
            op_type: OpType::Write,
            data,
        };
        runtime.submit_op(fd, op_ctx, 0).unwrap();

        // 提交操作
        runtime.submit().unwrap();

        // 等待完成
        let completions = runtime.wait_completions(1).unwrap();
        assert!(completions[0].is_success());
        assert_eq!(completions[0].conn_id, Some(1));
        assert!(completions[0].result_size > 0);
        let valid_data = completions[0].valid_data().unwrap(); // 写操作不返回数据
        assert_eq!(valid_data, b"Hello from io_uring write!");

        drop(file);

        // 验证写入的内容
        let content = std::fs::read_to_string("/tmp/io_uring_write_test.txt").unwrap();
        assert_eq!(content, "Hello from io_uring write!");

        // 清理
        std::fs::remove_file("/tmp/io_uring_write_test.txt").unwrap();
    }

    #[test]

    fn test_probe_support() {
        let runtime = IoUringRuntime::new().unwrap();

        // 测试常见操作的支持情况
        println!(
            "Read supported: {}",
            runtime.is_supported(opcode::Read::CODE)
        );
        println!(
            "Write supported: {}",
            runtime.is_supported(opcode::Write::CODE)
        );
        println!(
            "Accept supported: {}",
            runtime.is_supported(opcode::Accept::CODE)
        );
    }

    #[test]
    #[cfg(not(target_os = "linux"))]
    fn test_unsupported_platform() {
        let runtime = IoUringRuntime::new();
        assert!(runtime.is_err());
        assert_eq!(runtime.unwrap_err().kind(), io::ErrorKind::Unsupported);
    }

    /// 測試 SQPOLL 模式
    /// 注意：需要 root 權限或 CAP_SYS_NICE capability 才能運行
    #[test]
    fn test_sqpoll_mode() {
        let config = IoUringConfig {
            entries: 128,
            sq_poll: true,
            sq_thread_idle: Some(2000), // 2 秒 idle timeout
            io_poll: false,
            cq_size: None,
        };

        // SQPOLL 模式可能因權限不足而失敗
        let runtime = IoUringRuntime::with_config(config);

        match runtime {
            Ok(mut rt) => {
                assert!(rt.is_sq_poll());
                println!("SQPOLL mode enabled successfully");

                // 創建測試文件
                let mut file = File::create("/tmp/io_uring_sqpoll_test.txt").unwrap();
                file.write_all(b"SQPOLL test content").unwrap();
                drop(file);

                // 打開文件進行讀取
                let file = File::open("/tmp/io_uring_sqpoll_test.txt").unwrap();
                let fd = file.as_raw_fd();

                let op_ctx = OpContext {
                    conn_id: 1,
                    op_type: OpType::Read,
                    data: vec![0u8; 128],
                };

                // 提交讀操作
                rt.submit_op(fd, op_ctx, 0).unwrap();

                // 在 SQPOLL 模式下提交
                let submitted = rt.submit().unwrap();
                println!("Submitted/pending: {}", submitted);

                // 等待完成 - 可能需要多次嘗試因為 SQPOLL 是異步的
                let mut retries = 0;
                let completions = loop {
                    // 先嘗試 peek
                    let comps = rt.peek_completions();
                    if !comps.is_empty() {
                        break comps;
                    }

                    retries += 1;
                    if retries > 100 {
                        // 嘗試使用 submit_and_wait
                        let comps = rt.wait_completions(1).unwrap();
                        break comps;
                    }

                    std::thread::sleep(std::time::Duration::from_millis(10));
                };

                println!(
                    "Got {} completions after {} retries",
                    completions.len(),
                    retries
                );
                assert!(
                    !completions.is_empty(),
                    "Should have at least one completion"
                );
                assert!(
                    completions[0].is_success(),
                    "Read should succeed: {:?}",
                    completions[0].error()
                );

                let data = completions[0].valid_data().unwrap();
                assert_eq!(data, b"SQPOLL test content");

                // 清理
                std::fs::remove_file("/tmp/io_uring_sqpoll_test.txt").unwrap();
            }
            Err(e) => {
                // SQPOLL 模式需要特殊權限，如果失敗則跳過測試
                println!("SQPOLL mode not available (likely permission issue): {}", e);
                println!("To enable SQPOLL, run as root or: sudo setcap cap_sys_nice+ep <binary>");
            }
        }
    }
}
