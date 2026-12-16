//! Edit only the desktop form's keys, leaving provider secrets and comments intact.
use crate::i18n::Key;
use oven_app::config::AppConfig;
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use toml_edit::DocumentMut;

// The numeric form, MCP editor and desktop preferences use separate worker tasks.
static CONFIG_EDIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    let path = &resolve(path)?;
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
    persist(path, &source, &text)?;
    Ok(values)
}
fn resolve(path: &Path) -> Result<PathBuf, Key> {
    if path.is_symlink() {
        path.canonicalize().map_err(|_| Key::ConfigFailed)
    } else {
        Ok(path.to_owned())
    }
}
fn persist(path: &Path, source: &str, text: &str) -> Result<(), Key> {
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
    Ok(())
}

pub(super) fn edit_desktop(edit: impl FnOnce(&mut dyn toml_edit::TableLike)) -> Result<(), Key> {
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    let path = resolve(&path()?)?;
    let source = read(&path)?;
    let mut doc = source.parse::<DocumentMut>().map_err(|_| Key::BadConfig)?;
    let section = doc.entry("desktop").or_insert_with(toml_edit::table);
    edit(section.as_table_like_mut().ok_or(Key::BadConfig)?);
    let text = doc.to_string();
    if text != source {
        persist(&path, &source, &text)?;
    }
    Ok(())
}

fn mcp_section(doc: &DocumentMut) -> String {
    let mut section = DocumentMut::new();
    if let Some(item) = doc.get("mcps") {
        section["mcps"] = item.clone();
    }
    section.to_string()
}

pub fn mcp_config(path: &Path, edits: Option<(String, String)>) -> Result<String, Key> {
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    let path = resolve(path)?;
    let source = read(&path)?;
    let mut doc = source.parse::<DocumentMut>().map_err(|_| Key::BadConfig)?;
    let current = mcp_section(&doc);
    let Some((initial, text)) = edits else {
        return Ok(current);
    };
    if initial != current {
        return Err(Key::ConfigChanged);
    }
    let mut input = text.parse::<DocumentMut>().map_err(|_| Key::BadMcp)?;
    if input.iter().any(|(key, _)| key != "mcps") {
        return Err(Key::BadMcp);
    }
    let config: AppConfig = toml::from_str(&text).map_err(|_| Key::BadMcp)?;
    let mut registry = oven_app::mcp::McpRegistry::new();
    for (name, server) in config.mcps {
        if name.trim().is_empty() {
            return Err(Key::BadMcp);
        }
        if let Some(endpoint) = server.url.as_deref().filter(|s| !s.trim().is_empty()) {
            let url = url::Url::parse(endpoint).map_err(|_| Key::BadMcp)?;
            if !matches!(url.scheme(), "http" | "https") {
                return Err(Key::BadMcp);
            }
        }
        registry.register(name, server).map_err(|_| Key::BadMcp)?;
    }
    if let Some(item) = input.remove("mcps") {
        doc["mcps"] = item;
    } else {
        doc.remove("mcps");
    }
    let updated = doc.to_string();
    parse(&updated)?;
    persist(&path, &source, &updated)?;
    Ok(mcp_section(&doc))
}

pub fn create_skill(dir: &Path, [name, description, body]: [String; 3]) -> Result<(), Key> {
    let name = name.trim();
    if name.is_empty()
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
        || description.trim().is_empty()
        || body.trim().is_empty()
    {
        return Err(Key::BadSkill);
    }
    let content = format!(
        "---\ndescription: {}\n---\n\n{}\n",
        serde_json::Value::String(description.trim().into()),
        body.trim_end()
    );
    std::fs::create_dir_all(dir).map_err(|_| Key::ConfigFailed)?;
    let folder = dir.join(name);
    std::fs::create_dir(&folder).map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            Key::SkillExists
        } else {
            Key::ConfigFailed
        }
    })?;
    persist(&folder.join(oven_app::SKILL_FILE), "", &content)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mcp_round_trip_is_scoped_and_checked() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "max_iters = 10 # keep\n[providers.openai]\nmodel = 'test'\n";
        std::fs::write(&path, original).unwrap();
        assert_eq!(mcp_config(&path, None).unwrap(), "");
        for invalid in [
            "max_iters = 2",
            "[mcps.bad]",
            "[mcps.bad]\nurl='bad'",
            "[mcps",
        ] {
            assert_eq!(
                mcp_config(&path, Some((String::new(), invalid.into()))),
                Err(Key::BadMcp)
            );
            assert_eq!(read(&path).unwrap(), original);
        }
        let text = "[mcps.local]\ncommand='example'\nargs=['one']\n[mcps.remote]\nurl='https://example.org/mcp'\n";
        let saved = mcp_config(&path, Some((String::new(), text.into()))).unwrap();
        assert_eq!(saved, mcp_config(&path, None).unwrap());
        assert!(!saved.contains("providers"));
        assert_eq!(
            toml::from_str::<AppConfig>(&read(&path).unwrap())
                .unwrap()
                .mcps
                .len(),
            2
        );
        assert_eq!(
            mcp_config(&path, Some(Default::default())),
            Err(Key::ConfigChanged)
        );
        mcp_config(&path, Some((saved, String::new()))).unwrap();
        assert_eq!(read(&path).unwrap(), original);
    }

    #[tokio::test]
    async fn skill_is_discoverable_and_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let create = |id: &str| {
            create_skill(
                dir.path(),
                [id.into(), "Use: \"test\"".into(), "body".into()],
            )
        };
        assert_eq!(create("../bad"), Err(Key::BadSkill));
        create("test-skill").unwrap();
        assert_eq!(create("test-skill"), Err(Key::SkillExists));
        let mut registry = oven_app::SkillRegistry::new();
        registry.load_from_dirs(&[dir.path().to_owned()]).await;
        assert!(registry.contains("test-skill"));
    }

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
