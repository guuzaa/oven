//! Edit only the desktop form's keys, leaving provider secrets and comments intact.
pub mod shortcuts;
use crate::i18n::Key;
use oven_app::config::{AppConfig, NATIVE_TITLE, PermissionConfig, SandboxPolicy, StartupProfile};
use oven_app::ptc::{Isolation, Preference};
use std::{
    io::Write,
    path::{Path, PathBuf},
};
use toml_edit::DocumentMut;

// The numeric form, MCP editor and desktop preferences use separate worker tasks.
static CONFIG_EDIT: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> Result<T, Key> + Send + 'static,
) -> Result<T, Key> {
    tokio::task::spawn_blocking(job)
        .await
        .unwrap_or(Err(Key::ConfigFailed))
}

pub const LABELS: [Key; 5] = [
    Key::Timeout,
    Key::Retries,
    Key::Iterations,
    Key::CompactThreshold,
    Key::TitleModel,
];
pub const TITLE_FIELD: usize = LABELS.len() - 1;
const NAMES: [&str; 3] = ["request_timeout_secs", "max_retries", "max_iters"];

#[derive(Clone, Debug, PartialEq)]
pub struct Values {
    limits: [u64; NAMES.len()],
    compact_threshold: f64,
    title_model: String,
    pub permissions: PermissionConfig,
}

impl Values {
    pub fn defaults() -> Self {
        Self::from_config(AppConfig::default())
    }
    fn from_config(c: AppConfig) -> Self {
        Self {
            limits: [
                c.request_timeout_secs,
                c.max_retries.into(),
                c.max_iters as u64,
            ],
            compact_threshold: c.compact_threshold,
            title_model: c.title_model.unwrap_or_else(|| NATIVE_TITLE.into()),
            permissions: c.permissions.unwrap_or_default(),
        }
    }

    fn percentage(&self) -> String {
        let percent = (self.compact_threshold * 100.).round();
        if self.compact_threshold > 0. && percent == 0. {
            return "1".into();
        }
        percent.to_string()
    }

    pub fn inputs(&self) -> [String; LABELS.len()] {
        let [timeout, retries, iterations] = self.limits.map(|n| n.to_string());
        [
            timeout,
            retries,
            iterations,
            self.percentage(),
            self.title_model.clone(),
        ]
    }
}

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
    Ok(Values::from_config(c))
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

// The PTC preference has a dedicated confirmation. It is never written by a
// normal form save, and failure to verify it must not enable compatibility.
pub fn with_ptc(values: Values) -> (Values, Option<Preference>) {
    (values, Preference::read().ok())
}

pub fn save_ptc(previous: &Preference, isolation: Isolation) -> Result<Preference, Key> {
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    previous
        .apply(isolation)
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::WouldBlock => Key::ConfigChanged,
            _ => Key::ConfigFailed,
        })
}

pub fn validate(input: [&str; LABELS.len()]) -> Result<Values, Key> {
    let [timeout, retries, iterations, threshold, title_model] = input.map(str::trim);
    if !AppConfig::valid_title_model(title_model) {
        return Err(Key::BadTitleModel);
    }
    let number = |s: &str| s.parse::<u32>().map(u64::from).map_err(|_| Key::BadNumbers);
    let limits = [number(timeout)?, number(retries)?, number(iterations)?];
    if limits[0] == 0 || limits[2] == 0 {
        return Err(Key::BadNumbers);
    }
    let compact_threshold = threshold
        .strip_suffix(['%', '％'])
        .unwrap_or(threshold)
        .trim_end()
        .parse::<u8>()
        .ok()
        .filter(|&v| v <= 100)
        .map(|v| f64::from(v) / 100.)
        .ok_or(Key::BadCompactThreshold)?;
    Ok(Values {
        limits,
        compact_threshold,
        title_model: title_model.into(),
        permissions: PermissionConfig::default(),
    })
}
pub fn save(old: Values, new: Values) -> Result<Values, Key> {
    update(&path()?, &old, &new)
}
fn update(path: &Path, old: &Values, new: &Values) -> Result<Values, Key> {
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    let path = &resolve(path)?;
    let source = read(path)?;
    let current = parse(&source)?;
    // A TOML nan must be replaceable even though it compares unequal to itself.
    if current.permissions != old.permissions
        || current.title_model != old.title_model
        || current.limits != old.limits
        || current.compact_threshold.to_bits() != old.compact_threshold.to_bits()
    {
        return Err(Key::ConfigChanged);
    }
    if new == old && path.exists() {
        return Ok(current);
    }
    let mut doc = source.parse::<DocumentMut>().map_err(|_| Key::BadConfig)?;
    let mut set = |key: &str, mut value: toml_edit::Value| {
        if let Some(existing) = doc.get(key).and_then(|v| v.as_value()) {
            *value.decor_mut() = existing.decor().clone();
        }
        doc[key] = toml_edit::Item::Value(value);
    };
    for (i, key) in NAMES.iter().enumerate() {
        if old.limits[i] != new.limits[i] || source.is_empty() {
            set(key, (new.limits[i] as i64).into());
        }
    }
    // Preserve a higher-precision TOML threshold when editing another field.
    if old.percentage() != new.percentage() || source.is_empty() {
        set("compact_threshold", new.compact_threshold.into());
    }
    if old.title_model != new.title_model {
        set("title_model", new.title_model.as_str().into());
    }
    if old.permissions != new.permissions {
        write_permissions(&mut doc, old.permissions, new.permissions)?;
    }
    let text = doc.to_string();
    let values = parse(&text)?;
    persist(path, &source, &text)?;
    Ok(values)
}
// Edit only changed options. Keep absent opt-ins absent, including in older
// files with an inline permissions table or comments on individual keys.
fn write_permissions(
    doc: &mut DocumentMut,
    old: PermissionConfig,
    new: PermissionConfig,
) -> Result<(), Key> {
    use oven_app::ApprovalMode;
    let table = doc
        .entry("permissions")
        .or_insert(toml_edit::Item::Table(toml_edit::Table::new()))
        .as_table_like_mut()
        .ok_or(Key::BadConfig)?;
    let mut set = |key: &str, mut value: toml_edit::Value| {
        if let Some(previous) = table.get(key).and_then(|v| v.as_value()) {
            *value.decor_mut() = previous.decor().clone();
        }
        table.insert(key, toml_edit::Item::Value(value));
    };
    if new.profile != old.profile {
        set(
            "profile",
            match new.profile {
                Some(StartupProfile::ReadOnly) => "read_only",
                _ => "workspace",
            }
            .into(),
        );
    }
    if new.approval != old.approval {
        set(
            "approval",
            match new.approval {
                Some(ApprovalMode::Never) => "never",
                _ => "on_request",
            }
            .into(),
        );
    }
    if new.sandbox != old.sandbox {
        set(
            "sandbox",
            if new.sandbox == Some(SandboxPolicy::On) {
                "on"
            } else {
                "off"
            }
            .into(),
        );
    }
    if new.allow_full_access != old.allow_full_access {
        set(
            "allow_full_access",
            new.allow_full_access.unwrap_or(false).into(),
        );
    }
    if new.allow_host_exception != old.allow_host_exception {
        if let Some(value) = new.allow_host_exception {
            set("allow_host_exception", value.into());
        } else {
            table.remove("allow_host_exception");
        }
    }
    Ok(())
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
    let _lock = oven_host::lock_update(path).map_err(|_| Key::ConfigFailed)?;
    if read(path)? != source {
        return Err(Key::ConfigChanged);
    }
    file.persist(path).map_err(|_| Key::ConfigFailed)?;
    Ok(())
}

pub(super) fn edit_layout(path: &Path, edit: impl FnOnce(&mut DocumentMut)) -> Result<(), Key> {
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    let path = resolve(path)?;
    let source = read(&path)?;
    let mut doc = source.parse::<DocumentMut>().map_err(|_| Key::BadConfig)?;
    edit(&mut doc);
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

pub(crate) fn valid_mcp_url(endpoint: &str) -> bool {
    // URL parsing alone silently repairs missing slashes and backslashes.
    let Some((scheme, rest)) = endpoint.split_once("://") else {
        return false;
    };
    (scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https"))
        && !rest.starts_with('/')
        && !endpoint.contains(['\\', '#'])
        && !endpoint.contains(char::is_whitespace)
        && !endpoint.contains(char::is_control)
        && url::Url::parse(endpoint).is_ok_and(|url| url.has_host())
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
        if let Some(endpoint) = server.url.as_deref().filter(|s| !s.trim().is_empty())
            && !valid_mcp_url(endpoint)
        {
            return Err(Key::BadMcp);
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
    fn sandbox_ceiling_is_independent_of_workspace_and_read_only_defaults() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let source = "[permissions]\nprofile = 'workspace' # legacy\n\n[ptc]\nisolation = 'required' # keep\n";
        std::fs::write(&path, source).unwrap();
        let original = parse(source).unwrap();
        assert!(original.permissions.sandbox.is_none());
        let mut next = original.clone();
        next.permissions.sandbox = Some(SandboxPolicy::On);
        let locked = update(&path, &original, &next).unwrap();
        assert_eq!(locked.permissions.profile, Some(StartupProfile::Workspace));
        assert_eq!(locked.permissions.sandbox, Some(SandboxPolicy::On));
        assert!(
            read(&path)
                .unwrap()
                .contains("profile = 'workspace' # legacy")
        );
        next.permissions.profile = Some(StartupProfile::ReadOnly);
        next.permissions.sandbox = Some(SandboxPolicy::Off);
        let saved = update(&path, &locked, &next).unwrap();
        assert_eq!(saved.permissions.profile, Some(StartupProfile::ReadOnly));
        assert_eq!(saved.permissions.sandbox, Some(SandboxPolicy::Off));
        assert!(
            read(&path)
                .unwrap()
                .contains("isolation = 'required' # keep")
        );
    }

    #[test]
    fn permission_defaults_preserve_secrets_comments_and_detect_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        for source in [
            "",
            "permissions = { profile = 'workspace' }\n",
            "[permissions]\nprofile = 'workspace' # keep profile\n",
        ] {
            let secret = "[provider]\nname='deepseek'\napi_key='fixture' # keep key\n";
            let source = format!("{source}{secret}");
            std::fs::write(&path, &source).unwrap();
            let old = parse(&source).unwrap();
            let mut new = old.clone();
            new.permissions.profile = Some(StartupProfile::ReadOnly);
            new.permissions.approval = Some(oven_app::ApprovalMode::Never);
            new.permissions.allow_full_access = Some(true);
            let saved = update(&path, &old, &new).unwrap();
            assert_eq!(saved.permissions, new.permissions);
            let text = read(&path).unwrap();
            assert!(text.contains(secret));
            assert!(!text.contains("allow_host_exception"));
            assert!(!source.contains("# keep profile") || text.contains("# keep profile"));
            assert_eq!(update(&path, &old, &old), Err(Key::ConfigChanged));
            let mut next = saved.clone();
            next.permissions.allow_full_access = Some(false);
            next.permissions.allow_host_exception = Some(true);
            assert_eq!(
                update(&path, &saved, &next).unwrap().permissions,
                next.permissions
            );
            for value in [Some(false), None] {
                let before = next.clone();
                next.permissions.allow_host_exception = value;
                let saved = update(&path, &before, &next).unwrap();
                assert_eq!(saved.permissions, next.permissions);
                let text = read(&path).unwrap();
                assert_eq!(text.contains("allow_host_exception"), value.is_some());
                assert!(text.contains(secret));
            }
        }
    }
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
            "[mcps.bad]\nurl='http:localhost:8080/mcp'",
            "[mcps.bad]\nurl='https:///example.org'",
            "[mcps.bad]\nurl='https://example.org/a b'",
            "[mcps.bad]\nurl='https://example.org\\mcp'",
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
    fn title_model_edits_only_the_root_setting_and_detects_external_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "title_model = 'native' # keep\n[providers.demo]\napi_key='fixture'\n";
        std::fs::write(&path, original).unwrap();
        let initial = parse(original).unwrap();
        let mut inputs = initial.inputs();
        for invalid in ["", "unknown", "/id", "demo/", "two words/id", "demo//id"] {
            inputs[TITLE_FIELD] = invalid.into();
            assert_eq!(
                validate(inputs.each_ref().map(String::as_str)),
                Err(Key::BadTitleModel)
            );
        }
        inputs[TITLE_FIELD] = "demo/title".into();
        let next = validate(inputs.each_ref().map(String::as_str)).unwrap();
        let saved = update(&path, &initial, &next).unwrap();
        assert_eq!(saved.title_model, "demo/title");
        assert_eq!(
            read(&path).unwrap(),
            original.replace("'native'", "\"demo/title\"")
        );
        assert_eq!(update(&path, &initial, &initial), Err(Key::ConfigChanged));
        inputs[TITLE_FIELD] = "off".into();
        let disabled = validate(inputs.each_ref().map(String::as_str)).unwrap();
        assert_eq!(update(&path, &saved, &disabled).unwrap().title_model, "off");
    }

    #[test]
    fn compact_threshold_accepts_whole_percentages_including_zero_and_one_hundred() {
        let parse_input = |s| validate(["60", "2", "200", s, NATIVE_TITLE]);
        assert_eq!(parse("").unwrap().inputs()[3], "80");
        for input in ["0", "1", "80", "100"] {
            assert_eq!(parse_input(input).unwrap().inputs()[3], input);
        }
        assert_eq!(parse_input("80%").unwrap().compact_threshold, 0.8);
        assert_eq!(parse_input("90％").unwrap().compact_threshold, 0.9);
        for input in ["", "-1", "0.8", "1.01", "101", "NaN", "inf", "abc"] {
            assert_eq!(parse_input(input), Err(Key::BadCompactThreshold));
        }
    }

    #[test]
    fn editing_timeout_preserves_existing_fractional_percentages() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "compact_threshold = 0.875 # preserve precision\n";
        std::fs::write(&path, original).unwrap();
        let old = parse(original).unwrap();
        let mut inputs = old.inputs();
        assert_eq!(inputs[3], "88");
        inputs[0] = "123".into();
        let new = validate(inputs.each_ref().map(String::as_str)).unwrap();
        let saved = update(&path, &old, &new).unwrap();
        assert_eq!(saved.compact_threshold, 0.875);
        assert!(read(&path).unwrap().contains(original));
    }

    #[test]
    fn disabling_auto_compaction_can_replace_an_invalid_threshold() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "compact_threshold = nan\n";
        std::fs::write(&path, original).unwrap();
        let old = parse(original).unwrap();
        let new = validate(["60", "2", "200", "0", NATIVE_TITLE]).unwrap();
        assert_eq!(update(&path, &old, &new), Ok(new));
        assert_eq!(parse(&read(&path).unwrap()).unwrap().compact_threshold, 0.0);
    }

    #[test]
    fn compact_threshold_edits_preserve_comments_and_detect_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let original = "compact_threshold = 0.75 # keep\n[providers.openai]\nmodel = 'test'\n";
        std::fs::write(&path, original).unwrap();
        let old = parse(original).unwrap();
        let mut inputs = old.inputs();
        inputs[3] = "87".into();
        let new = validate(inputs.each_ref().map(String::as_str)).unwrap();
        assert_eq!(update(&path, &old, &new), Ok(new));
        assert_eq!(read(&path).unwrap(), original.replace("0.75", "0.87"));
        assert_eq!(update(&path, &old, &old), Err(Key::ConfigChanged));
    }

    #[test]
    fn edits_preserve_comments_and_detect_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.toml");
        let original = "max_retries = 2 # keep\n[providers.openai]\nmodel = 'test'\n";
        std::fs::write(&p, original).unwrap();
        let old = parse(original).unwrap();
        let new = validate(["90", "0", "18", "80", NATIVE_TITLE]).unwrap();
        assert_eq!(update(&p, &old, &new), Ok(new.clone()));
        let saved = read(&p).unwrap();
        assert!(saved.contains("0 # keep"));
        assert!(saved.contains("model = 'test'"));
        assert!(!saved.contains("compact_threshold"));
        assert_eq!(update(&p, &old, &new), Err(Key::ConfigChanged));
        assert_eq!(read(&p).unwrap(), saved);
        assert_eq!(
            validate(["0", "2", "1", "80", NATIVE_TITLE]),
            Err(Key::BadNumbers)
        );
        assert!(parse("").is_ok());
    }
}
