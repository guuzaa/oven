use futures::StreamExt;
use reqwest::{Client, StatusCode, Url, header::CONTENT_TYPE};
use std::{
    net::{IpAddr, SocketAddr},
    sync::LazyLock,
    time::Duration,
};
const SCHEME_HTTP: &str = "http";
const SCHEME_HTTPS: &str = "https";
const USER_AGENT: &str = "oven";
const FETCH_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_REDIRECTS: usize = 10;
const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

thread_local! {static CLIENT: LazyLock<Client> = LazyLock::new(http_client);}
/// Parse before authorization. Reject ambiguous spellings before URL normalization.
pub fn public_get_origin(raw: &str) -> Result<String, String> {
    if raw.len() > 4096
        || !raw
            .get(..8)
            .is_some_and(|s| s.eq_ignore_ascii_case("https://"))
        || raw
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
        || raw[8..]
            .split(['/', '?', '#'])
            .next()
            .is_none_or(|authority| authority.is_empty() || authority.contains(['@', '%']))
    {
        return Err("invalid public HTTPS URL".into());
    }
    let url = Url::parse(raw).map_err(|_| "invalid public HTTPS URL")?;
    if url.scheme() != SCHEME_HTTPS
        || url.port().is_some()
        || url.domain().is_none_or(|s| {
            !s.contains('.')
                || s.len() > 253
                || s.split('.').any(|label| {
                    label.is_empty()
                        || label.len() > 63
                        || label.starts_with('-')
                        || label.ends_with('-')
                        || !label
                            .bytes()
                            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                })
                || s.ends_with(".internal")
                || s.ends_with(".home.arpa")
                || s.ends_with(".local")
                || s.ends_with(".localhost")
        })
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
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

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => public_v4(ip),
        // Only ordinary global unicast. Exclude special assignments, docs,
        // 6to4, IPv4-mapped addresses and translation prefixes.
        IpAddr::V6(ip) => {
            let [a, b, ..] = ip.segments();
            (0x2000..=0x3fff).contains(&a)
                && !matches!(
                    (a, b),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

fn pin(addresses: impl Iterator<Item = SocketAddr>) -> Result<SocketAddr, String> {
    let mut selected: Option<SocketAddr> = None;
    for addr in addresses {
        if addr.port() != 443 || !public_ip(addr.ip()) {
            return Err("web_fetch refused non-public DNS answer".into());
        }
        if selected.is_none_or(|a| a.is_ipv6() && addr.is_ipv4()) {
            selected = Some(addr);
        }
    }
    selected.ok_or_else(|| "no public HTTPS address".into())
}

fn pinned_client(domain: &str, addr: SocketAddr) -> Result<Client, String> {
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

async fn redirect(
    current: &Url,
    location: &str,
    services: &dyn crate::Services,
) -> Result<Url, String> {
    if location.len() > 4096
        || location
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("invalid redirect".into());
    }
    let target = current.join(location).map_err(|_| "invalid redirect")?;
    public_get_origin(target.as_str())?;
    // A one-shot grant covers only the URL shown. The session approval
    // service can authorize a matching origin without asking again.
    let args = serde_json::json!({"url":target.as_str()});
    if !matches!(
        services.authorize(crate::Operation::Get, &args).await?,
        crate::Execution::Restricted
    ) {
        return Err("web_fetch policy changed".into());
    }
    Ok(target)
}

pub async fn public_get(
    raw: &str,
    services: &dyn crate::Services,
) -> Result<serde_json::Value, String> {
    public_get_origin(raw)?;
    let mut url = Url::parse(raw).map_err(|_| "invalid HTTPS URL")?;
    let mut remaining = FETCH_TIMEOUT;
    for hop in 0..=MAX_REDIRECTS {
        let start = tokio::time::Instant::now();
        let response = tokio::time::timeout(remaining, async {
            let domain = url.domain().ok_or("missing HTTPS domain")?;
            let addr = pin(tokio::net::lookup_host((domain, 443))
                .await
                .map_err(|_| "DNS lookup failed")?)?;
            let response = pinned_client(domain, addr)?
                .get(url.clone())
                .send()
                .await
                .map_err(|_| "web_fetch HTTPS request failed")?;
            if response.remote_addr() != Some(addr) {
                return Err("web_fetch peer mismatch".to_owned());
            }
            Ok(response)
        })
        .await
        .map_err(|_| "web_fetch timeout")??;
        remaining = remaining
            .checked_sub(start.elapsed())
            .ok_or("web_fetch timeout")?;
        if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
            return tokio::time::timeout(remaining, finish(&url, response))
                .await
                .map_err(|_| "web_fetch timeout")?;
        }
        if hop == MAX_REDIRECTS {
            break;
        }
        let location = response
            .headers()
            .get(reqwest::header::LOCATION)
            .and_then(|v| v.to_str().ok())
            .ok_or("missing redirect location")?
            .to_owned();
        drop(response);
        url = redirect(&url, &location, services).await?;
    }
    Err("web_fetch redirect limit".into())
}

pub async fn get(raw: &str) -> Result<serde_json::Value, String> {
    let url = &parse_url(raw)?;
    let client = CLIENT.with(|client| Client::clone(client));
    let response = client
        .get(url.clone())
        .send()
        .await
        .map_err(|err| format!("web_fetch: {}: {}", public_url(url), err.without_url()))?;
    finish(url, response).await
}
async fn finish(url: &Url, response: reqwest::Response) -> Result<serde_json::Value, String> {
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
    clean.set_query(None);
    clean.set_fragment(None);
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
        let chunk =
            chunk.map_err(|_| format!("web_fetch: {}: body read failed", public_url(url)))?;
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

    #[tokio::test]
    async fn transport_uses_the_pinned_socket_and_skips_the_session_proxy() {
        // Exercise the connector separately from the public-IP filter. Both
        // sockets are fixtures. Neither can complete a TLS handshake.
        use tokio::net::TcpListener;
        let peer = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy = TcpListener::bind("127.0.0.1:0").await.unwrap();
        crate::environment::install(std::sync::Arc::new(crate::environment::Environment::from(
            [(
                "HTTPS_PROXY".into(),
                format!("http://{}", proxy.local_addr().unwrap()),
            )],
        )));
        let addr = peer.local_addr().unwrap();
        let client = pinned_client("fixture.invalid", addr).unwrap();
        let send = client
            .get(format!("https://fixture.invalid:{}/", addr.port()))
            .send();
        tokio::select! {
            result = peer.accept() => { result.unwrap(); }
            _ = proxy.accept() => panic!("session proxy used"),
            response = send => panic!("pinned socket was not reached: {response:?}"),
            _ = tokio::time::sleep(Duration::from_secs(3)) => panic!("pinned socket timeout"),
        }
    }

    #[test]
    fn rejects_mixed_answers_and_rechecks_each_resolution() {
        let safe = "1.1.1.1:443".parse::<SocketAddr>().unwrap();
        assert_eq!(pin([safe].into_iter()).unwrap(), safe);
        for ip in [
            "127.0.0.1",
            "169.254.169.254",
            "0.0.0.0",
            "::1",
            "::ffff:1.1.1.1",
            "fc00::1",
            "fe80::1",
            "2001:db8::1",
            "64:ff9b::1",
            "2002::1",
            "ff02::1",
        ] {
            let blocked = SocketAddr::new(ip.parse().unwrap(), 443);
            assert!(pin([safe, blocked].into_iter()).is_err(), "{ip}");
            assert!(pin([blocked].into_iter()).is_err());
        }
        assert!(pin(std::iter::empty()).is_err());
        assert!(public_ip("2606:4700:4700::1111".parse().unwrap()));
    }

    #[tokio::test]
    async fn redirects_require_the_actual_next_url_before_connecting() {
        use crate::{Execution, Operation, Services};
        use serde_json::Value;
        #[derive(Default)]
        struct Gate(std::sync::Mutex<Vec<String>>);
        #[async_trait::async_trait]
        impl Services for Gate {
            async fn authorize(&self, op: Operation, args: &Value) -> Result<Execution, String> {
                assert_eq!(op, Operation::Get);
                self.0
                    .lock()
                    .unwrap()
                    .push(args["url"].as_str().unwrap().into());
                Err("denied".into())
            }
            async fn session(&self, _: Operation, _: &Value) -> Result<Value, String> {
                unreachable!()
            }
        }
        let gate = Gate::default();
        let url = Url::parse("https://docs.rs/path?key=secret").unwrap();
        assert!(!public_url(&url).contains("secret"));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let local = format!("https://{}/", listener.local_addr().unwrap());
        for target in [
            &local,
            "https://[::1]",
            "http://docs.rs",
            "https://name@docs.rs",
            "https://aws.internal",
        ] {
            assert!(redirect(&url, target, &gate).await.is_err());
        }
        assert!(gate.0.lock().unwrap().is_empty());
        for target in ["../new", "//example.org/new"] {
            assert_eq!(redirect(&url, target, &gate).await.unwrap_err(), "denied");
        }
        assert_eq!(
            *gate.0.lock().unwrap(),
            ["https://docs.rs/new", "https://example.org/new"]
        );
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }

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
