//! Edit only the desktop form's keys, leaving provider secrets and comments intact.
use crate::i18n::Key;
use oven_app::config::AppConfig;
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use toml_edit::DocumentMut;

pub const LABELS: [Key; 3] = [Key::Timeout, Key::Retries, Key::Iterations];
const NAMES: [&str; 3] = ["request_timeout_secs", "max_retries", "max_iters"];
pub type Values = [u64; 3];

pub fn path() -> Result<PathBuf, Key> {
    AppConfig::default_user_config_path().ok_or(Key::BadConfig)
}
pub async fn ensure() -> Result<PathBuf, Key> {
    AppConfig::ensure_user_config()
        .await
        .map_err(|_| Key::ConfigFailed)?;
    path()
}
fn parse(text: &str) -> Result<Values, Key> {
    let c: AppConfig = toml::from_str(text).map_err(|_| Key::BadConfig)?;
    Ok([
        c.request_timeout_secs,
        c.max_retries.into(),
        c.max_iters as u64,
    ])
}
fn read(path: &Path) -> Result<String, Key> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(_) => Err(Key::BadConfig),
    }
}
pub fn load() -> Result<Values, Key> {
    parse(&read(&path()?)?)
}
pub fn validate(input: [&str; 3]) -> Result<Values, Key> {
    let mut values = [0; 3];
    for (i, s) in input.iter().enumerate() {
        values[i] = s.trim().parse::<u32>().map_err(|_| Key::BadNumbers)?.into();
    }
    if values[0] == 0 || values[2] == 0 {
        return Err(Key::BadNumbers);
    }
    Ok(values)
}
pub fn save(old: Values, new: Values) -> Result<Values, Key> {
    update(&path()?, old, new)
}
fn update(path: &Path, old: Values, new: Values) -> Result<Values, Key> {
    // Replace the target of a linked config without removing the link.
    let resolved;
    let path = if path.is_symlink() {
        resolved = path.canonicalize().map_err(|_| Key::ConfigFailed)?;
        resolved.as_path()
    } else {
        path
    };
    let source = read(path)?;
    if parse(&source)? != old {
        return Err(Key::ConfigChanged);
    }
    if new == old && path.exists() {
        return Ok(old);
    }
    let mut doc = source.parse::<DocumentMut>().map_err(|_| Key::BadConfig)?;
    for (i, key) in NAMES.iter().enumerate() {
        if old[i] == new[i] && !source.is_empty() {
            continue;
        }
        let mut value = toml_edit::Value::from(new[i] as i64);
        if let Some(existing) = doc.get(key).and_then(|v| v.as_value()) {
            *value.decor_mut() = existing.decor().clone();
        }
        doc[key] = toml_edit::Item::Value(value);
    }
    let text = doc.to_string();
    let values = parse(&text)?;
    let parent = path.parent().ok_or(Key::ConfigFailed)?;
    std::fs::create_dir_all(parent).map_err(|_| Key::ConfigFailed)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| Key::ConfigFailed)?;
    file.write_all(text.as_bytes())
        .and_then(|_| file.as_file().sync_all())
        .map_err(|_| Key::ConfigFailed)?;
    if read(path)? != source {
        return Err(Key::ConfigChanged);
    }
    file.persist(path).map_err(|_| Key::ConfigFailed)?;
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_preserve_comments_and_detect_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        let original = "max_retries = 2 # keep\n[providers.openai]\nmodel = 'test'\n";
        std::fs::write(&p, original).unwrap();
        let old = parse(original).unwrap();
        let new = validate(["90", "0", "18"]).unwrap();
        assert_eq!(update(&p, old, new), Ok(new));
        let saved = read(&p).unwrap();
        assert!(saved.contains("0 # keep"));
        assert!(saved.contains("model = 'test'"));
        assert_eq!(update(&p, old, new), Err(Key::ConfigChanged));
        assert_eq!(read(&p).unwrap(), saved);
        assert_eq!(validate(["0", "2", "1"]), Err(Key::BadNumbers));
        assert!(parse("").is_ok());
    }
}
