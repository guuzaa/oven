use futures::StreamExt;
use reqwest::{Client, StatusCode, Url, header::CONTENT_TYPE};
use std::{sync::LazyLock, time::Duration};
const SCHEME_HTTP: &str = "http";
const SCHEME_HTTPS: &str = "https";
const USER_AGENT: &str = "oven";
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 10;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

thread_local! {static CLIENT: LazyLock<Client> = LazyLock::new(http_client);}
/// Preview grants cover only an exact HTTPS origin. No proxy, credentials,
/// redirects or secondary DNS lookup. IPv6 is unavailable in the preview.
pub fn public_get_origin(raw: &str) -> Result<String, String> {
    let url = parse_url(raw)?;
    if url.scheme() != SCHEME_HTTPS
        || url.port().is_some()
        || url.domain().is_none_or(|s| {
            !s.contains('.')
                || s.ends_with('.')
                || s.ends_with(".local")
                || s.ends_with(".localhost")
        })
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || raw.chars().any(char::is_control)
        || raw.len() > 4096
    {
        return Err(
            "web_fetch requires a public HTTPS domain on port 443 without credentials or fragment"
                .into(),
        );
    }
    Ok(url.origin().ascii_serialization())
}

fn public_v4(ip: std::net::Ipv4Addr) -> bool {
    !matches!(
        ip.octets(),
        [0 | 10 | 127 | 224..=255, ..]
            | [100, 64..=127, ..]
            | [169, 254, ..]
            | [172, 16..=31, ..]
            | [192, 0, 0 | 2, _]
            | [192, 88, 99, _]
            | [192, 168, ..]
            | [198, 18..=19, ..]
            | [198, 51, 100, _]
            | [203, 0, 113, _]
            | [168, 63, 129, 16]
    )
}

async fn pinned_client(url: &Url) -> Result<Client, String> {
    let domain = url.domain().ok_or("missing HTTPS domain")?;
    let mut addresses = tokio::time::timeout(FETCH_TIMEOUT, tokio::net::lookup_host((domain, 443)))
        .await
        .map_err(|_| "DNS timeout")?
        .map_err(|_| "DNS lookup failed")?;
    let addr = addresses
        .find(|a| matches!(a.ip(), std::net::IpAddr::V4(ip) if public_v4(ip)))
        .ok_or("no public IPv4 address")?;
    Client::builder()
        .no_proxy()
        .https_only(true)
        .resolve(domain, addr)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(FETCH_TIMEOUT)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|_| "web_fetch client unavailable".into())
}

pub async fn get(raw: &str, public_only: bool) -> Result<serde_json::Value, String> {
    let url = &parse_url(raw)?;
    let client = if public_only {
        public_get_origin(raw)?;
        pinned_client(url).await?
    } else {
        CLIENT.with(|client| Client::clone(client))
    };
    let response = client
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
    crate::environment::http(Client::builder())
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

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn scope_is_exact_and_transport_is_constrained() {
        assert_eq!(
            public_get_origin("https://DOCS.rs:443/path?q=test").unwrap(),
            "https://docs.rs"
        );
        for url in [
            "http://docs.rs/",
            "https://127.0.0.1",
            "https://[::1]",
            "https://localhost",
            "https://user@docs.rs",
            "https://docs.rs:8443",
            "https://host.local",
            "file:///tmp/example",
        ] {
            assert!(public_get_origin(url).is_err(), "{url}");
        }
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "192.168.1.1",
            "10.0.0.1",
            "100.64.0.1",
            "172.16.0.1",
            "168.63.129.16",
            "224.0.0.1",
        ] {
            assert!(!public_v4(ip.parse().unwrap()), "{ip}");
        }
        assert!(public_v4("1.1.1.1".parse().unwrap()));
    }
}
