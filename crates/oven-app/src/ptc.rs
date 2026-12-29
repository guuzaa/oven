//! Local user settings. No app command, tool or project can write these.
use oven_js::ptc::Revision;
pub use oven_js::ptc::{Isolation, Settings, configured};
use oven_proto::PtcIsolation;
use std::{
    fs,
    io::{self, Read, Write},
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
    update(&oven_js::ptc::user_config()?, isolation, None).map(drop)
}

/// A local prompt must not undo a later change, including a revoke followed by
/// a return to the original setting. Keep no configuration text or secrets.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Preference {
    isolation: Isolation,
    revision: Option<Revision>,
}

impl Preference {
    pub fn read() -> io::Result<Self> {
        Ok(read(&oven_js::ptc::user_config()?)?.1)
    }

    pub fn isolation(&self) -> Isolation {
        self.isolation
    }

    pub fn apply(&self, isolation: Isolation) -> io::Result<Self> {
        update(&oven_js::ptc::user_config()?, isolation, Some(self))
    }
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid user configuration")
}

fn changed() -> io::Error {
    io::Error::new(
        io::ErrorKind::WouldBlock,
        "configuration changed while saving",
    )
}

fn read(path: &Path) -> io::Result<(String, Preference)> {
    let mut source = String::new();
    let revision = match fs::File::open(path) {
        Ok(mut file) => {
            let revision = Revision::read(&file)?;
            file.read_to_string(&mut source)?;
            if revision != Revision::read(&file)? {
                return Err(changed());
            }
            Some(revision)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    let config: crate::config::AppConfig = toml::from_str(&source).map_err(|_| invalid())?;
    Ok((
        source,
        Preference {
            isolation: config.ptc.unwrap_or_default().isolation,
            revision,
        },
    ))
}

fn update(
    path: &Path,
    isolation: Isolation,
    previous: Option<&Preference>,
) -> io::Result<Preference> {
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing config directory"))?;
    crate::platform::dirs::create_private_dir(parent)?;
    let _guard = oven_host::lock_update(path)?;
    let (source, current) = read(path)?;
    if previous.is_some_and(|p| *p != current) {
        return Err(changed());
    }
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
        let (latest, check) = read(path)?;
        if latest != source || check != current {
            return Err(changed());
        }
        file.persist(path)?;
    }
    let (_, saved) = read(path)?;
    if saved.isolation != isolation {
        return Err(changed());
    }
    Ok(saved)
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
        update(&path, Isolation::Process, None).unwrap();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("{source}[ptc]\nisolation = \"process\" # keep\n")
        );
        for pref in [Isolation::Required, Isolation::Auto, Isolation::Process] {
            update(&path, pref, None).unwrap();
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
    fn old_prompts_cannot_overwrite_a_revoke_or_an_unchanged_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let prompt = read(&path).unwrap().1;
        let enabled = update(&path, Isolation::Process, Some(&prompt)).unwrap();
        let revoked = update(&path, Isolation::Required, Some(&enabled)).unwrap();
        let active = update(&path, Isolation::Process, Some(&revoked)).unwrap();
        update(&path, Isolation::Required, Some(&active)).unwrap();
        for stale in [&prompt, &enabled, &revoked] {
            let error = update(&path, Isolation::Process, Some(stale)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        }
        assert_eq!(read(&path).unwrap().1.isolation(), Isolation::Required);
    }

    #[test]
    fn malformed_configuration_is_preserved_and_redacted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        update(&path, Isolation::Required, None).unwrap();
        let cfg: AppConfig = toml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(cfg.ptc.unwrap().isolation, Isolation::Required);
        let secret = "api_key = 'private";
        fs::write(&path, secret).unwrap();
        let err = update(&path, Isolation::Process, None).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::InvalidData);
        assert!(!err.to_string().contains("private"));
        assert_eq!(fs::read_to_string(&path).unwrap(), secret);
    }
}
