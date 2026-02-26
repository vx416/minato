use crate::proto::http::HttpRequest;


trait HTTPHandler {
    fn handle_request(&self, request: HttpRequest) -> String;
}


trait HTTPResponseBuilder {
    fn build_response(&self, status_code: u16, body: &str) -> String;
}