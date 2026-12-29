//! Local user settings. No app command, tool or project can write these.
pub use oven_js::ptc::{Isolation, Settings, configured};
use oven_proto::PtcIsolation;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};
use toml_edit::{DocumentMut, Item, Table, Value};

/// A profile may still disable the tool or all its read operations.
pub fn isolation() -> Option<PtcIsolation> {
    if oven_js::ptc::SUPPORTED {
        Some(PtcIsolation::System)
    } else {
        oven_js::ptc::available().then_some(PtcIsolation::Process)
    }
}

/// Called only after confirmation in the local UI. Reopen the session to mount
/// a new tool. Existing process workers recheck consent before each host batch.
pub fn set_isolation(isolation: Isolation) -> io::Result<()> {
    update(&oven_js::ptc::user_config()?, isolation)
}

fn update(path: &Path, isolation: Isolation) -> io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing config directory"))?;
    crate::platform::dirs::create_private_dir(parent)?;
    let _guard = oven_host::lock_update(path)?;
    let read = || match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        other => other,
    };
    let source = read()?;
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "invalid user configuration");
    let mut doc = source.parse::<DocumentMut>().map_err(|_| invalid())?;
    let section = doc
        .entry("ptc")
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or_else(invalid)?;
    let item = section.entry("isolation").or_insert(Item::None);
    let mut value = Value::from(isolation.as_str());
    if let Some(existing) = item.as_value() {
        *value.decor_mut() = existing.decor().clone();
    }
    *item = Item::Value(value);
    let text = doc.to_string();
    toml::from_str::<crate::config::AppConfig>(&text).map_err(|_| invalid())?;
    if text != source {
        let mut file = tempfile::NamedTempFile::new_in(parent)?;
        file.write_all(text.as_bytes())?;
        file.as_file().sync_all()?;
        if read()? != source {
            return Err(io::Error::other("configuration changed while saving"));
        }
        file.persist(path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, ConfigError, ProviderConfig};

    #[tokio::test]
    async fn only_the_user_setting_changes_and_provider_saves_preserve_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let project = dir.path().join(".oven.toml");
        let source = "# settings\nunknown = 17\n[providers.deepseek]\napi_key = 'private'\n";
        fs::write(&path, format!("{source}[ptc]\nisolation = 'auto' # keep\n")).unwrap();
        update(&path, Isolation::Process).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{source}[ptc]\nisolation = \"process\" # keep\n")
        );
        for pref in [Isolation::Required, Isolation::Auto, Isolation::Process] {
            update(&path, pref).unwrap();
            let overlay = ProviderConfig {
                name: Some("deepseek".into()),
                ..Default::default()
            };
            AppConfig::save_provider_at(&path, &overlay).await.unwrap();
            let cfg = AppConfig::load(Some(&path), None).await.unwrap();
            assert_eq!(cfg.ptc.unwrap().isolation, pref);
            assert_eq!(
                cfg.providers["deepseek"].api_key.as_deref(),
                Some("private")
            );
        }
        fs::write(&project, "[ptc]\nisolation = 'process'").unwrap();
        assert!(matches!(
            AppConfig::load(None, Some(&project)).await,
            Err(ConfigError::Permission(..))
        ));
        assert!(toml::from_str::<AppConfig>("[ptc]\nisolation = 'off'").is_err());
    }

    #[test]
    fn malformed_configuration_is_preserved_and_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        update(&path, Isolation::Required).unwrap();
        let cfg: AppConfig = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(cfg.ptc.unwrap().isolation, Isolation::Required);
        let secret = "api_key = 'private";
        fs::write(&path, secret).unwrap();
        let err = update(&path, Isolation::Process).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(!err.to_string().contains("private"));
        assert_eq!(fs::read_to_string(&path).unwrap(), secret);
    }
}
