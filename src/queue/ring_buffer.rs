//! Lock-free MPSC ring buffer inspired by MySQL InnoDB's redo log buffer.
//!
//! Design:
//!   - Multiple writers atomically reserve slots via `fetch_add` on `write_head`.
//!   - Each slot has a 3-state lifecycle: `EMPTY` (0) → `WRITING` (1) → `READY` (2).
//!   - Writers copy data into their reserved slot (WRITING), then mark it `READY`.
//!   - A single reader (consumer) scans from `read_head` forward, consuming
//!     contiguous `READY` slots. It stops at the first non-`READY` slot (gap),
//!     preserving global FIFO order — identical to MySQL's `log_writer` thread
//!     scanning the `recent_written` link buffer.
//!   - Back-pressure: hybrid spin → futex. Writers spin briefly, then
//!     `futex_wait` on `read_head` until the reader advances it. On non-Linux
//!     platforms, falls back to spin + yield.
//!   - `capacity` (number of slots) and `concurrent_window` (max in-flight writes)
//!     are separate: a large capacity spreads slots across cache lines, while a
//!     smaller window controls back-pressure tightness.
//!
//! The buffer is generic over the element type `T`.

use super::MpscQueue;
use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

const EMPTY: u8 = 0;
const WRITING: u8 = 1;
const READY: u8 = 2;

struct Slot<T> {
    status: AtomicU8,
    value: UnsafeCell<Option<T>>,
}

/// Lock-free MPSC ring buffer.
///
/// - `push`: called by multiple writer threads (producers).
/// - `drain`: called by exactly one reader thread (consumer).
pub struct RingBuffer<T> {
    slots: Box<[Slot<T>]>,
    /// Number of slots. Always a power of two.
    capacity: u64,
    /// Maximum number of in-flight writes before back-pressure kicks in.
    /// `concurrent_window <= capacity`.
    concurrent_window: u64,
    /// Monotonically increasing write sequence number.
    /// Writers `fetch_add(1)` to reserve a slot.
    write_head: AtomicU64,
    /// Contiguous completion frontier, advanced by the single reader.
    /// All slots with sn < read_head have been consumed.
    read_head: AtomicU64,
}

unsafe impl<T: Send> Send for RingBuffer<T> {}
unsafe impl<T: Send> Sync for RingBuffer<T> {}

impl<T> RingBuffer<T> {
    /// Create a new ring buffer.
    ///
    /// - `min_capacity`: number of slots, rounded up to the next power of two.
    /// - `concurrent_window`: max in-flight writes before back-pressure.
    ///   Clamped to `capacity`. A smaller window means tighter back-pressure
    ///   but less risk of writers contending on the same cache lines.
    pub fn new(min_capacity: usize, concurrent_window: usize) -> Self {
        let capacity = min_capacity.next_power_of_two().max(2) as u64;
        let concurrent_window = (concurrent_window as u64).min(capacity);

        let mut slots = Vec::with_capacity(capacity as usize);
        for _ in 0..capacity {
            slots.push(Slot {
                status: AtomicU8::new(EMPTY),
                value: UnsafeCell::new(None),
            });
        }

        RingBuffer {
            slots: slots.into_boxed_slice(),
            capacity,
            concurrent_window,
            write_head: AtomicU64::new(0),
            read_head: AtomicU64::new(0),
        }
    }

    #[inline]
    fn mask(&self) -> u64 {
        self.capacity - 1
    }

    /// Push a value into the ring buffer.
    ///
    /// Lock-free. Multiple threads may call `push` concurrently.
    /// If the concurrent window is full, hybrid spin → futex until the reader advances.
    pub fn push(&self, value: T) {
        // 1. Reserve a slot atomically.
        let seq = self.write_head.fetch_add(1, Ordering::Relaxed);
        let idx = (seq & self.mask()) as usize;

        // 2. Back-pressure: wait until within the concurrent window.
        //    Spin briefly for low-latency, then futex_wait to avoid burning CPU.
        let mut spin = 0u32;
        while seq.wrapping_sub(self.read_head.load(Ordering::Acquire)) >= self.concurrent_window {
            if spin < 6 {
                for _ in 0..(1 << spin) {
                    std::hint::spin_loop();
                }
                spin += 1;
            } else {
                // Block until read_head changes.
                // On Linux: futex_wait on the low 32 bits of read_head.
                // On other platforms: yield.
                wait_on_read_head(&self.read_head);
            }
        }

        // 3. Transition EMPTY → WRITING (we own this slot now via fetch_add).
        self.slots[idx].status.store(WRITING, Ordering::Relaxed);

        // 4. Write data into the slot.
        // SAFETY: We have exclusive access — no other writer targets this idx
        // (unique seq via fetch_add + window ensures no wrap-around collision).
        // The reader won't touch a WRITING slot.
        unsafe {
            *self.slots[idx].value.get() = Some(value);
        }

        // 5. Transition WRITING → READY, making it visible to the reader.
        self.slots[idx].status.store(READY, Ordering::Release);
    }

    /// Batch drain all contiguous READY slots into `out`.
    ///
    /// **Must be called from a single reader thread.**
    ///
    /// Scans from `read_head` forward, collecting values from contiguous
    /// READY slots and resetting them to EMPTY. Advances `read_head` once
    /// at the end (not per-item), and issues a single conditional futex_wake.
    /// Returns the number of items drained.
    pub fn drain_batch(&self, out: &mut Vec<T>) -> usize {
        let rsn = self.read_head.load(Ordering::Relaxed);
        let wsn = self.write_head.load(Ordering::Relaxed);

        if rsn == wsn {
            return 0;
        }

        let mut count = 0u64;
        let mut sn = rsn;

        // Scan contiguous READY slots
        while sn != wsn {
            let idx = (sn & self.mask()) as usize;
            let status = self.slots[idx].status.load(Ordering::Acquire);

            if status != READY {
                break; // gap — writer still in-flight
            }

            // SAFETY: status == READY means the writer is done. We are the sole reader.
            let value = unsafe { (*self.slots[idx].value.get()).take() };
            if let Some(v) = value {
                out.push(v);
            }

            // Reset slot for reuse
            self.slots[idx].status.store(EMPTY, Ordering::Release);
            sn += 1;
            count += 1;
        }

        if count > 0 {
            // Single atomic store to advance read frontier.
            self.read_head.store(rsn + count, Ordering::Release);

            // Re-load write_head (not the stale wsn snapshot) to check if
            // writers arrived during the batch and are now blocked on futex.
            // Writers that saw the old read_head may have hit back-pressure.
            let current_wsn = self.write_head.load(Ordering::Acquire);
            if current_wsn.wrapping_sub(rsn) >= self.concurrent_window {
                // Number of writers that were beyond the window (potentially blocked).
                let blocked = current_wsn.wrapping_sub(rsn + self.concurrent_window) + 1;
                // Wake at most the number of slots we freed.
                let to_wake = blocked.min(count);
                wake_on_read_head(&self.read_head, to_wake);
            }
        }

        count as usize
    }

    /// Drain all contiguous completed slots from the read frontier.
    ///
    /// **Must be called from a single reader thread.**
    ///
    /// Per-item iterator variant. For bulk consumption, prefer `drain_batch`.
    pub fn drain(&self) -> RingBufferDrain<'_, T> {
        RingBufferDrain { ring: self }
    }

    /// Returns `true` if no items are ready to be consumed.
    pub fn is_empty(&self) -> bool {
        let rsn = self.read_head.load(Ordering::Relaxed);
        let wsn = self.write_head.load(Ordering::Relaxed);
        if rsn == wsn {
            return true;
        }
        let idx = (rsn & self.mask()) as usize;
        self.slots[idx].status.load(Ordering::Acquire) != READY
    }

    /// Number of reserved but unconsumed items (includes in-flight writes).
    pub fn len(&self) -> usize {
        let rsn = self.read_head.load(Ordering::Relaxed);
        let wsn = self.write_head.load(Ordering::Relaxed);
        wsn.wrapping_sub(rsn) as usize
    }

    /// Number of slots (always a power of two).
    pub fn capacity(&self) -> usize {
        self.capacity as usize
    }

    /// Max in-flight writes before back-pressure.
    pub fn concurrent_window(&self) -> usize {
        self.concurrent_window as usize
    }
}

/// Iterator returned by [`RingBuffer::drain`].
///
/// Consumes contiguous READY slots, stopping at the first gap.
pub struct RingBufferDrain<'a, T> {
    ring: &'a RingBuffer<T>,
}

impl<T> Iterator for RingBufferDrain<'_, T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        let rsn = self.ring.read_head.load(Ordering::Relaxed);
        let wsn = self.ring.write_head.load(Ordering::Relaxed);

        if rsn == wsn {
            return None; // buffer empty
        }

        let idx = (rsn & self.ring.mask()) as usize;
        let status = self.ring.slots[idx].status.load(Ordering::Acquire);

        if status != READY {
            return None; // gap — writer still writing, stop here
        }

        // SAFETY: status == READY means the writer is done. We are the sole reader.
        let value = unsafe { (*self.ring.slots[idx].value.get()).take() };

        // Reset slot for reuse.
        self.ring.slots[idx].status.store(EMPTY, Ordering::Release);

        // Check if writers might be blocked before advancing read_head.
        // If write_head - read_head >= concurrent_window, at least one writer
        // could be waiting on futex. We read write_head here (before store)
        // to avoid a syscall on every drain when the buffer is not full.
        let may_have_waiters = wsn.wrapping_sub(rsn) >= self.ring.concurrent_window;

        // Advance read frontier. The Release here pairs with writers'
        // Acquire on read_head for back-pressure.
        self.ring.read_head.store(rsn + 1, Ordering::Release);

        // Only wake if writers might be blocked.
        // drain() advances by 1, so wake at most 1.
        if may_have_waiters {
            wake_on_read_head(&self.ring.read_head, 1);
        }

        value
    }
}

impl<T: Send> MpscQueue<T> for RingBuffer<T> {
    fn push(&self, _key: usize, value: T) {
        self.push(value);
    }

    fn drain_to(&self, _partition: isize, out: &mut Vec<T>) {
        self.drain_batch(out);
    }
}

/// Block until `read_head` changes. Uses futex on Linux, yield elsewhere.
#[cfg(target_os = "linux")]
#[inline]
fn wait_on_read_head(read_head: &AtomicU64) {
    // futex operates on u32. On little-endian x86_64, the low 32 bits of
    // the AtomicU64 are at the base address — sufficient for change detection
    // as long as we don't wrap 2^32 during a single wait (practically impossible).
    let current_low = read_head.load(Ordering::Relaxed) as u32;
    unsafe {
        libc::syscall(
            libc::SYS_futex,
            read_head as *const AtomicU64 as *const u32,
            libc::FUTEX_WAIT | libc::FUTEX_PRIVATE_FLAG,
            current_low,
            std::ptr::null::<libc::timespec>(),
        );
    }
    // Spurious wakeups are fine — the caller re-checks the condition.
}

#[cfg(not(target_os = "linux"))]
#[inline]
fn wait_on_read_head(_read_head: &AtomicU64) {
    std::thread::yield_now();
}

/// Wake up to `n` writers blocked on `read_head` via futex.
#[cfg(target_os = "linux")]
#[inline]
fn wake_on_read_head(read_head: &AtomicU64, n: u64) {
    unsafe {
        libc::syscall(
            libc::SYS_futex,
            read_head as *const AtomicU64 as *const u32,
            libc::FUTEX_WAKE | libc::FUTEX_PRIVATE_FLAG,
            n as i32,
        );
    }
}

#[cfg(not(target_os = "linux"))]
#[inline]
fn wake_on_read_head(_read_head: &AtomicU64, _n: u64) {
    // No-op on non-Linux — writers use yield, no blocked threads to wake.
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn single_thread_push_drain() {
        let rb = RingBuffer::new(4, 4);
        rb.push(10);
        rb.push(20);
        rb.push(30);

        let items: Vec<_> = rb.drain().collect();
        assert_eq!(items, vec![10, 20, 30]);

        assert!(rb.drain().next().is_none());

        rb.push(11);
        rb.push(12);
        rb.push(13);
        let mut items2: Vec<usize> = Vec::new();
        rb.drain_batch(&mut items2);

        assert_eq!(items2, vec![11, 12, 13]);
    }

    #[test]
    fn wraps_around() {
        let rb = RingBuffer::new(4, 4);

        for round in 0..3 {
            let base = round * 4;
            rb.push(base);
            rb.push(base + 1);
            rb.push(base + 2);
            rb.push(base + 3);

            let items: Vec<_> = rb.drain().collect();
            assert_eq!(items, vec![base, base + 1, base + 2, base + 3]);

            rb.push(base + 4);
            rb.push(base + 5);
            rb.push(base + 6);
            rb.push(base + 7);

            let mut items2 = vec![];
            rb.drain_batch(&mut items2);
            assert_eq!(items2, vec![base + 4, base + 5, base + 6, base + 7]);
        }
    }

    #[test]
    fn concurrent_writers_single_reader() {
        let rb = Arc::new(RingBuffer::new(512, 100));
        let n_writers = 8;
        let n_per_writer = 1000;

        let mut handles = Vec::new();
        for writer_id in 0..n_writers {
            let rb = Arc::clone(&rb);
            handles.push(std::thread::spawn(move || {
                for i in 0..n_per_writer {
                    rb.push((writer_id, i));
                }
            }));
        }

        let mut collected = Vec::new();
        let total = n_writers * n_per_writer;

        while collected.len() < total {
            rb.drain_batch(&mut collected);
            if collected.len() < total {
                std::thread::sleep(std::time::Duration::from_micros(10));
            }
        }

        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(collected.len(), total);

        // Per-writer FIFO: since same-thread pushes get increasing sn values,
        // and drain emits in sn order, per-writer ordering is preserved.
        let mut per_writer: Vec<Vec<usize>> = vec![Vec::new(); n_writers];
        for (writer_id, i) in &collected {
            per_writer[*writer_id].push(*i);
        }
        for (writer_id, seq) in per_writer.iter().enumerate() {
            assert_eq!(
                seq.len(),
                n_per_writer,
                "writer {} missing items",
                writer_id
            );
            for w in seq.windows(2) {
                assert!(
                    w[0] < w[1],
                    "writer {} out of order: {} >= {}",
                    writer_id,
                    w[0],
                    w[1],
                );
            }
        }
    }

    #[test]
    fn back_pressure_full_window() {
        let rb = Arc::new(RingBuffer::new(4, 4));

        rb.push(1);
        rb.push(2);
        rb.push(3);
        rb.push(4);

        // Window is full. Next push blocks until reader drains.
        let rb2 = Arc::clone(&rb);
        let handle = std::thread::spawn(move || {
            rb2.push(5);
        });

        std::thread::sleep(std::time::Duration::from_millis(10));

        assert_eq!(
            handle.is_finished(),
            false,
            "writer should be blocked on full window"
        );
        let mut items = Vec::new();
        rb.drain_batch(&mut items);
        assert_eq!(items, vec![1, 2, 3, 4], "drain should get all 4 items");
        handle.join().unwrap();

        let rest: Vec<_> = rb.drain().collect();
        assert_eq!(rest, vec![5]);
    }

    #[test]
    fn drain_stops_at_gap() {
        use std::sync::Barrier;

        let rb = Arc::new(RingBuffer::new(64, 64));

        // Push one complete item
        rb.push(1);

        // Reserve slot 1 but don't mark it READY
        let barrier = Arc::new(Barrier::new(2));
        let rb2 = Arc::clone(&rb);
        let barrier2 = Arc::clone(&barrier);
        let handle = std::thread::spawn(move || {
            // Reserve slot
            let sn = rb2.write_head.fetch_add(1, Ordering::Relaxed);
            let idx = (sn & rb2.mask()) as usize;

            // Write data but don't set READY → gap (stays at WRITING)
            rb2.slots[idx].status.store(WRITING, Ordering::Relaxed);
            unsafe {
                *rb2.slots[idx].value.get() = Some(2);
            }

            // Signal: "I've reserved but not completed"
            barrier2.wait();
            // Wait for main thread to attempt drain
            barrier2.wait();

            // Now mark READY
            rb2.slots[idx].status.store(READY, Ordering::Release);
        });

        barrier.wait();

        // Drain should only get item 1, stopping at the gap
        let mut items: Vec<_> = Vec::new();
        rb.drain_batch(&mut items);
        assert_eq!(items, vec![1]);

        barrier.wait();
        handle.join().unwrap();

        // Now drain should get item 2
        let items: Vec<_> = rb.drain().collect();
        assert_eq!(items, vec![2]);
    }

    #[test]
    fn capacity_rounds_up() {
        let rb = RingBuffer::<i32>::new(3, 3);
        assert_eq!(rb.capacity(), 4);

        let rb = RingBuffer::<i32>::new(1, 1);
        assert_eq!(rb.capacity(), 2);

        let rb = RingBuffer::<i32>::new(8, 8);
        assert_eq!(rb.capacity(), 8);
    }

    #[test]
    fn small_window_high_contention() {
        // Small window forces frequent back-pressure under contention.
        let rb = Arc::new(RingBuffer::new(16, 16));
        let n_writers = 4;
        let n_per_writer = 5_000;

        let mut handles = Vec::new();
        for writer_id in 0..n_writers {
            let rb = Arc::clone(&rb);
            handles.push(std::thread::spawn(move || {
                for i in 0..n_per_writer {
                    rb.push((writer_id, i));
                }
            }));
        }

        let total = n_writers * n_per_writer;
        let mut collected = Vec::with_capacity(total);

        while collected.len() < total {
            rb.drain_batch(&mut collected);
            if collected.len() < total {
                std::thread::sleep(std::time::Duration::from_micros(10));
            }
        }

        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(collected.len(), total);

        // Verify per-writer FIFO
        let mut per_writer: Vec<Vec<usize>> = vec![Vec::new(); n_writers];
        for (wid, i) in &collected {
            per_writer[*wid].push(*i);
        }
        for (wid, seq) in per_writer.iter().enumerate() {
            assert_eq!(seq.len(), n_per_writer, "writer {} missing items", wid);
            for w in seq.windows(2) {
                assert!(
                    w[0] < w[1],
                    "writer {} out of order: {} >= {}",
                    wid,
                    w[0],
                    w[1]
                );
            }
        }
    }

    #[test]
    fn stress_test() {
        let rb = Arc::new(RingBuffer::new(256, 256));
        let n_writers = 4;
        let n_per_writer = 50_000;

        let mut handles = Vec::new();
        for w in 0..n_writers {
            let rb = Arc::clone(&rb);
            handles.push(std::thread::spawn(move || {
                for i in 0..n_per_writer {
                    rb.push(w * n_per_writer + i);
                }
            }));
        }

        let total = n_writers * n_per_writer;
        let mut collected = Vec::with_capacity(total);

        while collected.len() < total {
            collected.extend(rb.drain());
            if collected.len() < total {
                std::thread::sleep(std::time::Duration::from_micros(10));
            }
        }

        for handle in handles {
            handle.join().unwrap();
        }

        assert_eq!(collected.len(), total);

        let mut sorted = collected.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), total);
    }
}
