mod mutex_vec;
mod ring_buffer;

pub use mutex_vec::MutexVecQueue;
pub use ring_buffer::RingBuffer;

/// MPSC queue trait for pending writes.
///
/// - `push`: called by multiple writer threads. `key` identifies the partition
///   (e.g. conn_id). Implementations may use it for partitioned routing.
/// - `drain_to`: called by exactly one reader thread. `partition = -1` drains
///   all partitions; `partition >= 0` drains only that partition.
pub trait MpscQueue<T>: Send + Sync {
    fn push(&self, key: usize, value: T);
    fn drain_to(&self, partition: isize, out: &mut Vec<T>);
}
