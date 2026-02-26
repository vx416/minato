//! Simple Mutex<Vec> MPSC queue — baseline for comparison.

use super::MpscQueue;
use std::sync::Mutex;

pub struct MutexVecQueue<T> {
    inner: Mutex<Vec<T>>,
}

impl<T> MutexVecQueue<T> {
    pub fn new(capacity: usize) -> Self {
        MutexVecQueue {
            inner: Mutex::new(Vec::with_capacity(capacity)),
        }
    }
}

impl<T: Send> MpscQueue<T> for MutexVecQueue<T> {
    fn push(&self, _key: usize, value: T) {
        self.inner.lock().unwrap().push(value);
    }

    fn drain_to(&self, _partition: isize, out: &mut Vec<T>) {
        out.extend(self.inner.lock().unwrap().drain(..));
    }
}
