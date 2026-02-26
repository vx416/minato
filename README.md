# Minato

Minato is a high‑performance websocket server built on the io_uring kernel interface.

# Project Purpose

Websocket servers are essential for real‑time communication. Traditional implementations often rely on blocking I/O with a thread per TCP connection, which doesn’t scale due to high memory usage. A common improvement is non‑blocking I/O with epoll.  
io_uring is a newer kernel interface that can outperform epoll by supporting asynchronous read/write and reducing system call overhead.

# Project Layout

`src/runtime` — handles system‑level calls (e.g., io_uring)  
`src/net` — starts the TCP server, accepts connections, sends/receives data  
`src/protocol` — parses HTTP and websocket payloads  
`src/handler` — defines handler interfaces to be implemented with specific business logic.
`src/metrics` — collects server metrics (e.g., connection count, latency)
