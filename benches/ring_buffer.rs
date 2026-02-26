//! Benchmark: RingBuffer (lock-free) vs Mutex<Vec> for MPSC queue.
//!
//! Scenarios:
//!   - 1 writer,  1 reader
//!   - 4 writers, 1 reader
//!   - 8 writers, 1 reader
//!
//! Each writer pushes N items (simulating WsSender::send), the reader drains all.
//! Measures total throughput (push + drain) end-to-end.

use criterion::{criterion_group, criterion_main, BenchmarkId, Criterion, Throughput};
use minato::queue::RingBuffer;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const ITEMS_PER_WRITER: usize = 10_000;

/// Payload mimicking (conn_id, encoded_ws_frame).
/// 128 bytes is a realistic small WS message after encoding.
type Payload = (usize, [u8; 128]);

fn make_payload(conn_id: usize, seq: usize) -> Payload {
    let mut buf = [0u8; 128];
    buf[0] = conn_id as u8;
    buf[1] = seq as u8;
    (conn_id, buf)
}

// ---------------------------------------------------------------------------
// RingBuffer benchmark
// ---------------------------------------------------------------------------

fn bench_ring_buffer(n_writers: usize) -> usize {
    let rb = Arc::new(RingBuffer::new(4096, 4096));
    let done = Arc::new(AtomicBool::new(false));
    let total = n_writers * ITEMS_PER_WRITER;

    // Spawn writers
    let mut handles = Vec::new();
    for wid in 0..n_writers {
        let rb = Arc::clone(&rb);
        handles.push(std::thread::spawn(move || {
            for i in 0..ITEMS_PER_WRITER {
                rb.push(make_payload(wid, i));
            }
        }));
    }

    // Reader drains on current thread using batch drain
    let mut consumed = 0usize;
    let mut batch = Vec::with_capacity(4096);
    while consumed < total {
        batch.clear();
        rb.drain_batch(&mut batch);
        for item in &batch {
            std::hint::black_box(item);
        }
        consumed += batch.len();
        if consumed < total {
            std::hint::spin_loop();
        }
    }

    done.store(true, Ordering::Relaxed);
    for h in handles {
        h.join().unwrap();
    }

    consumed
}

// ---------------------------------------------------------------------------
// Mutex<Vec> benchmark
// ---------------------------------------------------------------------------

fn bench_mutex_vec(n_writers: usize) -> usize {
    let queue: Arc<Mutex<Vec<Payload>>> = Arc::new(Mutex::new(Vec::with_capacity(4096)));
    let total = n_writers * ITEMS_PER_WRITER;

    // Spawn writers
    let mut handles = Vec::new();
    for wid in 0..n_writers {
        let queue = Arc::clone(&queue);
        handles.push(std::thread::spawn(move || {
            for i in 0..ITEMS_PER_WRITER {
                queue.lock().unwrap().push(make_payload(wid, i));
            }
        }));
    }

    // Reader drains on current thread
    let mut consumed = 0usize;
    while consumed < total {
        let batch: Vec<Payload> = queue.lock().unwrap().drain(..).collect();
        for item in batch {
            std::hint::black_box(item);
            consumed += 1;
        }
        if consumed < total {
            std::hint::spin_loop();
        }
    }

    for h in handles {
        h.join().unwrap();
    }

    consumed
}

// ---------------------------------------------------------------------------
// Criterion
// ---------------------------------------------------------------------------

fn bench_mpsc_queue(c: &mut Criterion) {
    let mut group = c.benchmark_group("mpsc_queue");

    for n_writers in [1, 4, 8] {
        let total = (n_writers * ITEMS_PER_WRITER) as u64;
        group.throughput(Throughput::Elements(total));

        group.bench_with_input(
            BenchmarkId::new("ring_buffer", n_writers),
            &n_writers,
            |b, &nw| {
                b.iter(|| bench_ring_buffer(nw));
            },
        );

        group.bench_with_input(
            BenchmarkId::new("mutex_vec", n_writers),
            &n_writers,
            |b, &nw| {
                b.iter(|| bench_mutex_vec(nw));
            },
        );
    }

    group.finish();
}

criterion_group!(benches, bench_mpsc_queue);
criterion_main!(benches);
