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

/// io_uring configuration
#[cfg(target_os = "linux")]
#[derive(Debug, Clone)]
pub struct IoUringConfig {
    /// Submission queue size (must be a power of 2)
    pub entries: u32,
    /// Whether to enable SQPOLL mode (kernel polling mode)
    pub sq_poll: bool,
    /// SQPOLL thread idle timeout in milliseconds
    pub sq_thread_idle: Option<u32>,
    /// Whether to enable IOPOLL mode (poll for IO completion)
    pub io_poll: bool,
    /// Custom completion queue size (if set)
    pub cq_size: Option<u32>,
}

#[cfg(target_os = "linux")]
impl Default for IoUringConfig {
    fn default() -> Self {
        Self {
            entries: 128,
            sq_poll: true,
            sq_thread_idle: Some(2000), // 2 second idle timeout
            io_poll: false,
            cq_size: None,
        }
    }
}

/// io_uring operation type identifier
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
    pub generation: u64,
    pub user_data: u64,
    pub result_size: i32,
    pub flags: u32,
    pub data: Option<Vec<u8>>,
    pub op_type: OpType,
}

#[cfg(target_os = "linux")]
impl OpResult {
    /// Check if the operation succeeded
    pub fn is_success(&self) -> bool {
        self.result_size >= 0
    }

    /// Get the error (if the operation failed)
    pub fn error(&self) -> Option<io::Error> {
        if self.result_size < 0 {
            Some(io::Error::from_raw_os_error(-self.result_size))
        } else {
            None
        }
    }

    /// Get the number of bytes on success
    pub fn bytes(&self) -> Option<usize> {
        if self.result_size >= 0 {
            Some(self.result_size as usize)
        } else {
            None
        }
    }

    /// Consume and take ownership of the data
    pub fn take_data(self) -> Option<Vec<u8>> {
        self.data
    }

    /// Get a reference to the data
    pub fn data(&self) -> Option<&[u8]> {
        self.data.as_deref()
    }

    /// Get a reference to the valid data (truncated according to result_size)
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
    pub generation: u64,
    pub op_type: OpType,
    pub data: Vec<u8>,
}

/// io_uring runtime
#[cfg(target_os = "linux")]
pub struct IoUringRuntime {
    ring: IoUring,
    /// Slab-managed buffers; the key serves as user_data
    buffers: Slab<OpContext>,
    /// Whether SQPOLL mode is enabled
    sq_poll: bool,
}

#[cfg(target_os = "linux")]
impl IoUringRuntime {
    /// Create an io_uring instance with default configuration
    pub fn new() -> io::Result<Self> {
        Self::with_config(IoUringConfig::default())
    }

    /// Create an io_uring instance with the specified configuration
    pub fn with_config(config: IoUringConfig) -> io::Result<Self> {
        let mut builder = IoUring::builder();

        // Configure SQPOLL mode
        if config.sq_poll {
            builder.setup_sqpoll(config.sq_thread_idle.unwrap_or(1000));
        }

        // Configure IOPOLL mode
        if config.io_poll {
            builder.setup_iopoll();
        }

        // Configure CQ size
        if let Some(cq_size) = config.cq_size {
            builder.setup_cqsize(cq_size);
        }

        // Build the io_uring instance
        let ring = builder.build(config.entries)?;

        Ok(Self {
            ring,
            buffers: Slab::new(),
            sq_poll: config.sq_poll,
        })
    }

    /// Probe the io_uring operations supported by the current system
    pub fn probe(&self) -> io::Result<Probe> {
        io::Result::Ok(Probe::new())
    }

    /// Check if a specific operation is supported
    pub fn is_supported(&self, opcode: u8) -> bool {
        if let Ok(probe) = self.probe() {
            probe.is_supported(opcode)
        } else {
            false
        }
    }

    pub fn submit_op(&mut self, fd: RawFd, mut op: OpContext, offset: u64) -> io::Result<()> {
        // Flush the SQ before it overflows so the push below always succeeds.
        if self.ring.submission().is_full() {
            self.submit()?;
        }

        if op.op_type == OpType::Read {
            let data_len = op.data.len();
            let data_ptr = op.data.as_mut_ptr();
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
            let data_ptr = op.data.as_mut_ptr();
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

    /// Submit a close operation to the SQ (no buffer needed)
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

    /// Submit an accept operation to the SQ (ignoring peer address info)
    pub fn submit_accept(&mut self, fd: RawFd) -> io::Result<u64> {
        let op_ctx = OpContext {
            conn_id: -1,
            generation: 0,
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

    /// Submit a timeout operation to the SQ (no buffer needed)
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

    /// Submit all pending operations in the SQ to the kernel.
    /// Returns the number of successfully submitted operations.
    ///
    /// Note: In SQPOLL mode, the kernel thread automatically polls the SQ,
    /// but if the kernel thread enters sleep, it needs to be woken up.
    pub fn submit(&mut self) -> io::Result<usize> {
        if self.sq_poll {
            // SQPOLL mode: check if the kernel thread needs to be woken up.
            // Sync the SQ tail so the kernel thread can see new entries.
            self.ring.submission().sync();

            // Check if the SQPOLL thread needs waking up
            if self.ring.submission().need_wakeup() {
                // Kernel thread is sleeping; wake it via enter
                self.ring.submit()
            } else {
                // Kernel thread is still running; no extra action needed.
                // Return the pending count as a reference.
                Ok(self.ring.submission().len())
            }
        } else {
            self.ring.submit()
        }
    }

    /// Submit and wait for at least one completion event.
    ///
    /// Note: In SQPOLL mode, this method still works and waits for CQ completion events.
    pub fn submit_and_wait(&mut self, min_complete: usize) -> io::Result<usize> {
        self.ring.submit_and_wait(min_complete)
    }

    /// Get all available completion events from the CQ (non-blocking)
    pub fn peek_completions(&mut self) -> Vec<OpResult> {
        let mut results = Vec::new();

        // Collect all CQE info first to avoid borrow conflicts
        let cqes: Vec<_> = self
            .ring
            .completion()
            .map(|cqe| (cqe.user_data(), cqe.result(), cqe.flags()))
            .collect();

        for (user_data, result, flags) in cqes {
            if self.buffers.contains(user_data as usize) {
                // Use remove to take ownership and release the buffer
                let op_ctx = self.buffers.remove(user_data as usize);
                results.push(OpResult {
                    conn_id: Some(op_ctx.conn_id),
                    generation: op_ctx.generation,
                    user_data,
                    result_size: result,
                    flags,
                    data: Some(op_ctx.data),
                    op_type: op_ctx.op_type,
                });
            } else {
                // Completion event without a corresponding buffer (e.g., close, timeout)
                results.push(OpResult {
                    conn_id: None,
                    generation: 0,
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

    /// Wait for and get at least min_complete completion events (blocking)
    pub fn wait_completions(&mut self, min_complete: usize) -> io::Result<Vec<OpResult>> {
        // First submit all pending operations
        self.submit_and_wait(min_complete)?;

        // Collect completion events
        Ok(self.peek_completions())
    }

    /// Get the number of pending operations in the SQ
    pub fn sq_pending(&mut self) -> usize {
        self.ring.submission().len()
    }

    /// Get the capacity of the SQ
    pub fn sq_capacity(&mut self) -> usize {
        self.ring.submission().capacity()
    }

    /// Get the number of available completion events in the CQ
    pub fn cq_ready(&mut self) -> usize {
        self.ring.completion().len()
    }

    /// Check if the SQ is full
    pub fn sq_is_full(&mut self) -> bool {
        self.ring.submission().is_full()
    }

    /// Check if SQPOLL mode is enabled
    pub fn is_sq_poll(&self) -> bool {
        self.sq_poll
    }

    /// Sync the SQ to ensure the kernel can see newly submitted entries.
    /// Especially important in SQPOLL mode.
    pub fn sync_sq(&mut self) {
        self.ring.submission().sync();
    }
}

// ============================================================================
// Non-Linux platforms (fallback implementation)
// ============================================================================

#[cfg(not(target_os = "linux"))]
/// io_uring configuration (placeholder implementation)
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

        // Create a temporary file
        let mut file = File::create("/tmp/io_uring_test.txt").unwrap();
        file.write_all(b"Hello, io_uring!").unwrap();
        drop(file);

        // Open the file for reading
        let file = File::open("/tmp/io_uring_test.txt").unwrap();
        let fd = file.as_raw_fd();

        let op_ctx = OpContext {
            conn_id: 1,
            generation: 0,
            op_type: OpType::Read,
            data: vec![0u8; 128],
        };
        // Submit read operation (buffer allocated internally)
        let _user_data = runtime.submit_op(fd, op_ctx, 0).unwrap();

        // Submit operations
        runtime.submit().unwrap();

        // Wait for completion
        let completions = runtime.wait_completions(1).unwrap();
        assert_eq!(completions.len(), 1);
        assert!(completions[0].is_success());
        assert_eq!(completions[0].conn_id, Some(1));

        // Data is in the completion; use result to get the actual bytes read
        let data = &completions[0].valid_data().unwrap();
        assert_eq!(data, b"Hello, io_uring!");

        // Cleanup
        std::fs::remove_file("/tmp/io_uring_test.txt").unwrap();
    }

    #[test]
    fn test_multiple_read() {
        let mut runtime = IoUringRuntime::new().unwrap();

        // Create multiple test files
        for i in 1..=3 {
            let filename = format!("/tmp/io_uring_test_{}.txt", i);
            let mut file = File::create(&filename).unwrap();
            file.write_all(format!("Content {}", i).as_bytes()).unwrap();
        }

        // Open all files and keep them alive for the duration of the operations
        let files: Vec<_> = (1..=3)
            .map(|i| {
                let filename = format!("/tmp/io_uring_test_{}.txt", i);
                File::open(&filename).unwrap()
            })
            .collect();

        // Submit multiple read operations
        for (i, file) in files.iter().enumerate() {
            let fd = file.as_raw_fd();
            println!("Submitting read for fd: {}", fd);

            let op_ctx = OpContext {
                conn_id: (i + 1) as i64,
                generation: 0,
                op_type: OpType::Read,
                data: vec![0u8; 128],
            };

            runtime.submit_op(fd, op_ctx, 0).unwrap();
        }

        // Submit all operations
        runtime.submit().unwrap();

        // Wait for all completions
        let completions = runtime.wait_completions(3).unwrap();
        assert_eq!(completions.len(), 3);

        // Process each completion event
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

        // Cleanup
        for i in 1..=3 {
            std::fs::remove_file(&format!("/tmp/io_uring_test_{}.txt", i)).unwrap();
        }
    }

    #[test]
    fn test_write() {
        let mut runtime = IoUringRuntime::new().unwrap();

        // Submit write operation
        let file = File::create("/tmp/io_uring_write_test.txt").unwrap();
        let fd = file.as_raw_fd();

        let data = b"Hello from io_uring write!".to_vec();
        let op_ctx = OpContext {
            conn_id: 1,
            generation: 0,
            op_type: OpType::Write,
            data,
        };
        runtime.submit_op(fd, op_ctx, 0).unwrap();

        // Submit operations
        runtime.submit().unwrap();

        // Wait for completion
        let completions = runtime.wait_completions(1).unwrap();
        assert!(completions[0].is_success());
        assert_eq!(completions[0].conn_id, Some(1));
        assert!(completions[0].result_size > 0);
        let valid_data = completions[0].valid_data().unwrap(); // Write returns the written data
        assert_eq!(valid_data, b"Hello from io_uring write!");

        drop(file);

        // Verify the written content
        let content = std::fs::read_to_string("/tmp/io_uring_write_test.txt").unwrap();
        assert_eq!(content, "Hello from io_uring write!");

        // Cleanup
        std::fs::remove_file("/tmp/io_uring_write_test.txt").unwrap();
    }

    #[test]

    fn test_probe_support() {
        let runtime = IoUringRuntime::new().unwrap();

        // Test support for common operations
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

    /// Test SQPOLL mode.
    /// Note: Requires root privileges or CAP_SYS_NICE capability to run.
    #[test]
    fn test_sqpoll_mode() {
        let config = IoUringConfig {
            entries: 128,
            sq_poll: true,
            sq_thread_idle: Some(2000), // 2 second idle timeout
            io_poll: false,
            cq_size: None,
        };

        // SQPOLL mode may fail due to insufficient permissions
        let runtime = IoUringRuntime::with_config(config);

        match runtime {
            Ok(mut rt) => {
                assert!(rt.is_sq_poll());
                println!("SQPOLL mode enabled successfully");

                // Create test file
                let mut file = File::create("/tmp/io_uring_sqpoll_test.txt").unwrap();
                file.write_all(b"SQPOLL test content").unwrap();
                drop(file);

                // Open the file for reading
                let file = File::open("/tmp/io_uring_sqpoll_test.txt").unwrap();
                let fd = file.as_raw_fd();

                let op_ctx = OpContext {
                    conn_id: 1,
                    generation: 0,
                    op_type: OpType::Read,
                    data: vec![0u8; 128],
                };

                // Submit read operation
                rt.submit_op(fd, op_ctx, 0).unwrap();

                // Submit in SQPOLL mode
                let submitted = rt.submit().unwrap();
                println!("Submitted/pending: {}", submitted);

                // Wait for completion - may need multiple retries because SQPOLL is async
                let mut retries = 0;
                let completions = loop {
                    // Try peek first
                    let comps = rt.peek_completions();
                    if !comps.is_empty() {
                        break comps;
                    }

                    retries += 1;
                    if retries > 100 {
                        // Try using submit_and_wait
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

                // Cleanup
                std::fs::remove_file("/tmp/io_uring_sqpoll_test.txt").unwrap();
            }
            Err(e) => {
                // SQPOLL mode requires special permissions; skip test if it fails
                println!("SQPOLL mode not available (likely permission issue): {}", e);
                println!("To enable SQPOLL, run as root or: sudo setcap cap_sys_nice+ep <binary>");
            }
        }
    }
}
