//! A session runs on its own current-thread executor. Its blocking pool
//! inherits the same immutable context via Builder::on_thread_start.
use std::{cell::OnceCell, collections::BTreeMap, env, sync::Arc};

pub type Environment = BTreeMap<String, String>;
thread_local! {
    static LOCAL:OnceCell<Arc<Environment>>=const {OnceCell::new()};
}

pub fn install(environment: Arc<Environment>) {
    LOCAL.with(|slot| assert!(slot.set(environment).is_ok()));
}

pub fn capture() -> Environment {
    env::vars_os()
        .filter_map(|(k, v)| {
            let key = k.into_string().ok()?;
            #[cfg(windows)]
            let key = key.to_uppercase();
            if !matches!(
                key.as_str(),
                "PATH"
                    | "HOME"
                    | "USER"
                    | "SHELL"
                    | "LANG"
                    | "TMPDIR"
                    | "TMP"
                    | "TEMP"
                    | "TERM"
                    | "VIRTUAL_ENV"
                    | "SSH_AUTH_SOCK"
                    | "CARGO_HOME"
                    | "RUSTUP_HOME"
                    | "GOPATH"
                    | "JAVA_HOME"
                    | "PYTHONPATH"
                    | "NODE_PATH"
                    | "NVM_BIN"
                    | "OVEN_API_KEY"
                    | "OVEN_MODEL"
                    | "OVEN_BASE_URL"
                    | "OVEN_NO_PLUGINS"
                    | "HTTP_PROXY"
                    | "HTTPS_PROXY"
                    | "ALL_PROXY"
                    | "NO_PROXY"
                    | "http_proxy"
                    | "https_proxy"
                    | "all_proxy"
                    | "no_proxy"
                    | "USERPROFILE"
                    | "APPDATA"
                    | "LOCALAPPDATA"
                    | "PATHEXT"
                    | "COMSPEC"
                    | "SYSTEMROOT"
                    | "WINDIR"
                    | "PROGRAMFILES"
                    | "USERNAME"
            ) && !key.starts_with("LC_")
            {
                return None;
            }
            Some((key, v.into_string().ok()?))
        })
        .collect()
}

pub fn var(key: &str) -> Result<String, env::VarError> {
    LOCAL.with(|slot| match slot.get() {
        None => env::var(key),
        Some(map) => map.get(key).cloned().ok_or(env::VarError::NotPresent),
    })
}

pub fn configure(cmd: &mut tokio::process::Command) {
    LOCAL.with(|slot| {
        if let Some(map) = slot.get() {
            cmd.env_clear()
                .envs(map.iter().filter(|(k, _)| !k.starts_with("OVEN_")));
        }
    });
}

/// None keeps the caller's default proxy discovery for embedded runtimes.
pub type ProxyRules = (Vec<(&'static str, String)>, Option<String>);
pub fn proxies() -> Option<ProxyRules> {
    LOCAL.with(|slot| {
        let map = slot.get()?;
        let lookup = |k: &str| map.get(&k.to_lowercase()).or_else(|| map.get(k)).cloned();
        let rules = ["HTTPS_PROXY", "HTTP_PROXY", "ALL_PROXY"]
            .into_iter()
            .filter_map(|key| lookup(key).map(|url| (key, url)))
            .collect();
        Some((rules, lookup("NO_PROXY")))
    })
}

pub fn http(builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
    let Some((rules, exclude)) = proxies() else {
        return builder;
    };
    let mut builder = builder.no_proxy();
    for (key, url) in rules {
        let proxy = match key {
            "HTTPS_PROXY" => reqwest::Proxy::https(url.as_str()),
            "HTTP_PROXY" => reqwest::Proxy::http(url.as_str()),
            _ => reqwest::Proxy::all(url.as_str()),
        };
        if let Ok(proxy) = proxy {
            builder = builder
                .proxy(proxy.no_proxy(exclude.as_deref().and_then(reqwest::NoProxy::from_string)));
        }
    }
    builder
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn concurrent_sessions_keep_provider_secrets_out_of_children() {
        for order in [["first", "second"], ["second", "first"]] {
            let workers = order.map(|label| {
                std::thread::spawn(move || {
                    let vars = Environment::from([
                        ("PATH".into(), label.into()),
                        ("OVEN_API_KEY".into(), format!("secret-{label}")),
                        ("HTTPS_PROXY".into(), format!("http://{label}")),
                    ]);
                    install(Arc::new(vars));
                    assert_eq!(var("OVEN_API_KEY").unwrap(), format!("secret-{label}"));
                    assert_eq!(proxies().unwrap().0[0].1, format!("http://{label}"));
                    let mut child = tokio::process::Command::new("git");
                    configure(&mut child);
                    let env = child.as_std().get_envs().collect::<Vec<_>>();
                    assert!(
                        env.iter()
                            .any(|(k, v)| *k == "PATH" && *v == Some(std::ffi::OsStr::new(label)))
                    );
                    assert!(!env.iter().any(|(k, _)| *k == "OVEN_API_KEY"));
                })
            });
            for worker in workers {
                worker.join().unwrap();
            }
        }
    }
}
