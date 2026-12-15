use super::*;
use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const PAGE_HTML: &str = "<!DOCTYPE html><html><body><h1>Title</h1><p>Hello <a href=\"https://example.com/docs\">docs</a></p><script>secret()</script></body></html>";
const CONTENT_TYPE_HTML: &str = "text/html; charset=utf-8";
const NOT_FOUND: &str = "404 Not Found";
const SCRIPT_BODY: &str = "secret()";
const UNSUPPORTED_SCHEME: &str = "web_fetch: unsupported url scheme 'file'";
const MARKDOWN_PAGE: &str = "# Title\n\nHello [docs](https://example.com/docs)\n";

async fn serve(status: u16, content_type: &str, body: &str) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("GET"))
        .and(path("/page"))
        .respond_with(ResponseTemplate::new(status).set_body_raw(body, content_type))
        .mount(&server)
        .await;
    server
}

fn page_url(server: &MockServer) -> String {
    format!("{}/page", server.uri())
}

#[test]
fn view_names_the_url() {
    let view = WebFetchTool::view_input(&json!({
        "url": "https://example.com/docs",
    }));
    assert_eq!(
        view.summary,
        format!("{} https://example.com/docs", WebFetchTool::VERB)
    );
    assert!(view.collapse);
    assert_eq!(
        WebFetchTool::view_input(&json!({})).summary,
        WebFetchTool::VERB
    );
}

#[tokio::test]
async fn returns_html_as_markdown() {
    let server = serve(200, CONTENT_TYPE_HTML, PAGE_HTML).await;
    let tool = WebFetchTool::default();
    let ToolOutcome { output: out, .. } = tool
        .run(&json!({ "url": page_url(&server) }), &test_context())
        .await
        .unwrap();
    assert_eq!(out, MARKDOWN_PAGE);
    assert!(!out.contains(SCRIPT_BODY));
    assert!(!out.contains("<h1>"));
}

#[tokio::test]
async fn fetch_failure_returns_an_error() {
    let server = serve(404, CONTENT_TYPE_HTML, "missing").await;
    let tool = WebFetchTool::new();
    let url = page_url(&server);
    let err = tool
        .run(&json!({ "url": url }), &test_context())
        .await
        .unwrap_err();
    assert_eq!(
        err.message,
        format!("web_fetch: {url} returned {NOT_FOUND}")
    );
}

#[tokio::test]
async fn rejects_non_http_url() {
    let tool = WebFetchTool::new();
    let err = tool
        .run(&json!({ "url": "file:///etc/passwd" }), &test_context())
        .await
        .unwrap_err();
    assert_eq!(err.message, UNSUPPORTED_SCHEME);
}
