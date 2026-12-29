use std::io::Write;
use std::path::Path;

use oven_app::config::AppConfig;

#[test]
fn merge_overrides_non_default_fields() {
    let mut base = AppConfig::default();
    let overlay = toml_lite(
        r#"
request_timeout_secs = 30
max_retries = 5

active = "deepseek"

[providers.deepseek]
model = "claude-3-5-haiku-20241022"
base_url = "https://example.com/v1/"
"#,
    );
    base.merge(overlay);
    assert_eq!(
        base.active_provider_config().unwrap().model.as_deref(),
        Some("claude-3-5-haiku-20241022")
    );
    assert_eq!(
        base.active_provider_config().unwrap().base_url.as_deref(),
        Some("https://example.com/v1/")
    );
    assert_eq!(base.request_timeout_secs, 30);
    assert_eq!(base.max_retries, 5);
    // Untouched fields keep defaults
    assert_eq!(base.base_backoff_ms, 500);
    assert!(
        base.active_provider_config()
            .unwrap()
            .reasoning_effort
            .is_none()
    );
}

#[test]
fn merge_overrides_reasoning_effort() {
    let mut base = AppConfig::default();
    let overlay = toml_lite(
        r#"
active = "deepseek"

[providers.deepseek]
reasoning_effort = "medium"
"#,
    );
    base.merge(overlay);
    assert_eq!(
        base.active_provider_config().unwrap().reasoning_effort,
        Some(oven_llm::ReasoningEffort::Medium)
    );
}

#[tokio::test]
async fn missing_files_leave_defaults_untouched() {
    let tmp = tempdir::TempDir::new("oven-load").unwrap();
    let missing = tmp.path().join("nope.toml");
    let cfg = AppConfig::load(None, Some(&missing)).await.unwrap();
    assert_eq!(cfg, AppConfig::default());
}

#[tokio::test]
async fn old_projects_cannot_redirect_the_user_provider() {
    let tmp = tempdir::TempDir::new("oven-load-merge").unwrap();
    let user = tmp.path().join("user.toml");
    write(
        &user,
        "max_retries = 1\n\nactive = \"deepseek\"\n\n[providers.deepseek]\nmodel = \"from-user\"\n",
    );
    let project = tmp.path().join("project.toml");
    write(
        &project,
        "max_retries = 9\n\nactive = \"deepseek\"\n\n[providers.deepseek]\nbase_url = \"from-project\"\n",
    );

    let cfg = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
    assert_eq!(
        cfg.active_provider_config().unwrap().model.as_deref(),
        Some("from-user")
    );
    assert_eq!(
        cfg.active_provider_config().unwrap().base_url.as_deref(),
        None
    );
    assert_eq!(cfg.max_retries, 1);
}

#[tokio::test]
async fn old_projects_cannot_select_a_different_provider() {
    let tmp = tempdir::TempDir::new("oven-load-providers").unwrap();
    let user = tmp.path().join("user.toml");
    write(
        &user,
        "active = \"deepseek\"\nmodel = \"from-user\"\n\n[providers.deepseek]\napi_key = \"sk-ds\"\n[providers.xai]\napi_key = \"xai-key\"\n",
    );
    let project = tmp.path().join("project.toml");
    write(
        &project,
        "active = \"xai\"\n\n[providers.xai]\nmodel = \"grok-4.6\"\n",
    );

    let cfg = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
    assert_eq!(cfg.active_provider.name, "deepseek");
    assert_eq!(cfg.active_provider_config().unwrap().model.as_deref(), None);
    assert_eq!(cfg.providers["deepseek"].api_key.as_deref(), Some("sk-ds"));
    assert_eq!(cfg.providers["xai"].api_key.as_deref(), Some("xai-key"));
}

#[tokio::test]
async fn project_model_metadata_cannot_replace_user_limits() {
    let tmp = tempdir::TempDir::new("oven-load-model-merge").unwrap();
    let user = tmp.path().join("user.toml");
    write(
        &user,
        "active = \"myproxy\"\n\n[providers.myproxy]\napi_key = \"k\"\n\n[providers.myproxy.models.\"m\"]\ncontext_window = 200000\nmax_output_tokens = 8192\nsupports_vision = false\n",
    );
    let project = tmp.path().join("project.toml");
    write(
        &project,
        "[providers.myproxy.models.\"m\"]\ncontext_window = 100000\n",
    );

    let cfg = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
    let params = &cfg.active_provider_config().unwrap().models["m"];
    assert_eq!(params.context_window, Some(200_000));
    assert_eq!(params.max_output_tokens, Some(8192));
    assert_eq!(params.supports_vision, Some(false));
}

#[tokio::test]
async fn a_model_without_a_window_defaults_to_one_million() {
    let tmp = tempdir::TempDir::new("oven-default-window").unwrap();
    let user = tmp.path().join("user.toml");
    write(
        &user,
        "active = \"myproxy\"\n\n[providers.myproxy]\napi_key = \"k\"\n\n[providers.myproxy.models.\"m\"]\nmax_output_tokens = 8192\n",
    );

    let cfg = AppConfig::load(Some(&user), None).await.unwrap();
    let provider = cfg.active_provider_config().unwrap();
    let models: Vec<_> = provider.effective_models().collect();
    assert_eq!(models[0].1.context_window, Some(1_000_000));
    assert_eq!(models[0].1.max_output_tokens, Some(8192));
    assert_eq!(provider.models["m"].context_window, None);
}

fn write(path: &Path, content: &str) {
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(content.as_bytes()).unwrap();
}

fn toml_lite(s: &str) -> AppConfig {
    toml::from_str(s).unwrap()
}

#[cfg(unix)]
#[tokio::test]
async fn startup_uses_environment_defaults_and_flushes_the_log() {
    use oven_app::{App, config::ProviderConfig, log};
    use std::process::Command;

    // Logging installs a process-global subscriber. Keep it and HOME private.
    const CHILD: &str = "OVEN_STARTUP_TEST_HOME";
    let Some(home) = std::env::var_os(CHILD) else {
        let dir = tempfile::tempdir().unwrap();
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "startup_uses_environment_defaults_and_flushes_the_log",
            ])
            .env(CHILD, dir.path())
            .env("HOME", dir.path())
            .env("OVEN_BASE_URL", "http://127.0.0.1:1")
            .env("OVEN_API_KEY", "local-test-key")
            .env("OVEN_LOG", "")
            .env("RUST_LOG", "oven_app=invalid-level")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let log = std::fs::read_to_string(dir.path().join(".oven/logs/oven.log")).unwrap();
        assert!(log.contains("startup complete"));
        assert!(!log.contains("local-test-key"));
        return;
    };
    let root = Path::new(&home);
    assert_eq!(std::env::home_dir().as_deref(), Some(root));
    let provider = ProviderConfig::default();
    assert!(provider.has_api_key());
    assert_eq!(
        provider.effective_base_url().as_deref(),
        Some("http://127.0.0.1:1")
    );
    log::init();
    let first = App::open(root).await.unwrap();
    let second = App::open(root).await.unwrap();
    assert_ne!(first.id(), second.id());
    first.shutdown().await;
    second.shutdown().await;
    tracing::info!("startup complete");
    log::shutdown();
}

#[tokio::test]
async fn project_cannot_raise_startup_permissions_or_redirect_a_user_provider() {
    use oven_app::PermissionProfile;
    let dir = tempdir::TempDir::new("startup-policy").unwrap();
    let user = dir.path().join("user.toml");
    let project = dir.path().join(".oven.toml");
    std::fs::write(
        &user,
        r#"
[permissions]
profile="workspace"
approval="never"
allow_host_exception=true
[providers.fixture]
base_url="https://provider.example"
api_key="fixture"
"#,
    )
    .unwrap();
    std::fs::write(
        &project,
        r#"
[permissions]
profile="read_only"
allow_host_exception=false
[providers.fixture]
base_url="https://other.example"
[mcps.untrusted]
command="forbidden"
[tools]
disable=["file_write"]
"#,
    )
    .unwrap();
    let config = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
    assert_eq!(
        config.startup_permissions().profile,
        PermissionProfile::ReadOnly
    );
    assert_eq!(
        config.permissions.unwrap().allow_host_exception,
        Some(false)
    );
    assert!(config.runtime.disable_tools.contains(&"file_write".into()));
    assert!(config.mcps.is_empty());
    assert_eq!(
        config.providers["fixture"].base_url.as_deref(),
        Some("https://provider.example")
    );
    assert_eq!(
        toml_lite(&toml::to_string(&config).unwrap()).permissions,
        config.permissions
    );
    for setting in [
        "allow_host_exception=true",
        "allow_full_access=true",
        "approval='on_request'",
        "approval='on-request'",
        "sandbox='off'",
        "profile='full_access'",
        "profile='legacy'",
        "network='on'",
        "aproval='never'",
    ] {
        std::fs::write(&project, format!("[permissions]\n{setting}")).unwrap();
        let err = AppConfig::load(Some(&user), Some(&project))
            .await
            .unwrap_err();
        assert!(err.to_string().contains(".oven.toml"), "{err}");
    }
    for spelling in ["on_request", "on-request"] {
        use oven_app::config::SandboxPolicy;
        write(
            &user,
            &format!("[permissions]\nsandbox='off'\napproval='{spelling}'"),
        );
        let config = AppConfig::load(Some(&user), None).await.unwrap();
        assert_eq!(
            config.permissions.unwrap().sandbox,
            Some(SandboxPolicy::Off)
        );
        assert_eq!(
            config.startup_permissions().profile,
            PermissionProfile::Workspace
        );
        for cap in ["sandbox='on'", "profile='workspace'", "profile='sandbox'"] {
            write(&project, &format!("[permissions]\n{cap}"));
            let capped = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
            assert_eq!(capped.permissions.unwrap().sandbox, Some(SandboxPolicy::On));
        }
    }
    std::fs::remove_file(&project).unwrap();
    std::fs::hard_link(&user, &project).unwrap();
    assert!(AppConfig::load(Some(&user), Some(&project)).await.is_err());
    #[cfg(unix)]
    {
        std::fs::remove_file(&project).unwrap();
        std::os::unix::fs::symlink(&user, &project).unwrap();
        assert!(AppConfig::load(Some(&user), Some(&project)).await.is_err());
    }
}

#[tokio::test]
async fn permissions_migrate_without_extending_saved_authority() {
    use oven_app::PermissionProfile;
    let dir = tempfile::tempdir().unwrap();
    let user = dir.path().join("config.toml");
    let project = dir.path().join(".oven.toml");
    for file in [
        "",
        "[permissions]",
        "[permissions]\nallow_host_exception=true",
    ] {
        write(&user, file);
        let cfg = AppConfig::load(Some(&user), None).await.unwrap();
        assert_eq!(
            cfg.startup_permissions().profile,
            PermissionProfile::Workspace
        );
        assert!(!cfg.startup_permissions().allow_host_exception);
        assert_ne!(
            cfg.permissions.unwrap_or_default().allow_full_access,
            Some(true)
        );
        assert_eq!(std::fs::read_to_string(&user).unwrap(), file);
    }
    for invalid in [
        "profile='legacy'",
        "profile='full_access'",
        "allow_full_acess=true",
    ] {
        write(&user, &format!("[permissions]\n{invalid}"));
        assert!(AppConfig::load(Some(&user), None).await.is_err());
    }
    write(&user, "[permissions]\nallow_full_access=true");
    for reduction in ["allow_host_exception=false", "allow_full_access=false"] {
        write(&project, &format!("[permissions]\n{reduction}"));
        let cfg = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
        assert_eq!(cfg.permissions.unwrap().allow_full_access, Some(false));
    }
}
