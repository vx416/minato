# HTTP Router Adapter (matchit)

**Type:** feature

---

## Problem

The `HttpHandler` trait requires users to manually match paths and methods inside `on_request()`. There's no routing layer — users would need to write nested if/else or match statements to dispatch different paths to different logic. This is tedious and error-prone for anything beyond trivial use cases.

## Expected Behavior

A `Router` struct that wraps the `matchit` crate (radix tree path matching) and implements the `HttpHandler` trait. Users define routes with a builder pattern, and the router dispatches requests to the correct handler based on method + path. Path parameters (e.g., `/users/:id`) are automatically extracted and injected into `HttpRequest.params`.

## Actual Behavior

No routing exists. Users must implement `HttpHandler::on_request()` with manual path matching.

---

## Solution Summary

Add a `Router` struct in a new `net/router.rs` module. It uses `matchit::Router` internally — one radix tree per HTTP method. The `Router` implements `HttpHandler`, so it plugs directly into the existing server/ConnManager architecture. Path parameters from matchit are injected into `HttpRequest.params` (a new `HashMap<String, String>` field) before the route handler is called.

## Change Scope

| Module | Description | Change Scope |
|--------|-------------|--------------|
| `net/router.rs` (new) | Router adapter | New file. `Router` struct with builder methods (`get()`, `post()`, `put()`, `delete()`, `route()`). Implements `HttpHandler`. Uses `matchit` crate for path matching. Handles 404 for unmatched routes. |
| `protocol/http.rs` | HttpRequest struct | Add `params: HashMap<String, String>` field to `HttpRequest`. Default to empty. Update `from_bytes()` and constructors accordingly. |
| `Cargo.toml` | Dependencies | Add `matchit` crate dependency. |
| `main.rs` | Example usage | Update to use `Router` instead of raw `HttpHandler` impl. |

---

## Detailed Design

### Router API

```rust
use matchit::Router as MatchitRouter;

type RouteHandler = Box<dyn Fn(usize, &HttpRequest) -> HttpAction + Send + Sync>;

pub struct Router {
    routes: HashMap<String, MatchitRouter<RouteHandler>>,  // HTTP method → radix tree
}

impl Router {
    pub fn new() -> Self;
    pub fn route(self, method: &str, path: &str, handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static) -> Self;
    pub fn get(self, path: &str, handler: ...) -> Self;
    pub fn post(self, path: &str, handler: ...) -> Self;
    pub fn put(self, path: &str, handler: ...) -> Self;
    pub fn delete(self, path: &str, handler: ...) -> Self;
}

impl HttpHandler for Router {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
        let method_router = match self.routes.get(&request.method) {
            Some(r) => r,
            None => return HttpAction::Response(HttpResponse::not_found(request)),
        };

        match method_router.at(&request.path) {
            Ok(matched) => {
                let mut req = request.clone();
                req.params = matched.params.iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                (matched.value)(conn_id, &req)
            }
            Err(_) => HttpAction::Response(HttpResponse::not_found(request)),
        }
    }
}
```

### Usage Example

```rust
let router = Router::new()
    .get("/ws", |_, _| HttpAction::UpgradeWebSocket)
    .get("/health", |_, req| HttpAction::Response(HttpResponse::ok(req).text("ok")))
    .get("/users/:id", |_, req| {
        let id = req.params.get("id").unwrap();
        HttpAction::Response(HttpResponse::ok(req).json(&format!(r#"{{"id":"{}"}}"#, id)))
    })
    .post("/api/echo", |_, req| {
        HttpAction::Response(HttpResponse::ok(req).body(req.body.clone()))
    });

start(config, router, ws_handler).unwrap();
```

### HttpRequest Change

```rust
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub version: u8,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
    pub params: HashMap<String, String>,  // NEW: populated by router
}
```

### Implementation Tasks

| # | Task | Depends On |
|---|------|------------|
| 1 | Add `params` field to `HttpRequest`, update constructors and `from_bytes()` | — |
| 2 | Add `matchit` to Cargo.toml | — |
| 3 | Create `net/router.rs`: Router struct, builder methods, `HttpHandler` impl | 1, 2 |
| 4 | Add tests: route matching, path params extraction, 404 handling, method dispatch | 3 |
| 5 | Update `main.rs` example | 3 |

### Dependencies

- **matchit** (crates.io): Radix tree path matcher. Used by axum. Zero-allocation matching. MIT license.

### Trade-offs

- **matchit vs route-recognizer vs path-tree**: matchit is the fastest (radix tree), most widely used (axum dependency), and has the cleanest API. Clear winner.
- **Params in HttpRequest vs separate argument**: Injecting into HttpRequest keeps the handler signature simple (`conn_id, &HttpRequest → HttpAction`). No need for a wrapper type or extra argument.
- **Clone HttpRequest for param injection**: Necessary because the router needs to mutate the request to add params. HttpRequest is small (just strings), so cloning is cheap. Could optimize later with `Cow` if needed.
