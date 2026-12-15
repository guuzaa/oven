use futures::StreamExt;
use htmd::HtmlToMarkdown;
use reqwest::{Client, StatusCode, Url, header::CONTENT_TYPE};
use std::{sync::LazyLock, time::Duration};
const SCHEME_HTTP: &str = "http";
const SCHEME_HTTPS: &str = "https";
const USER_AGENT: &str = "oven";
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 10;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

static CLIENT: LazyLock<Client> = LazyLock::new(http_client);
pub async fn get(raw: &str) -> Result<serde_json::Value, String> {
    let url = &parse_url(raw)?;
    let response = CLIENT
        .get(url.clone())
        .send()
        .await
        .map_err(|err| format!("web_fetch: {}: {}", public_url(url), err.without_url()))?;
    let status = response.status();
    if !status.is_success() {
        return Err(status_error(url, status));
    }
    let content_type = content_type_of(&response);
    let body = read_body(url, response).await?;

    Ok(serde_json::json!({"content_type": content_type,"body":body}))
}
fn http_client() -> Client {
    Client::builder()
        .timeout(FETCH_TIMEOUT)
        .redirect(reqwest::redirect::Policy::limited(MAX_REDIRECTS))
        .user_agent(USER_AGENT)
        .build()
        .expect("web_fetch http client")
}

fn parse_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    let url = Url::parse(trimmed).map_err(|_| format!("web_fetch: invalid url '{trimmed}'"))?;
    if url.scheme() != SCHEME_HTTP && url.scheme() != SCHEME_HTTPS {
        return Err(format!(
            "web_fetch: unsupported url scheme '{}'",
            url.scheme()
        ));
    }
    Ok(url)
}

fn public_url(url: &Url) -> String {
    let mut clean = url.clone();
    let _ = clean.set_password(None);
    let _ = clean.set_username("");
    clean.to_string()
}

fn status_error(url: &Url, status: StatusCode) -> String {
    format!("web_fetch: {} returned {status}", public_url(url))
}

fn content_type_of(response: &reqwest::Response) -> String {
    response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
        .to_string()
}

async fn read_body(url: &Url, response: reqwest::Response) -> Result<String, String> {
    let mut stream = response.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|err| format!("web_fetch: {}: {err}", public_url(url)))?;
        if buf.len().saturating_add(chunk.len()) > MAX_BODY_BYTES {
            return Err(format!(
                "web_fetch: {} response exceeds {MAX_BODY_BYTES} bytes",
                public_url(url)
            ));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf)
        .map_err(|_| format!("web_fetch: {} response is not valid UTF-8", public_url(url)))
}

pub fn html_to_markdown(html: &str) -> Result<String, String> {
    HtmlToMarkdown::builder()
        .skip_tags(vec!["script", "style", "noscript"])
        .build()
        .convert(html)
        .map_err(|err| format!("web_fetch: html to markdown: {err}"))
}
