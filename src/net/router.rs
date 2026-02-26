use std::collections::HashMap;
use matchit::Router as MatchitRouter;
use crate::net::server::{HttpAction, HttpHandler};
use crate::protocol::http::{HttpRequest, HttpResponse};

// implementation: http-router-adapter_task_3
/// Handler function type for route callbacks
pub type RouteHandler = Box<dyn Fn(usize, &HttpRequest) -> HttpAction + Send + Sync>;

// implementation: http-router-adapter_task_3
/// HTTP Router that dispatches requests based on method + path using radix trees.
/// Implements `HttpHandler` so it plugs directly into the server architecture.
pub struct Router {
    routes: HashMap<String, MatchitRouter<RouteHandler>>,
}

impl Router {
    // implementation: http-router-adapter_task_3
    pub fn new() -> Self {
        Self {
            routes: HashMap::new(),
        }
    }

    // implementation: http-router-adapter_task_3
    pub fn route(
        mut self,
        method: &str,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        let method_router = self.routes
            .entry(method.to_ascii_uppercase())
            .or_insert_with(MatchitRouter::new);
        method_router
            .insert(path, Box::new(handler))
            .expect("failed to insert route");
        self
    }

    // implementation: http-router-adapter_task_3
    pub fn get(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        self.route("GET", path, handler)
    }

    // implementation: http-router-adapter_task_3
    pub fn post(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        self.route("POST", path, handler)
    }

    // implementation: http-router-adapter_task_3
    pub fn put(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        self.route("PUT", path, handler)
    }

    // implementation: http-router-adapter_task_3
    pub fn delete(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        self.route("DELETE", path, handler)
    }
}

// implementation: http-router-adapter_task_3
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

// implementation: http-router-adapter_task_4
#[cfg(test)]
mod tests {
    use super::*;

    fn make_request(method: &str, path: &str) -> HttpRequest {
        HttpRequest {
            method: method.to_string(),
            path: path.to_string(),
            version: 1,
            headers: HashMap::new(),
            body: Vec::new(),
            params: HashMap::new(),
        }
    }

    fn is_not_found(action: &HttpAction) -> bool {
        match action {
            HttpAction::Response(resp) => resp.get_status_code() == 404,
            _ => false,
        }
    }

    fn response_body(action: &HttpAction) -> Option<String> {
        match action {
            HttpAction::Response(resp) => Some(String::from_utf8_lossy(&resp.body).to_string()),
            _ => None,
        }
    }

    #[test]
    fn test_basic_get_route() {
        let router = Router::new()
            .get("/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            });

        let req = make_request("GET", "/health");
        let action = router.on_request(0, &req);
        assert_eq!(response_body(&action), Some("ok".to_string()));
    }

    #[test]
    fn test_path_params_extraction() {
        let router = Router::new()
            .get("/users/{id}", |_, req| {
                let id = req.params.get("id").unwrap().clone();
                HttpAction::Response(HttpResponse::ok(req).text(&id))
            });

        let req = make_request("GET", "/users/42");
        let action = router.on_request(0, &req);
        assert_eq!(response_body(&action), Some("42".to_string()));
    }

    #[test]
    fn test_404_unmatched_path() {
        let router = Router::new()
            .get("/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            });

        let req = make_request("GET", "/nonexistent");
        let action = router.on_request(0, &req);
        assert!(is_not_found(&action));
    }

    #[test]
    fn test_404_unmatched_method() {
        let router = Router::new()
            .get("/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            });

        let req = make_request("POST", "/health");
        let action = router.on_request(0, &req);
        assert!(is_not_found(&action));
    }

    #[test]
    fn test_multiple_methods_same_path() {
        let router = Router::new()
            .get("/api/data", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("get"))
            })
            .post("/api/data", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("post"))
            });

        let get_req = make_request("GET", "/api/data");
        assert_eq!(response_body(&router.on_request(0, &get_req)), Some("get".to_string()));

        let post_req = make_request("POST", "/api/data");
        assert_eq!(response_body(&router.on_request(0, &post_req)), Some("post".to_string()));
    }
}
