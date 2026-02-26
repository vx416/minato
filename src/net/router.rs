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
        todo!()
    }

    // implementation: http-router-adapter_task_3
    pub fn route(
        self,
        method: &str,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        todo!()
    }

    // implementation: http-router-adapter_task_3
    pub fn get(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        todo!()
    }

    // implementation: http-router-adapter_task_3
    pub fn post(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        todo!()
    }

    // implementation: http-router-adapter_task_3
    pub fn put(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        todo!()
    }

    // implementation: http-router-adapter_task_3
    pub fn delete(
        self,
        path: &str,
        handler: impl Fn(usize, &HttpRequest) -> HttpAction + Send + Sync + 'static,
    ) -> Self {
        todo!()
    }
}

// implementation: http-router-adapter_task_3
impl HttpHandler for Router {
    fn on_request(&self, conn_id: usize, request: &HttpRequest) -> HttpAction {
        todo!()
    }
}

// implementation: http-router-adapter_task_4
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_basic_get_route() {
        todo!()
    }

    #[test]
    fn test_path_params_extraction() {
        todo!()
    }

    #[test]
    fn test_404_unmatched_path() {
        todo!()
    }

    #[test]
    fn test_404_unmatched_method() {
        todo!()
    }

    #[test]
    fn test_multiple_methods_same_path() {
        todo!()
    }
}
