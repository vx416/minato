use std::collections::HashMap;
use matchit::Router as MatchitRouter;
use crate::net::handler::{HttpAction, HttpHandler};
use crate::protocol::http::{HttpRequest, HttpResponse};

/// Route handler function type.
type RouteHandler = Box<dyn Fn(usize, &HttpRequest) -> HttpAction + Send + Sync>;

/// Adapter that bridges `matchit` path matching to the `HttpHandler` trait.
///
/// Maintains one `matchit::Router` per HTTP method. On each request,
/// it looks up the method tree, matches the path, injects extracted
/// params into `HttpRequest.params`, and calls the matched handler.
/// Returns 404 for unmatched routes.
pub struct MatchitHttpAdapter {
    trees: HashMap<String, MatchitRouter<RouteHandler>>,
}

impl MatchitHttpAdapter {
    pub fn new() -> Self {
        Self {
            trees: HashMap::new(),
        }
    }

    /// Insert a route. `method` is uppercased automatically.
    pub fn insert(
        mut self,
        method: &str,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        let tree = self.trees
            .entry(method.to_ascii_uppercase())
            .or_insert_with(MatchitRouter::new);
        tree.insert(path, Box::new(handler))
            .expect("failed to insert route");
        self
    }
}

impl HttpHandler for MatchitHttpAdapter {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
        let tree = match self.trees.get(&request.method) {
            Some(t) => t,
            None => return HttpAction::Response(HttpResponse::not_found(request)),
        };

        match tree.at(&request.path) {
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

    fn response_body(action: &HttpAction) -> Option<String> {
        match action {
            HttpAction::Response(resp) => Some(String::from_utf8_lossy(&resp.body).to_string()),
            _ => None,
        }
    }

    fn is_not_found(action: &HttpAction) -> bool {
        match action {
            HttpAction::Response(resp) => resp.get_status_code() == 404,
            _ => false,
        }
    }

    #[test]
    fn test_basic_get_route() {
        let adapter = MatchitHttpAdapter::new()
            .insert("GET", "/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            });

        let req = make_request("GET", "/health");
        let action = adapter.on_request(0, &req);
        assert_eq!(response_body(&action), Some("ok".to_string()));
    }

    #[test]
    fn test_path_params_extraction() {
        let adapter = MatchitHttpAdapter::new()
            .insert("GET", "/users/{id}", |_, req| {
                let id = req.params.get("id").unwrap().clone();
                HttpAction::Response(HttpResponse::ok(req).text(&id))
            });

        let req = make_request("GET", "/users/42");
        let action = adapter.on_request(0, &req);
        assert_eq!(response_body(&action), Some("42".to_string()));
    }

    #[test]
    fn test_404_unmatched_path() {
        let adapter = MatchitHttpAdapter::new()
            .insert("GET", "/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            });

        let req = make_request("GET", "/nonexistent");
        let action = adapter.on_request(0, &req);
        assert!(is_not_found(&action));
    }

    #[test]
    fn test_404_unmatched_method() {
        let adapter = MatchitHttpAdapter::new()
            .insert("GET", "/health", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("ok"))
            });

        let req = make_request("POST", "/health");
        let action = adapter.on_request(0, &req);
        assert!(is_not_found(&action));
    }

    #[test]
    fn test_multiple_methods_same_path() {
        let adapter = MatchitHttpAdapter::new()
            .insert("GET", "/api/data", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("get"))
            })
            .insert("POST", "/api/data", |_, req| {
                HttpAction::Response(HttpResponse::ok(req).text("post"))
            });

        let get_req = make_request("GET", "/api/data");
        assert_eq!(response_body(&adapter.on_request(0, &get_req)), Some("get".to_string()));

        let post_req = make_request("POST", "/api/data");
        assert_eq!(response_body(&adapter.on_request(0, &post_req)), Some("post".to_string()));
    }
}
