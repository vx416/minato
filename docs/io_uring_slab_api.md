# io_uring Slab Buffer 管理 API

## 概述

`IoUringRuntime` 使用 `Slab` 來管理 I/O buffer，實現自動的 buffer 分配和數據獲取。

## 核心設計理念

### 1. 自動化的 Buffer 管理

- **讀操作**: `submit_read()` 內部自動分配 buffer
- **寫操作**: `submit_write()` 接受外部傳入的數據
- **自動清理**: 從 CQ 讀取完成事件時，自動從 Slab 取出數據並放入 `Completion`

### 2. 簡化的 API

```rust
// 讀取：一行搞定
runtime.submit_read(fd, size, offset)?;
let completions = runtime.wait_completions(1)?;
let data = completions[0].data().unwrap();

// 寫入：直接傳入數據
let data = b"Hello".to_vec();
runtime.submit_write(fd, data, offset)?;
```

### 3. 數據流

```
讀操作:
submit_read(fd, size, offset)
  ↓ 內部分配 buffer
  ↓ user_data = slab.insert(buffer)
  ↓ 提交 io_uring read op
  ↓
read_completion()
  ↓ 從 CQ 讀取
  ↓ buffer = slab.remove(user_data)
  ↓ buffer.truncate(result) // 只保留實際讀取的數據
  ↓
Completion { data: Some(buffer) }

寫操作:
submit_write(fd, data, offset)
  ↓ user_data = slab.insert(data)
  ↓ 提交 io_uring write op
  ↓
read_completion()
  ↓ 從 CQ 讀取
  ↓ slab.remove(user_data) // 清理 buffer
  ↓
Completion { data: None } // 寫操作不返回數據
```

## API 參考

### 提交操作

#### `submit_read(fd: RawFd, size: usize, offset: u64) -> io::Result<u64>`

提交讀操作。內部會分配 `size` 大小的 buffer。

**參數:**
- `fd`: 文件描述符
- `size`: buffer 大小
- `offset`: 讀取偏移量

**返回:** user_data (用於追蹤，通常不需要手動使用)

```rust
let user_data = runtime.submit_read(fd, 4096, 0)?;
runtime.submit()?;

let completions = runtime.wait_completions(1)?;
if let Some(data) = completions[0].data() {
    println!("讀取到: {:?}", data);
}
```

#### `submit_write(fd: RawFd, data: Vec<u8>, offset: u64) -> io::Result<u64>`

提交寫操作。接受外部傳入的數據。

**參數:**
- `fd`: 文件描述符
- `data`: 要寫入的數據
- `offset`: 寫入偏移量

**返回:** user_data

```rust
let data = b"Hello, World!".to_vec();
runtime.submit_write(fd, data, 0)?;
runtime.submit()?;

let completions = runtime.wait_completions(1)?;
if completions[0].is_success() {
    println!("寫入了 {} 字節", completions[0].bytes().unwrap());
}
```

#### `submit_accept(fd: RawFd) -> io::Result<u64>`

提交 accept 操作。

#### `submit_close(fd: RawFd) -> io::Result<u64>`

提交 close 操作。

#### `submit_timeout(duration_ns: u64) -> io::Result<u64>`

提交超時操作。

### 完成事件

#### `Completion` 結構體

```rust
pub struct Completion {
    pub user_data: u64,
    pub result: i32,
    pub flags: u32,
    pub data: Option<Vec<u8>>,  // 讀取到的數據
}
```

**方法:**

- `is_success() -> bool`: 判斷操作是否成功
- `error() -> Option<io::Error>`: 獲取錯誤（如果失敗）
- `bytes() -> Option<usize>`: 獲取操作的字節數
- `data() -> Option<&[u8]>`: 獲取數據的引用
- `take_data(self) -> Option<Vec<u8>>`: 消費 Completion 並獲取數據的所有權

### 讀取完成事件

#### `read_completion() -> Option<Completion>`

從 CQ 讀取單個完成事件（非阻塞）。

自動從 Slab 中取出對應的 buffer 並放入 `Completion.data`。

```rust
if let Some(completion) = runtime.read_completion() {
    if let Some(data) = completion.data() {
        process_data(data);
    }
}
```

#### `read_completions(max_count: usize) -> Vec<Completion>`

從 CQ 讀取最多 N 個完成事件（非阻塞）。

#### `peek_completions() -> Vec<Completion>`

讀取所有可用的完成事件（非阻塞）。

#### `wait_completions(min_complete: usize) -> io::Result<Vec<Completion>>`

阻塞等待至少 N 個完成事件。

```rust
let completions = runtime.wait_completions(5)?;
for completion in completions {
    if let Some(data) = completion.data() {
        println!("讀取: {:?}", data);
    }
}
```

## 使用模式

### 模式 1: 簡單讀取

```rust
let mut runtime = IoUringRuntime::new()?;
let file = File::open("file.txt")?;

// 提交讀操作
runtime.submit_read(file.as_raw_fd(), 4096, 0)?;
runtime.submit()?;

// 等待完成，數據直接在 completion 中
let completions = runtime.wait_completions(1)?;
if let Some(data) = completions[0].data() {
    println!("讀取到 {} 字節", data.len());
}
```

### 模式 2: 批量讀取

```rust
let mut runtime = IoUringRuntime::new()?;

// 提交多個讀操作
for fd in file_descriptors {
    runtime.submit_read(fd, 4096, 0)?;
}

runtime.submit()?;

// 批量處理
let completions = runtime.wait_completions(file_descriptors.len())?;
for completion in completions {
    if let Some(data) = completion.data() {
        process_data(data);
    }
}
```

### 模式 3: 讀取後處理

```rust
let mut runtime = IoUringRuntime::new()?;

// 讀取
runtime.submit_read(fd, 4096, 0)?;
runtime.submit()?;

let completions = runtime.wait_completions(1)?;

// 取出數據並處理
if let Some(mut data) = completions[0].take_data() {
    // 處理數據
    transform(&mut data);

    // 寫入到另一個文件
    runtime.submit_write(output_fd, data, 0)?;
    runtime.submit()?;
}
```

### 模式 4: 並發讀取不同偏移量

```rust
let mut runtime = IoUringRuntime::new()?;

// 並發讀取同一個文件的不同部分
let offsets = [0, 4096, 8192, 12288];
for &offset in &offsets {
    runtime.submit_read(fd, 4096, offset)?;
}

runtime.submit()?;

// 收集所有數據
let completions = runtime.wait_completions(4)?;
let mut all_data = Vec::new();
for completion in completions {
    if let Some(data) = completion.take_data() {
        all_data.extend(data);
    }
}
```

### 模式 5: 寫入

```rust
let mut runtime = IoUringRuntime::new()?;

// 準備數據
let data = b"Hello, io_uring!".to_vec();

// 提交寫入
runtime.submit_write(fd, data, 0)?;
runtime.submit()?;

// 確認寫入成功
let completions = runtime.wait_completions(1)?;
if completions[0].is_success() {
    println!("成功寫入 {} 字節", completions[0].bytes().unwrap());
}
```

### 模式 6: 流式處理

```rust
let mut runtime = IoUringRuntime::new()?;

// 持續讀取並處理
loop {
    runtime.submit_read(fd, 4096, current_offset)?;
    runtime.submit()?;

    let completions = runtime.wait_completions(1)?;

    if let Some(data) = completions[0].take_data() {
        if data.is_empty() {
            break; // EOF
        }

        process_chunk(&data);
        current_offset += data.len() as u64;
    } else {
        break; // 錯誤
    }
}
```

## 性能優化建議

### 1. 批量提交

一次提交多個操作可以減少系統調用：

```rust
// 好：批量提交
for fd in fds {
    runtime.submit_read(fd, 4096, 0)?;
}
runtime.submit()?; // 只調用一次

// 差：逐個提交
for fd in fds {
    runtime.submit_read(fd, 4096, 0)?;
    runtime.submit()?; // 調用多次
}
```

### 2. 選擇合適的 Buffer 大小

- 小文件：使用較小的 buffer (1-4KB)
- 大文件順序讀取：使用較大的 buffer (64-128KB)
- 隨機讀取：使用中等大小 (4-16KB)

### 3. 預估完成數量

使用 `wait_completions()` 時，精確指定預期的完成數量：

```rust
// 提交了 10 個操作
for _ in 0..10 {
    runtime.submit_read(fd, 4096, offset)?;
}
runtime.submit()?;

// 精確等待 10 個完成
let completions = runtime.wait_completions(10)?;
```

### 4. 避免頻繁的小 I/O

合併小的讀寫操作：

```rust
// 差：多次小讀取
for i in 0..100 {
    runtime.submit_read(fd, 10, i * 10)?;
}

// 好：一次大讀取
runtime.submit_read(fd, 1000, 0)?;
```

## 錯誤處理

```rust
let completions = runtime.wait_completions(1)?;

for completion in completions {
    if completion.is_success() {
        // 成功
        if let Some(data) = completion.data() {
            process_data(data);
        }
    } else {
        // 失敗
        if let Some(err) = completion.error() {
            eprintln!("I/O 錯誤: {}", err);
        }
    }
}
```

## 注意事項

1. **自動清理**: 從 CQ 讀取完成事件時，會自動從 Slab 中移除對應的 buffer，無需手動清理

2. **數據所有權**:
   - `completion.data()` 返回引用，不轉移所有權
   - `completion.take_data()` 消費 completion 並轉移所有權

3. **buffer 截斷**: 讀取操作完成後，buffer 會自動截斷到實際讀取的長度

4. **寫操作的 data**: 寫操作的 completion 中 `data` 為 `None`，因為不需要返回數據

5. **錯誤時的清理**: 即使操作失敗，也會自動從 Slab 中清理 buffer

6. **user_data 空間**:
   - Slab key: 從 0 開始遞增
   - accept/close/timeout: 使用高位（從 u64::MAX 遞減）

## 與傳統方式的對比

### 傳統方式（手動管理）

```rust
// 1. 手動分配 buffer
let mut buf = vec![0u8; 4096];

// 2. 手動管理 user_data 映射
let user_data = next_id();
buffer_map.insert(user_data, &mut buf);

// 3. 提交
submit_read(fd, &mut buf, user_data)?;

// 4. 完成後手動查找 buffer
let completion = read_completion()?;
let buf = buffer_map.get(completion.user_data)?;

// 5. 手動清理
buffer_map.remove(completion.user_data);
```

### 新方式（自動管理）

```rust
// 一步到位
runtime.submit_read(fd, 4096, 0)?;
let completions = runtime.wait_completions(1)?;
let data = completions[0].data().unwrap();
```

簡潔、安全、不易出錯！
