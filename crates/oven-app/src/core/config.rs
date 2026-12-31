use oven_host::environment as env;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, ErrorKind};
use std::mem;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use oven_agent::DEFAULT_MAX_ITERS;
use oven_llm::{ModelId, ProviderKind, ProviderName, ReasoningEffort, canonical_vendor};
use oven_proto::ProviderView;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;
use tokio::fs::{self, File, OpenOptions};
use tokio::io::AsyncWriteExt;

use crate::platform::trace::{DEFAULT_KEEP, DEFAULT_MAX_MB};

pub mod mcp;

pub use mcp::McpServerConfig;
pub use oven_models::{
    Billing, CONNECTION_PRESETS, DEFAULT_CONTEXT_WINDOW, ModelMetadata, connection_preset,
};

/// The vendor the app falls back to when no other one is configured.
const DEFAULT_PROVIDER: &str = "deepseek";
pub const NATIVE_TITLE: &str = "native";
pub const NO_TITLE: &str = "off";
const DEFAULT_REQUEST_TIMEOUT_SECS: u64 = 60;
const DEFAULT_MAX_RETRIES: u32 = 2;
const DEFAULT_BASE_BACKOFF_MS: u64 = 500;
const DEFAULT_COMPACT_THRESHOLD: f64 = 0.8;
const DEFAULT_SUBAGENT_CONCURRENT: usize = 4;
const DEFAULT_SUBAGENT_ITERS: usize = 60;
const CONFIG_TMP_EXTENSION: &str = "tmp";

/// Stands in for the API key of a printed config preview.
const REDACTED_KEY: &str = "<redacted>";

static CONFIG_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Which side wins when a stored value and an incoming one meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Prefer {
    /// The stored value wins; the incoming one only fills an empty field.
    Stored,
    /// The incoming value wins.
    Incoming,
}

/// Merge one optional field under `prefer`.
fn pick<T: Clone>(slot: &mut Option<T>, incoming: &Option<T>, prefer: Prefer) {
    if let Some(value) = incoming
        && (prefer == Prefer::Incoming || slot.is_none())
    {
        *slot = Some(value.clone());
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("runtime.js is only allowed in the user config, found in {path}", path = oven_host::display_path(.0))]
    ProjectScript(PathBuf),
    #[error("invalid permission override in {path}: {1}", path = oven_host::display_path(.0))]
    Permission(PathBuf, &'static str),
    #[error("read config {path}: {1}", path = oven_host::display_path(.0))]
    Read(PathBuf, #[source] io::Error),
    #[error("parse config {path}: {1}", path = oven_host::display_path(.0))]
    Parse(PathBuf, #[source] toml::de::Error),
    #[error("write config {path}: {1}", path = oven_host::display_path(.0))]
    Write(PathBuf, #[source] io::Error),
    #[error("serialize config {path}: {1}", path = oven_host::display_path(.0))]
    Serialize(PathBuf, #[source] toml::ser::Error),
    #[error("unknown provider {0}")]
    InvalidProvider(String),
}

/// LLM provider configuration. All fields optional so users can override just
/// what they need; environment variables can supply the rest at runtime.
///
/// The canonical slug is the `[providers.<slug>]` table key, so `name` is only
/// ever set in memory (and accepted on read for hand-written files) and never
/// written back.
/// Metadata keys sit flat alongside the provider's fields; each model's id
/// is its table key. Server discovery data is never accepted from disk.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ProviderConfig {
    /// Canonical slug; also the `[providers.<slug>]` table key.
    #[serde(skip_serializing)]
    pub name: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    /// Saved alternatives for explicit selection. Never used for automatic retries.
    pub alternate_urls: Option<Vec<String>>,
    /// Wire protocol for unknown vendors only. Known vendors ignore this.
    pub protocol: Option<ProviderKind>,
    pub api_key: Option<String>,
    pub reasoning_effort: Option<ReasoningEffort>,
    /// Overrides for inactive models, scoped to this connection.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub model_efforts: BTreeMap<String, ReasoningEffort>,
    /// Server capability hints live only for this runtime.
    #[serde(skip)]
    pub discovered: BTreeMap<String, oven_llm::EffortSupport>,
    /// Metadata every entry under `models` inherits where it leaves a field
    /// unset, so a vendor whose models share one window declares it once. It
    /// sits directly in the provider table.
    #[serde(flatten)]
    pub metadata: ModelMetadata,
    /// Per-model metadata declared in `[providers.<slug>.models.<wire-id>]`
    /// tables. Explicit fields take precedence over cached and built-in values.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, ModelMetadata>,
}

impl<'de> Deserialize<'de> for ProviderConfig {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(remote = "ProviderConfig")]
        struct Fields {
            name: Option<String>,
            model: Option<String>,
            base_url: Option<String>,
            alternate_urls: Option<Vec<String>>,
            protocol: Option<ProviderKind>,
            api_key: Option<String>,
            reasoning_effort: Option<ReasoningEffort>,
            #[serde(default)]
            model_efforts: BTreeMap<String, ReasoningEffort>,
            #[serde(skip)]
            discovered: BTreeMap<String, oven_llm::EffortSupport>,
            #[serde(flatten)]
            metadata: ModelMetadata,
            #[serde(default, deserialize_with = "models_from_toml")]
            models: BTreeMap<String, ModelMetadata>,
        }

        // Other serde inputs follow the same TOML value constraints as files.
        // Preserve last-key-wins for maps that can contain duplicate fields.
        let fields = BTreeMap::<String, toml::Value>::deserialize(deserializer)?;
        Fields::deserialize(toml::Table::from_iter(fields)).map_err(serde::de::Error::custom)
    }
}

/// Entries keyed by wire id; legacy array-of-tables files carry the id inside
/// the entry instead.
#[derive(Deserialize)]
#[serde(untagged)]
enum ModelsField {
    Map(BTreeMap<String, ModelMetadata>),
    Array(Vec<ModelEntry>),
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
    #[serde(flatten)]
    fields: ModelMetadata,
}

impl Prefer {
    fn merge_metadata(self, stored: &mut ModelMetadata, incoming: &ModelMetadata) {
        match self {
            Self::Incoming => stored.merge_fields(incoming),
            Self::Stored => stored.fill_missing(incoming),
        }
    }
}

fn models_from_toml<'de, D: Deserializer<'de>>(
    de: D,
) -> Result<BTreeMap<String, ModelMetadata>, D::Error> {
    Ok(match ModelsField::deserialize(de)? {
        ModelsField::Map(entries) => entries,
        ModelsField::Array(entries) => entries
            .into_iter()
            .map(|entry| (entry.id, entry.fields))
            .collect(),
    })
}

// Hand-written configuration can include credentials in an address.
fn displayable_endpoint(raw: &str) -> bool {
    reqwest::Url::parse(raw).is_ok_and(|url| {
        matches!(url.scheme(), "http" | "https")
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
    })
}

impl ProviderConfig {
    pub(crate) fn display_base_url(&self) -> Option<&str> {
        self.base_url
            .as_deref()
            .filter(|url| displayable_endpoint(url))
    }

    fn display_alternate_urls(&self) -> Vec<String> {
        // Editing replaces the whole list. Never return a partial list.
        self.alternate_urls
            .as_ref()
            .filter(|urls| urls.iter().all(|url| displayable_endpoint(url)))
            .cloned()
            .unwrap_or_default()
    }

    /// The provider as a frontend may see it: the same fields, minus the
    /// credential. The key never leaves the app layer, so what crosses the
    /// protocol boundary is only whether one is configured.
    pub fn view(&self) -> ProviderView {
        ProviderView {
            name: self.name.clone(),
            model: self.model.clone(),
            base_url: self.display_base_url().map(str::to_owned),
            alternate_urls: self.display_alternate_urls(),
            protocol: self.protocol.or_else(|| self.local_protocol()),
            has_api_key: self.has_api_key(),
            reasoning_effort: self.reasoning_effort,
        }
    }
    /// Model used when neither `model` nor `OVEN_MODEL` is set.
    pub const DEFAULT_MODEL: &str = match ProviderName::DeepSeek.default_model() {
        Some(model) => model,
        None => panic!("deepseek has a default model"),
    };

    /// Canonicalize `name` aliases and store `model` as a wire id (no vendor).
    pub fn normalize(&mut self) {
        if let Some(name) = self.name.take() {
            self.name = canonical_name(&name);
        }
        if let Some(model) = self.model.take() {
            self.model = Some(self.stored_model(&model));
        }
        self.normalize_models();
        if self.protocol.is_some() && !is_custom_vendor_name(self.name.as_deref()) {
            self.protocol = None;
        }
    }

    /// The model ids as wire ids. An id that already is one keeps its key, so
    /// normalizing a provider again does not rebuild its whole map.
    fn normalize_models(&mut self) {
        if self.models.keys().all(|id| is_wire_model(id)) {
            return;
        }
        let models = mem::take(&mut self.models);
        let mut renamed: BTreeMap<String, ModelMetadata> = BTreeMap::new();
        for (id, metadata) in models {
            renamed.entry(self.stored_model(&id)).or_insert(metadata);
        }
        self.models = renamed;
    }

    /// A manually added ID remains selectable after the provider changes models,
    /// even when the endpoint has no model listing and the ID has no overrides.
    pub(crate) fn remember_model(&mut self, id: &str) {
        if !self.models.contains_key(id)
            && !self
                .effective_provider_name()
                .known_models()
                .iter()
                .any(|info| info.id == id)
        {
            self.models.insert(id.to_owned(), ModelMetadata::default());
        }
    }

    pub fn local_protocol(&self) -> Option<ProviderKind> {
        self.protocol
            .or_else(|| self.name.as_deref().and_then(ProviderKind::local_preset))
            .filter(|kind| kind.local_url().is_some())
    }

    pub(crate) fn stored_model(&self, raw: &str) -> String {
        if self.local_protocol().is_some()
            && let Some(name) = &self.name
            && raw.contains('/')
            && !raw.starts_with(&format!("{name}/"))
        {
            return format!("{name}/{raw}");
        }
        wire_model(raw)
    }

    pub fn is_custom_vendor(&self) -> bool {
        let name = self.name.as_deref().and_then(canonical_name);
        is_custom_vendor_name(name.as_deref())
    }

    /// The effective model slug: `model` config wins, then the `OVEN_MODEL` env
    /// var, then the preset for `name`, then [`ProviderConfig::DEFAULT_MODEL`].
    /// Wire ids are joined with `name` (or `deepseek` for the builtin default).
    pub fn effective_model(&self) -> String {
        if let Some(raw) = self.model.clone().or_else(|| env::var("OVEN_MODEL").ok()) {
            return qualify_model(&raw, self.name.as_deref());
        }
        if let Some(name) = self.name.as_deref()
            && let Some(suggested) = Self::suggested_model(name)
        {
            return qualify_model(suggested, Some(name));
        }
        qualify_model(
            Self::DEFAULT_MODEL,
            self.name.as_deref().or(Some(DEFAULT_PROVIDER)),
        )
    }

    /// Explicit setup only. Saved endpoints and keys remain scoped to the connection.
    pub fn suggested_base_url(name: &str) -> Option<&'static str> {
        connection_preset(name)
            .map(|p| p.endpoint)
            .or_else(|| ProviderName::from(name).base_url())
    }

    pub fn suggested_model(name: &str) -> Option<&'static str> {
        connection_preset(name)
            .map(|p| p.model)
            .or_else(|| ProviderName::from(name).default_model())
    }

    /// Fill `base_url` and `model` from [`name`](Self::name) presets.
    pub fn apply_name_presets(&mut self) {
        self.normalize();
        let Some(name) = self.name.as_deref() else {
            return;
        };
        if let Some(url) = Self::suggested_base_url(name) {
            self.base_url = Some(url.to_string());
        }
        if let Some(model) = Self::suggested_model(name) {
            self.model = Some(model.to_string());
        }
    }

    /// Provider from the canonical `name`, or the vendor segment of the model slug.
    pub fn effective_provider_name(&self) -> ProviderName {
        if let Some(name) = self.name.as_deref().and_then(canonical_name) {
            return ProviderName::from(name.as_str());
        }
        // Without a name the vendor is the model's own: the effective model
        // is the configured one, the environment's, or the default one, whose
        // vendor is the builtin `deepseek`.
        let owned;
        let raw = match self.model.as_deref() {
            Some(model) => model,
            None => match env::var("OVEN_MODEL") {
                Ok(model) => {
                    owned = model;
                    owned.as_str()
                }
                Err(_) => return ProviderName::from(DEFAULT_PROVIDER),
            },
        };
        match ModelId::from(raw).vendor() {
            Some(vendor) => ProviderName::from(vendor),
            None => ProviderName::Custom("unknown".into()),
        }
    }

    pub fn parse_protocol(raw: &str) -> Option<ProviderKind> {
        match raw.to_ascii_lowercase().as_str() {
            "completions" => Some(ProviderKind::Completions),
            "responses" => Some(ProviderKind::Responses),
            "messages" => Some(ProviderKind::Messages),
            other => ProviderKind::local_preset(other),
        }
    }

    /// The effective base URL: `base_url` config wins, then `OVEN_BASE_URL`.
    pub fn effective_base_url(&self) -> Option<String> {
        if let Some(u) = &self.base_url {
            return Some(u.clone());
        }
        if let Some(kind) = self.local_protocol() {
            return kind.local_url().map(str::to_owned);
        }
        env::var("OVEN_BASE_URL").ok().filter(|v| !v.is_empty())
    }

    /// The effective API key: `api_key` config wins, then `OVEN_API_KEY`.
    pub fn effective_api_key(&self) -> String {
        if let Some(k) = &self.api_key {
            return k.clone();
        }
        if self.local_protocol().is_some() {
            return String::new();
        }
        env::var("OVEN_API_KEY").unwrap_or_default()
    }

    /// Whether an API key is configured, without copying the secret to find
    /// out.
    pub fn has_api_key(&self) -> bool {
        match &self.api_key {
            Some(key) => !key.is_empty(),
            None => {
                self.local_protocol().is_none()
                    && env::var("OVEN_API_KEY").is_ok_and(|key| !key.is_empty())
            }
        }
    }

    /// Local servers need a model ID and can run without authentication.
    pub fn needs_setup(&self) -> bool {
        if self.local_protocol().is_some() {
            return self.model.as_deref().is_none_or(|m| m.trim().is_empty());
        }
        !self.has_api_key()
    }

    /// Each declared model with [`metadata`](Self::metadata) filled in, keyed
    /// by wire id. The stored entries stay as written, so saving never bakes an
    /// inherited value into a model that only meant to follow the provider.
    /// A model that declares no context window gets
    /// [`DEFAULT_CONTEXT_WINDOW`].
    pub fn effective_models(&self) -> impl Iterator<Item = (&str, ModelMetadata)> + '_ {
        self.models.iter().map(|(id, metadata)| {
            let mut params = metadata.clone();
            params.fill_missing(&self.metadata);
            params.context_window = params.context_window.or(Some(DEFAULT_CONTEXT_WINDOW));
            (id.as_str(), params)
        })
    }

    // Older files keep only the selected model's effort. Park it when the
    // model changes, then restore the target unless the user explicitly reset it.
    fn merge_efforts(&mut self, old_model: Option<&str>, incoming: &Self, prefer: Prefer) {
        for (id, effort) in &incoming.model_efforts {
            if prefer == Prefer::Incoming || !self.model_efforts.contains_key(id) {
                self.model_efforts.insert(id.clone(), *effort);
            }
        }
        let previous = old_model
            .or_else(|| self.name.as_deref().and_then(Self::suggested_model))
            .map(ModelId::without_variant);
        let selected = self.model.as_deref().map(ModelId::without_variant);
        let other = incoming.model.as_deref().map(ModelId::without_variant);
        if selected.is_some()
            && previous != selected
            && let Some(previous) = previous
            && let Some(effort) = self.reasoning_effort.take()
        {
            self.model_efforts.insert(previous.to_owned(), effort);
        }
        if other != selected
            && let Some(other) = other
            && let Some(effort) = incoming.reasoning_effort
        {
            self.model_efforts.entry(other.to_owned()).or_insert(effort);
        } else {
            pick(
                &mut self.reasoning_effort,
                &incoming.reasoning_effort,
                prefer,
            );
        }
        if let Some(id) = selected {
            self.reasoning_effort = self.reasoning_effort.or(self.model_efforts.remove(id));
        }
        if self.reasoning_effort == Some(ReasoningEffort::Default) {
            self.reasoning_effort = None;
        }
    }

    /// Merge `incoming` in: [`Prefer::Incoming`] lets it win, [`Prefer::Stored`]
    /// lets it fill only what is unset.
    fn merge_with(&mut self, incoming: &Self, prefer: Prefer) {
        pick(&mut self.name, &incoming.name, prefer);
        let old_model = self.model.clone();
        pick(&mut self.model, &incoming.model, prefer);
        pick(&mut self.base_url, &incoming.base_url, prefer);
        pick(&mut self.alternate_urls, &incoming.alternate_urls, prefer);
        pick(&mut self.protocol, &incoming.protocol, prefer);
        pick(&mut self.api_key, &incoming.api_key, prefer);
        self.merge_efforts(old_model.as_deref(), incoming, prefer);
        prefer.merge_metadata(&mut self.metadata, &incoming.metadata);
        // The stored ids are wire ids already, so the incoming ones are
        // turned into wire ids before they are merged: a model declared
        // under its full slug then lands on the same entry.
        self.normalize_models();
        for (id, metadata) in &incoming.models {
            let id = self.stored_model(id);
            prefer.merge_metadata(self.models.entry(id).or_default(), metadata);
        }
        self.normalize();
    }

    /// Overlay `Some` fields from `overlay` onto `self`.
    pub fn merge_fields(&mut self, overlay: &ProviderConfig) {
        self.merge_with(overlay, Prefer::Incoming);
    }

    /// Copy unset fields from `src`, model by model.
    pub fn fill_missing(&mut self, src: &ProviderConfig) {
        self.merge_with(src, Prefer::Stored);
    }
}

/// `name` trimmed, or `None` when it is unset or blank.
fn non_blank(name: &str) -> Option<&str> {
    let name = name.trim();
    (!name.is_empty()).then_some(name)
}

/// Canonical vendor slug for a configured `name`.
fn canonical_name(name: &str) -> Option<String> {
    non_blank(name).map(canonical_vendor)
}

fn qualify_model(raw: &str, name: Option<&str>) -> String {
    let id = ModelId::from(raw);
    match id.vendor().or_else(|| name.and_then(non_blank)) {
        Some(vendor) => id.qualify(vendor).to_string(),
        None => raw.to_string(),
    }
}

fn wire_model(raw: &str) -> String {
    // Keep the outer provider for gateway ids like openrouter/vendor/model.
    // Removing it would route subsequent normalizations to the inner vendor.
    if raw.matches('/').count() >= 2 {
        return raw.to_owned();
    }
    let id = ModelId::from(raw);
    match id.variant() {
        Some(variant) => format!("{}:{variant}", id.wire_id()),
        None => id.wire_id().to_string(),
    }
}

/// Whether `raw` already is a wire id: a wire id names no vendor and no
/// variant, so it carries neither separator.
fn is_wire_model(raw: &str) -> bool {
    !raw.contains('/') && !raw.contains(':')
}

/// Whether a canonical vendor slug names a custom vendor. A provider with no
/// name at all is one: nothing declares which vendor would serve it.
fn is_custom_vendor_name(name: Option<&str>) -> bool {
    match name {
        Some(name) => matches!(ProviderName::from(name), ProviderName::Custom(_)),
        None => true,
    }
}

/// Only the user config can supply executable startup declarations.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RuntimeConfig {
    pub discovery: Option<oven_agent::DiscoveryMode>,
    pub defaults: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub js: Option<String>,
    pub disable_tools: Vec<String>,
    pub disable_modes: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum ToolSelection {
    Names(Vec<String>),
    Filter(Filter),
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Filter {
    disable: Vec<String>,
}

/// Missing tables use Workspace without rewriting old configuration files.
/// Only the user's file can opt in to interactive host exceptions.
#[derive(Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PermissionConfig {
    pub profile: Option<StartupProfile>,
    /// "off" still requires an interactive, locally trusted directory.
    pub sandbox: Option<SandboxPolicy>,
    pub approval: Option<oven_proto::ApprovalMode>,
    /// Sandbox exceptions require true and an explicit session opt-in.
    /// A saved Limited project can request review unless explicitly disabled.
    pub allow_host_exception: Option<bool>,
    /// Independent user opt-in, never a persisted grant.
    pub allow_full_access: Option<bool>,
}

/// Keep the two constraints separate for /permissions. Only the merged
/// settings are authoritative, and neither source carries provider data.
#[derive(Clone, Copy, Default)]
pub(crate) struct PermissionInputs {
    pub user: Option<PermissionConfig>,
    pub project: Option<PermissionConfig>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupProfile {
    ReadOnly,
    #[serde(alias = "sandbox")]
    Workspace,
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxPolicy {
    On,
    Off,
}

impl PermissionConfig {
    pub(crate) fn permits_native(self) -> bool {
        self.sandbox != Some(SandboxPolicy::On) && self.profile != Some(StartupProfile::ReadOnly)
    }

    pub(crate) fn permits_limited_review(self) -> bool {
        self.permits_native()
            && self.approval != Some(oven_proto::ApprovalMode::Never)
            && self.allow_host_exception != Some(false)
    }

    fn restrict(&mut self, project: Self, path: &Path) -> Result<(), ConfigError> {
        use StartupProfile::*;
        use oven_proto::ApprovalMode::*;
        if project.allow_host_exception == Some(true)
            || project.allow_full_access == Some(true)
            || project.sandbox == Some(SandboxPolicy::Off)
            || (self.profile == Some(ReadOnly) && project.profile == Some(Workspace))
            || (self.approval == Some(Never) && project.approval == Some(OnRequest))
        {
            return Err(ConfigError::Permission(
                path.into(),
                "project cannot raise permissions",
            ));
        }
        if project.allow_full_access == Some(false) || project.allow_host_exception == Some(false) {
            self.allow_full_access = Some(false);
        }
        if project.profile == Some(Workspace) || project.sandbox == Some(SandboxPolicy::On) {
            self.sandbox = Some(SandboxPolicy::On);
        }
        self.profile = project.profile.or(self.profile);
        self.approval = project.approval.or(self.approval);
        self.allow_host_exception = project.allow_host_exception.or(self.allow_host_exception);
        Ok(())
    }
}

/// Per-process behavioural knobs that are provider-agnostic.
/// The canonical on-disk shape uses `active` at the root and keyed provider
/// tables. The active provider selection itself is stored as just its slug.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "RawAppConfig")]
pub struct AppConfig {
    /// Active provider, written as the root `active` key. The slug is also the
    /// `[providers.<slug>]` table key, so the saved file never repeats it.
    #[serde(
        rename = "active",
        serialize_with = "ProviderSelection::serialize_name",
        skip_serializing_if = "is_default"
    )]
    pub active_provider: ProviderSelection,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub permissions: Option<PermissionConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ptc: Option<oven_js::ptc::Settings>,
    /// User-only. Unset uses inline provider metadata without an additional request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title_model: Option<String>,
    pub request_timeout_secs: u64,
    pub max_retries: u32,
    pub base_backoff_ms: u64,
    /// Fraction of the model's context window that triggers automatic
    /// history compaction after a turn completes. `0` disables it. Has no
    /// effect when the active model's window size is unknown.
    pub compact_threshold: f64,
    /// Provider round trips one turn may take before the loop asks whether to
    /// keep going. Bounds what a single user request can spend.
    pub max_iters: usize,
    /// Maximum number of temporary runs without a session. Zero disables cleanup.
    pub trace_keep: usize,
    /// Soft size limit for temporary runs in MiB. Zero disables the size limit.
    pub trace_max_mb: u64,
    #[serde(skip_serializing_if = "is_default")]
    pub runtime: RuntimeConfig,
    /// Tools to mount, by name (`file_read`, `file_write`, `bash`). Empty
    /// means the built-in default set.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// Delegation to subagents.
    #[serde(skip_serializing_if = "is_default")]
    pub subagents: SubagentConfig,
    /// MCP server declarations. Key is the local id used to refer to a server.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mcps: BTreeMap<String, McpServerConfig>,
    /// Saved vendors keyed by canonical slug (`deepseek`, `xai`, …).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub providers: BTreeMap<String, ProviderConfig>,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ProviderSelection {
    pub name: String,
}

impl ProviderSelection {
    fn serialize_name<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.name)
    }
}

#[derive(Debug, Deserialize)]
#[serde(default)]
struct RawAppConfig {
    title_model: Option<String>,
    permissions: Option<PermissionConfig>,
    ptc: Option<oven_js::ptc::Settings>,
    active: Option<String>,
    /// Legacy `[provider]` block, whose `name` used to carry the selection.
    provider: Option<ProviderConfig>,
    providers: BTreeMap<String, ProviderConfig>,
    request_timeout_secs: u64,
    max_retries: u32,
    base_backoff_ms: u64,
    compact_threshold: f64,
    max_iters: usize,
    trace_keep: usize,
    trace_max_mb: u64,
    tools: Option<ToolSelection>,
    modes: Filter,
    runtime: RuntimeConfig,
    subagents: SubagentConfig,
    mcps: BTreeMap<String, McpServerConfig>,
}

impl Default for RawAppConfig {
    fn default() -> Self {
        Self {
            title_model: None,
            permissions: None,
            ptc: None,
            active: None,
            provider: None,
            providers: BTreeMap::new(),
            request_timeout_secs: DEFAULT_REQUEST_TIMEOUT_SECS,
            max_retries: DEFAULT_MAX_RETRIES,
            base_backoff_ms: DEFAULT_BASE_BACKOFF_MS,
            compact_threshold: DEFAULT_COMPACT_THRESHOLD,
            max_iters: DEFAULT_MAX_ITERS,
            trace_keep: DEFAULT_KEEP,
            trace_max_mb: DEFAULT_MAX_MB,
            tools: None,
            modes: Filter::default(),
            runtime: RuntimeConfig::default(),
            subagents: SubagentConfig::default(),
            mcps: BTreeMap::new(),
        }
    }
}

/// How subagents are allowed to run. The tools a subagent may use come from
/// its role, not from here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SubagentConfig {
    /// Mount the delegation tools. Disabled hides `task` and `task_output`.
    pub enabled: bool,
    /// Subagents allowed to run at once. Further spawns wait for a slot.
    pub max_concurrent: usize,
    /// Provider round trips one subagent may take.
    pub max_iters: usize,
    /// Override for explicitly requested long background turns.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub long_max_iters: Option<usize>,
    /// Start a turn when a background subagent finishes while the agent is
    /// idle, so its report is answered without waiting for the user.
    pub wake_on_finish: bool,
}

impl SubagentConfig {
    pub(crate) fn long_budget(&self) -> usize {
        // Preserve existing customized budgets unless the user sets both.
        self.long_max_iters
            .unwrap_or(if self.max_iters == DEFAULT_SUBAGENT_ITERS {
                DEFAULT_MAX_ITERS
            } else {
                self.max_iters
            })
    }

    /// Overlay the fields `incoming` sets on this one; the ones it leaves at
    /// their default keep what was stored.
    fn merge_fields(&mut self, incoming: &SubagentConfig) {
        let default = SubagentConfig::default();
        if incoming.enabled != default.enabled {
            self.enabled = incoming.enabled;
        }
        if incoming.max_concurrent != default.max_concurrent {
            self.max_concurrent = incoming.max_concurrent;
        }
        if incoming.max_iters != default.max_iters {
            self.max_iters = incoming.max_iters;
        }
        self.long_max_iters = incoming.long_max_iters.or(self.long_max_iters);
        if incoming.wake_on_finish != default.wake_on_finish {
            self.wake_on_finish = incoming.wake_on_finish;
        }
    }
}

impl Default for SubagentConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            max_concurrent: DEFAULT_SUBAGENT_CONCURRENT,
            max_iters: DEFAULT_SUBAGENT_ITERS,
            long_max_iters: None,
            wake_on_finish: true,
        }
    }
}

impl From<RawAppConfig> for AppConfig {
    fn from(raw: RawAppConfig) -> Self {
        let mut runtime = raw.runtime;
        runtime.disable_modes.extend(raw.modes.disable);
        let tools = match raw.tools {
            Some(ToolSelection::Names(names)) => names,
            Some(ToolSelection::Filter(filter)) => {
                runtime.disable_tools.extend(filter.disable);
                Vec::new()
            }
            None => Vec::new(),
        };
        let mut config = Self {
            title_model: raw.title_model,
            permissions: raw.permissions,
            ptc: raw.ptc,
            active_provider: ProviderSelection::default(),
            providers: BTreeMap::new(),
            request_timeout_secs: raw.request_timeout_secs,
            max_retries: raw.max_retries,
            base_backoff_ms: raw.base_backoff_ms,
            compact_threshold: raw.compact_threshold,
            max_iters: raw.max_iters,
            trace_keep: raw.trace_keep,
            trace_max_mb: raw.trace_max_mb,
            tools,
            runtime,
            subagents: raw.subagents,
            mcps: raw.mcps,
        };

        let mut add_provider = |key: &str, mut provider: ProviderConfig| {
            let name = provider
                .name
                .as_deref()
                .and_then(canonical_name)
                .unwrap_or_else(|| canonical_vendor(key));
            provider.name = Some(name.clone());
            config.merge_provider(&name, &provider);
            name
        };
        for (key, provider) in raw.providers {
            add_provider(&key, provider);
        }

        // Legacy `[provider]` block: its `name` was the selection and its
        // other fields an override on top of the matching saved vendor.
        let legacy = raw.provider.map(|provider| add_provider("", provider));

        let active = raw
            .active
            .map(|name| canonical_vendor(&name))
            .or(legacy)
            .or_else(|| {
                (config.providers.len() == 1)
                    .then(|| config.providers.keys().next().cloned().unwrap())
            });
        if let Some(active) = active.filter(|name| config.providers.contains_key(name)) {
            config.active_provider.name = active;
        }

        config
    }
}

impl Default for AppConfig {
    fn default() -> Self {
        let mut config = Self::empty();
        config.providers.insert(
            DEFAULT_PROVIDER.into(),
            ProviderConfig {
                name: Some(DEFAULT_PROVIDER.into()),
                ..Default::default()
            },
        );
        config.active_provider.name = DEFAULT_PROVIDER.into();
        config
    }
}

impl AppConfig {
    pub fn valid_title_model(value: &str) -> bool {
        matches!(value, NATIVE_TITLE | NO_TITLE)
            || !value.contains(char::is_whitespace)
                && !value.contains(char::is_control)
                && value.split_once('/').is_some_and(|(vendor, model)| {
                    !vendor.is_empty() && !model.is_empty() && !model.starts_with(['/', ':'])
                })
    }

    pub fn request_timeout(&self) -> Duration {
        Duration::from_secs(self.request_timeout_secs)
    }

    pub fn base_backoff(&self) -> Duration {
        Duration::from_millis(self.base_backoff_ms)
    }

    /// Apply `overlay` on top of `self`. Non-default fields in `overlay` win.
    pub fn merge(&mut self, overlay: AppConfig) {
        if overlay.title_model.is_some() {
            self.title_model = overlay.title_model;
        }
        self.ptc = overlay.ptc.or(self.ptc);
        self.permissions = overlay.permissions.or(self.permissions);
        if !overlay.active_provider.name.is_empty() {
            self.active_provider = overlay.active_provider;
        }
        for (name, provider) in overlay.providers {
            self.merge_provider(&canonical_vendor(&name), &provider);
        }
        // Defaults mean a file left the field unset, so keep the stored value.
        if overlay.request_timeout_secs != DEFAULT_REQUEST_TIMEOUT_SECS {
            self.request_timeout_secs = overlay.request_timeout_secs;
        }
        if overlay.max_retries != DEFAULT_MAX_RETRIES {
            self.max_retries = overlay.max_retries;
        }
        if overlay.base_backoff_ms != DEFAULT_BASE_BACKOFF_MS {
            self.base_backoff_ms = overlay.base_backoff_ms;
        }
        if overlay.compact_threshold != DEFAULT_COMPACT_THRESHOLD {
            self.compact_threshold = overlay.compact_threshold;
        }
        if overlay.max_iters != DEFAULT_MAX_ITERS {
            self.max_iters = overlay.max_iters;
        }
        if overlay.trace_keep != DEFAULT_KEEP {
            self.trace_keep = overlay.trace_keep;
        }
        if overlay.trace_max_mb != DEFAULT_MAX_MB {
            self.trace_max_mb = overlay.trace_max_mb;
        }
        self.runtime.discovery = overlay.runtime.discovery.or(self.runtime.discovery);
        self.runtime.defaults = overlay.runtime.defaults.or(self.runtime.defaults);
        if overlay.runtime.js.is_some() {
            self.runtime.js = overlay.runtime.js;
        }
        self.runtime
            .disable_modes
            .extend(overlay.runtime.disable_modes);
        self.runtime
            .disable_tools
            .extend(overlay.runtime.disable_tools);
        self.subagents.merge_fields(&overlay.subagents);
        // The tools already mounted, so the ones the overlay adds are looked
        // up once instead of once per name.
        let mounted: BTreeSet<&str> = self.tools.iter().map(String::as_str).collect();
        let mut added: Vec<String> = Vec::new();
        for name in overlay.tools {
            if !mounted.contains(name.as_str()) && !added.contains(&name) {
                added.push(name);
            }
        }
        self.tools.extend(added);
        for (id, server) in overlay.mcps {
            self.mcps.entry(id).or_default().merge_fields(&server);
        }
    }

    /// Merge one provider table into the saved vendors under `name`, and hand
    /// back the saved entry.
    pub fn merge_provider(&mut self, name: &str, provider: &ProviderConfig) -> &mut ProviderConfig {
        let entry = self.providers.entry(name.to_string()).or_default();
        entry.merge_fields(provider);
        entry
    }

    pub fn active_provider_config(&self) -> Option<&ProviderConfig> {
        self.providers.get(&self.active_provider.name)
    }

    pub fn active_provider_config_mut(&mut self) -> Option<&mut ProviderConfig> {
        self.providers.get_mut(&self.active_provider.name)
    }

    /// True when no configured provider can be used.
    pub fn needs_setup(&self) -> bool {
        self.providers.values().all(ProviderConfig::needs_setup)
    }

    /// Configured cloud and local providers.
    fn configured(&self) -> impl Iterator<Item = (&String, &ProviderConfig)> {
        self.providers
            .iter()
            .filter(|(_, provider)| !provider.needs_setup())
    }

    /// Canonical slugs of usable providers, including keyless local servers.
    pub fn configured_providers(&self) -> Vec<String> {
        self.configured().map(|(name, _)| name.clone()).collect()
    }

    pub(crate) fn provider_settings(&self) -> BTreeMap<String, oven_proto::ProviderSettings> {
        self.configured()
            .map(|(name, p)| {
                let models = p
                    .models
                    .iter()
                    .filter_map(|(id, m)| {
                        let settings = oven_proto::ModelSettings {
                            reasoning: m.reasoning.as_ref().map(|r| r.0.clone()),
                            context_window: m.context_window,
                            max_output_tokens: m.max_output_tokens,
                        };
                        (settings != Default::default()).then(|| (id.clone(), settings))
                    })
                    .collect();
                (
                    name.clone(),
                    oven_proto::ProviderSettings {
                        base_url: p.display_base_url().map(str::to_owned),
                        alternate_urls: p.display_alternate_urls(),
                        protocol: p.protocol.or_else(|| p.local_protocol()),
                        reasoning: p.metadata.reasoning.as_ref().map(|r| r.0.clone()),
                        models,
                    },
                )
            })
            .collect()
    }

    pub fn registerable_providers(&self) -> impl Iterator<Item = &ProviderConfig> {
        self.configured().map(|(_, provider)| provider)
    }

    pub fn select_provider(&mut self, name: &str) -> Result<(), ConfigError> {
        let name = canonical_vendor(name);
        if !self.providers.contains_key(&name) {
            return Err(ConfigError::InvalidProvider(name));
        }
        self.active_provider.name = name;
        Ok(())
    }

    /// Resolve the initial ceiling before touching optional integrations.
    pub fn startup_permissions(&self) -> oven_proto::PermissionSettings {
        let policy = self.permissions.unwrap_or_default();
        oven_proto::PermissionSettings {
            profile: match policy.profile {
                Some(StartupProfile::ReadOnly) => oven_proto::PermissionProfile::ReadOnly,
                _ => oven_proto::PermissionProfile::Workspace,
            },
            approval: policy.approval.unwrap_or_default(),
            allow_host_exception: false,
        }
    }

    async fn project_config(path: &Path) -> Result<Option<Self>, ConfigError> {
        if path.file_name().is_none_or(|name| name != ".oven.toml") {
            return Self::load_file(path).await;
        }
        let path = path.to_owned();
        let file = path.clone();
        let result = tokio::task::spawn_blocking(move || {
            use std::io::Read;
            let root = file
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
            let mut data = String::new();
            oven_host::GuardedRoot::new(root)?
                .project_config()?
                .take(1_048_577)
                .read_to_string(&mut data)?;
            if data.len() > 1_048_576 {
                return Err(io::Error::other("project configuration exceeds 1 MiB"));
            }
            Ok(data)
        })
        .await
        .map_err(|e| ConfigError::Read(path.clone(), io::Error::other(e)))?;
        match result {
            Ok(text) => toml::from_str(&text)
                .map(Some)
                .map_err(|e| ConfigError::Parse(path, e)),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ConfigError::Read(path, e)),
        }
    }

    /// Read one file on its own: no default merged in, so a caller that means
    /// to rewrite the file does not write another file's values into it.
    pub async fn load_file(path: &Path) -> Result<Option<AppConfig>, ConfigError> {
        match fs::read_to_string(path).await {
            Ok(text) => {
                let cfg: AppConfig =
                    toml::from_str(&text).map_err(|e| ConfigError::Parse(path.to_path_buf(), e))?;
                Ok(Some(cfg))
            }
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
            Err(e) => Err(ConfigError::Read(path.to_path_buf(), e)),
        }
    }

    /// Merge trusted user settings first. A workspace may only remove capabilities.
    pub async fn load(
        user_config: Option<&Path>,
        project_config: Option<&Path>,
    ) -> Result<Self, ConfigError> {
        Ok(Self::load_with_inputs(user_config, project_config).await?.0)
    }

    pub(crate) async fn load_with_inputs(
        user_config: Option<&Path>,
        project_config: Option<&Path>,
    ) -> Result<(Self, PermissionInputs), ConfigError> {
        let mut cfg = AppConfig::default();
        if let Some(path) = user_config
            && let Some(user) = Self::load_file(path).await?
        {
            cfg.merge(user);
        }
        let mut inputs = PermissionInputs {
            user: cfg.permissions,
            project: None,
        };
        if let Some(path) = project_config
            && let Some(project) = Self::project_config(path).await?
        {
            if project.runtime.js.is_some() {
                return Err(ConfigError::ProjectScript(path.into()));
            }
            if project.ptc.is_some() {
                return Err(ConfigError::Permission(
                    path.into(),
                    "PTC isolation is a user-only setting",
                ));
            }
            if let Some(policy) = project.permissions {
                inputs.project = Some(policy);
                cfg.permissions
                    .get_or_insert_default()
                    .restrict(policy, path)?;
            }
            cfg.runtime
                .disable_tools
                .extend(project.runtime.disable_tools);
            cfg.runtime
                .disable_modes
                .extend(project.runtime.disable_modes);
            cfg.subagents.enabled &= project.subagents.enabled;
        }
        Ok((cfg, inputs))
    }

    /// Default user config location: `~/.oven/config.toml`.
    pub fn default_user_config_path() -> Option<PathBuf> {
        crate::platform::dirs::user_config_path()
    }

    /// Default project config path: `.oven.toml` in the given workspace root.
    pub fn default_project_config_path(root: &Path) -> PathBuf {
        root.join(".oven.toml")
    }

    /// Create a template user config at the default location if it does not
    /// exist yet. Existing configs are left untouched.
    pub async fn ensure_user_config() -> Result<(), ConfigError> {
        if let Some(path) = Self::default_user_config_path() {
            Self::ensure_user_config_at(&path).await?;
        }
        Ok(())
    }

    async fn ensure_user_config_at(path: &Path) -> Result<(), ConfigError> {
        config_dir(path).await?;
        let mut file = match create_private_file(path).await {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => return Ok(()),
            Err(e) => return Err(ConfigError::Write(path.to_path_buf(), e)),
        };
        file.write_all(DEFAULT_USER_CONFIG.as_bytes())
            .await
            .map_err(|e| ConfigError::Write(path.to_path_buf(), e))?;
        file.sync_all()
            .await
            .map_err(|e| ConfigError::Write(path.to_path_buf(), e))
    }

    /// Update one provider and rewrite the file in the canonical format. The
    /// provider is the overlay's `name`, or the active one when unset.
    pub async fn save_provider_at(
        path: &Path,
        overlay: &ProviderConfig,
    ) -> Result<(), ConfigError> {
        Self::update_provider_at(path, overlay, true).await
    }

    pub(crate) async fn update_provider_at(
        path: &Path,
        overlay: &ProviderConfig,
        activate: bool,
    ) -> Result<(), ConfigError> {
        config_dir(path).await?;
        let _lock = oven_host::update_guard(path)
            .await
            .map_err(|e| ConfigError::Write(path.to_owned(), e))?;
        let mut config = Self::load_file(path).await?.unwrap_or_default();
        let name = overlay
            .name
            .as_deref()
            .and_then(canonical_name)
            .or_else(|| {
                (!config.active_provider.name.is_empty())
                    .then(|| config.active_provider.name.clone())
            })
            .ok_or_else(|| ConfigError::InvalidProvider("provider name is required".into()))?;
        config.merge_provider(&name, overlay).name = Some(name.clone());
        if activate {
            config.active_provider.name = name;
        }
        Self::save_at(path, &config).await
    }

    /// Write a whole config to `path` in the canonical format, creating the
    /// parent directory when it does not exist yet. The bytes land in a
    /// temporary file in the same directory and are renamed into place.
    pub async fn save_at(path: &Path, config: &AppConfig) -> Result<(), ConfigError> {
        config_dir(path).await?;
        let text = toml::to_string_pretty(config)
            .map_err(|e| ConfigError::Serialize(path.to_path_buf(), e))?;
        write_atomic(path, &text)
            .await
            .map_err(|e| ConfigError::Write(path.to_path_buf(), e))
    }

    /// One provider's `[providers.<slug>]` block exactly as it would be
    /// written, with the API key masked so a preview can be shown and kept.
    pub fn provider_toml(provider: &ProviderConfig) -> Result<String, ConfigError> {
        let mut provider = provider.clone();
        if provider.api_key.is_some() {
            provider.api_key = Some(REDACTED_KEY.to_string());
        }
        let slug = provider.name.clone().unwrap_or_default();
        let providers = BTreeMap::from([(slug, provider)]);
        toml::to_string_pretty(&BTreeMap::from([("providers", providers)]))
            .map_err(|e| ConfigError::Serialize(PathBuf::from("<preview>"), e))
    }

    /// No saved providers and no selection: the starting point for a config
    /// file that does not exist yet. [`Default`] instead seeds the builtin
    /// `deepseek` entry, which must not be baked into a new file.
    pub fn empty() -> Self {
        RawAppConfig::default().into()
    }

    /// Drop a saved provider. When it was the active one, the first remaining
    /// provider takes over; with none left the selection is cleared and the
    /// next interactive start opens `/setup`.
    pub fn remove_provider(&mut self, name: &str) -> bool {
        let name = canonical_vendor(name);
        if self.providers.remove(&name).is_none() {
            return false;
        }
        if self.active_provider.name == name {
            self.active_provider.name = self.providers.keys().next().cloned().unwrap_or_default();
        }
        true
    }

    /// Drop one declared model. `Some(true)` also means `model` named it and
    /// the provider now falls back to its preset (`OVEN_MODEL`, then the
    /// vendor default) rather than to a model that no longer exists; `None`
    /// means nothing matched, so there was nothing to remove.
    pub fn remove_model(&mut self, name: &str, id: &str) -> Option<bool> {
        let wire_id = wire_model(id);
        let provider = self.providers.get_mut(&canonical_vendor(name))?;
        let declared = provider.models.remove(&wire_id).is_some();
        let selected = provider.model.as_deref() == Some(wire_id.as_str());
        provider
            .model_efforts
            .remove(ModelId::without_variant(&wire_id));
        if selected {
            provider.reasoning_effort = None;
            provider.model = None;
        }
        (declared || selected).then_some(selected)
    }
}

/// Template written to the user config location on first run. Sourced from
/// `config.example.toml` so the example and the default template stay in sync.
const DEFAULT_USER_CONFIG: &str = include_str!("../../config.example.toml");

fn config_temp_path(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let pid = process::id();
    let seq = CONFIG_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.{pid}.{seq}.{CONFIG_TMP_EXTENSION}"))
}

async fn config_dir(path: &Path) -> Result<(), ConfigError> {
    if let Some(parent) = path.parent() {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder
            .recursive(true)
            .create(parent)
            .await
            .map_err(|e| ConfigError::Write(path.to_owned(), e))?;
    }
    Ok(())
}

async fn create_private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    options.mode(0o600);
    options.write(true).create_new(true).open(path).await
}

async fn write_atomic(path: &Path, text: &str) -> Result<(), io::Error> {
    let tmp = config_temp_path(path);
    let mut file = create_private_file(&tmp).await?;
    let write = async {
        file.write_all(text.as_bytes()).await?;
        file.sync_all().await?;
        drop(file);
        fs::rename(&tmp, path).await
    };
    if let Err(err) = write.await {
        fs::remove_file(&tmp).await.ok();
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_config(raw: &str) -> AppConfig {
        toml::from_str(raw).unwrap()
    }

    fn config_file(name: &str) -> (tempdir::TempDir, PathBuf) {
        let tmp = tempdir::TempDir::new(name).unwrap();
        let path = tmp.path().join(SAVED_CONFIG_FILE);
        (tmp, path)
    }

    fn provider(name: &str) -> ProviderConfig {
        ProviderConfig {
            name: Some(name.into()),
            ..Default::default()
        }
    }

    async fn save_connection(path: &Path, name: &str, key: &str, model: &str) {
        let config = ProviderConfig {
            api_key: Some(key.into()),
            model: Some(model.into()),
            ..provider(name)
        };
        AppConfig::save_provider_at(path, &config).await.unwrap();
    }

    #[tokio::test]
    async fn title_model_is_user_only_and_survives_unrelated_config_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("config.toml");
        let project = tmp.path().join(".oven.toml");
        std::fs::write(&user, "title_model = 'local/team/title'\n").unwrap();
        std::fs::write(&project, "title_model = 'remote/new-model'\n").unwrap();
        let config = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
        assert_eq!(config.title_model.as_deref(), Some("local/team/title"));
        AppConfig::save_at(&user, &config).await.unwrap();
        let saved = AppConfig::load_file(&user).await.unwrap().unwrap();
        assert_eq!(saved.title_model, config.title_model);
        assert_eq!(
            AppConfig::load(None, Some(&project))
                .await
                .unwrap()
                .title_model,
            None
        );
    }

    #[tokio::test]
    async fn runtime_profile_is_user_only_and_filters_survive_saving() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("config.toml");
        let project = tmp.path().join("project.toml");
        std::fs::write(
            &user,
            r#"
[runtime]
defaults=false
js='oven.setTools(["file_read"])'
[tools]
disable=["bash"]
[modes]
disable=["ask"]
"#,
        )
        .unwrap();
        std::fs::write(&project, "tools=['file_write']\n[runtime]\ndefaults=true").unwrap();
        let cfg = AppConfig::load(Some(&user), Some(&project)).await.unwrap();
        assert_eq!(cfg.runtime.defaults, Some(false));
        assert!(cfg.tools.is_empty());
        assert_eq!(cfg.runtime.disable_tools, ["bash"]);
        assert_eq!(cfg.runtime.disable_modes, ["ask"]);
        let saved = parse_config(&toml::to_string(&cfg).unwrap());
        assert_eq!(saved.runtime, cfg.runtime);
        assert!(matches!(
            AppConfig::load(None, Some(&user)).await,
            Err(ConfigError::ProjectScript(_))
        ));
    }

    #[tokio::test]
    async fn empty_script_is_also_user_only() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        std::fs::write(&path, "[runtime]\njs=''").unwrap();
        let config = AppConfig::load(Some(&path), None).await.unwrap();
        assert_eq!(config.runtime.js.as_deref(), Some(""));
        assert!(matches!(
            AppConfig::load(None, Some(&path)).await,
            Err(ConfigError::ProjectScript(_))
        ));
    }

    const SAVED_CONFIG_FILE: &str = "config.toml";
    const STALE_CONFIG_TAIL: &str = "stale-tail-must-not-remain";
    const EXISTING_USER_CONFIG: &str =
        "active = \"deepseek\"\n[providers.deepseek]\nmodel = \"kept\"\n";
    const EDITED_USER_CONFIG: &str =
        "active = \"deepseek\"\n[providers.deepseek]\nmodel = \"edited\"\n";

    #[test]
    fn legacy_profiles_are_ignored_when_rewriting_config() {
        let toml = r#"
active = "deepseek"
active_profile = "balanced"

[providers.deepseek]
model = "deepseek-v4-flash"
reasoning_effort = "high"

[profiles.balanced]
deepseek = { model = "deepseek-v4-pro", effort = "medium" }
"#;
        let config = parse_config(toml);
        let provider = config.active_provider_config().unwrap();
        assert_eq!(provider.model.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(provider.reasoning_effort, Some(ReasoningEffort::High));
        let written = toml::to_string(&config).unwrap();
        assert!(!written.contains("active_profile"));
        assert!(!written.contains("[profiles"));
        assert_eq!(toml::from_str::<AppConfig>(&written).unwrap(), config);
    }

    #[tokio::test]
    async fn ensure_user_config_creates_template_once() {
        let (_tmp, path) = config_file("oven-config");
        AppConfig::ensure_user_config_at(&path).await.unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path: &Path| path.metadata().unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&path), 0o600);
            let nested = path.with_file_name(".oven").join("config.toml");
            AppConfig::ensure_user_config_at(&nested).await.unwrap();
            assert_eq!(mode(nested.parent().unwrap()), 0o700);
            assert_eq!(mode(&nested), 0o600);
            AppConfig::save_at(&nested, &AppConfig::default())
                .await
                .unwrap();
            assert_eq!(mode(&nested), 0o600);
        }
        assert_eq!(std::fs::read_to_string(&path).unwrap(), DEFAULT_USER_CONFIG);
        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let mut expected = AppConfig::default();
        expected.merge(toml::from_str(DEFAULT_USER_CONFIG).unwrap());
        assert_eq!(cfg, expected);

        std::fs::write(&path, EDITED_USER_CONFIG).unwrap();
        AppConfig::ensure_user_config_at(&path).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), EDITED_USER_CONFIG);
        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        assert_eq!(
            cfg.active_provider_config().unwrap().model.as_deref(),
            Some("edited")
        );
    }

    #[tokio::test]
    async fn ensure_user_config_at_keeps_an_existing_file() {
        let (_tmp, path) = config_file("oven-ensure-exists");
        std::fs::write(&path, EXISTING_USER_CONFIG).unwrap();
        AppConfig::ensure_user_config_at(&path).await.unwrap();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            EXISTING_USER_CONFIG
        );
    }

    #[test]
    fn discovery_config_merges_with_provider_limits() {
        let mut config =
            parse_config("[runtime]\ndiscovery='off'\n[providers.demo]\nmax_declared_tools=2");
        assert_eq!(
            config.runtime.discovery,
            Some(oven_agent::DiscoveryMode::Off)
        );
        config.merge(toml::from_str("[runtime]\ndiscovery='always'").unwrap());
        assert_eq!(
            config.runtime.discovery,
            Some(oven_agent::DiscoveryMode::Always)
        );
        assert_eq!(
            config.providers["demo"].metadata.max_declared_tools,
            Some(2)
        );
        assert!(toml::from_str::<AppConfig>("[runtime]\ndiscovery='unknown'").is_err());
    }

    #[test]
    fn model_metadata_parses_merges_and_roundtrips() {
        let cfg = parse_config(
            "active = \"myproxy\"\n\n[providers.myproxy]\napi_key = \"k\"\n\n[providers.myproxy.models.\"my-model\"]\ncontext_window = 200000\nmax_output_tokens = 8192\nsupports_vision = false\n",
        );
        let provider = cfg.active_provider_config().unwrap();
        let params = &provider.models["my-model"];
        assert_eq!(params.context_window, Some(200_000));
        assert_eq!(params.max_output_tokens, Some(8192));
        assert_eq!(params.supports_vision, Some(false));
        assert_eq!(params.supports_tools, None);

        let mut base = ProviderConfig::default();
        base.merge_fields(provider);
        assert_eq!(base.models["my-model"].context_window, Some(200_000));

        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("[providers.myproxy.models.my-model]"));
        assert!(!text.contains("id ="));
        let reparsed = parse_config(&text);
        assert_eq!(reparsed, cfg);
    }

    #[test]
    fn provider_maps_keep_toml_values_and_the_last_supplied_field() {
        let provider: ProviderConfig = serde_json::from_str(
            r#"{"model":"a","model":"b","context_window":1,"context_window":2,"discovered":{"key":"ignored"}}"#,
        )
        .unwrap();
        assert_eq!(provider.model.as_deref(), Some("b"));
        assert_eq!(provider.metadata.context_window, Some(2));
        assert!(provider.discovered.is_empty());
        assert!(serde_json::from_str::<ProviderConfig>(r#"{"name":null}"#).is_err());
        assert!(toml::from_str::<ProviderConfig>("model='a'\nmodel='b'").is_err());
    }

    #[test]
    fn legacy_model_entries_still_parse() {
        let cfg = parse_config(
            "active = \"myproxy\"\n\n[[providers.myproxy.models]]\nid = \"my-model\"\ncontext_window = 200000\n",
        );
        assert_eq!(
            cfg.active_provider_config().unwrap().models["my-model"].context_window,
            Some(200_000)
        );
    }

    #[test]
    fn legacy_provider_block_selects_and_overrides() {
        let cfg = parse_config(
            "[provider]\nname = \"grok\"\nreasoning_effort = \"high\"\n\n[providers.xai]\napi_key = \"xai-key\"\nmodel = \"grok-4.6\"\n",
        );
        assert_eq!(cfg.active_provider.name, "xai");
        let provider = cfg.active_provider_config().unwrap();
        assert_eq!(provider.name.as_deref(), Some("xai"));
        assert_eq!(provider.api_key.as_deref(), Some("xai-key"));
        assert_eq!(provider.reasoning_effort, Some(ReasoningEffort::High));
        assert_eq!(provider.model.as_deref(), Some("grok-4.6"));
    }

    #[test]
    fn a_model_without_a_window_falls_back_to_the_default() {
        let cfg = parse_config(
            "active = \"p\"\n\n[providers.p.models.\"m\"]\nmax_output_tokens = 8192\n",
        );
        let provider = cfg.active_provider_config().unwrap();
        let models: Vec<_> = provider.effective_models().collect();
        assert_eq!(models[0].1.context_window, Some(DEFAULT_CONTEXT_WINDOW));
        assert_eq!(models[0].1.max_output_tokens, Some(8192));
    }

    #[test]
    fn provider_metadata_fills_every_model_that_leaves_a_field_unset() {
        let cfg = parse_config(
            r#"
active = "myproxy"

[providers.myproxy]
api_key = "k"
context_window = 200000
supports_vision = false

[providers.myproxy.models."a"]
max_output_tokens = 4096

[providers.myproxy.models."b"]
max_output_tokens = 8192
supports_vision = true
"#,
        );
        let provider = cfg.active_provider_config().unwrap();
        let models: Vec<_> = provider.effective_models().collect();
        assert_eq!(models[0].0, "a");
        assert_eq!(models[0].1.context_window, Some(200_000));
        assert_eq!(models[0].1.supports_vision, Some(false));
        assert_eq!(models[0].1.max_output_tokens, Some(4096));
        assert_eq!(models[1].0, "b");
        assert_eq!(models[1].1.context_window, Some(200_000));
        assert_eq!(models[1].1.max_output_tokens, Some(8192));
        assert_eq!(models[1].1.supports_vision, Some(true));
        // The stored entries stay as written, so a save never bakes the
        // inherited values in.
        assert_eq!(provider.models["a"].context_window, None);
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("context_window = 200000"), "{text}");
        assert!(text.contains("[providers.myproxy.models.a]"), "{text}");
        assert_eq!(toml::from_str::<AppConfig>(&text).unwrap(), cfg);
    }

    #[test]
    fn a_model_that_only_inherits_remains_selectable_after_save() {
        let cfg = parse_config(
            "active = \"p\"\n\n[providers.p]\ncontext_window = 200000\n\n[providers.p.models.\"m\"]\n",
        );
        let text = toml::to_string_pretty(&cfg).unwrap();
        let reloaded = parse_config(&text);
        assert!(reloaded.providers["p"].models["m"].is_empty());
        assert_eq!(
            reloaded.providers["p"].metadata.context_window,
            Some(200_000)
        );
    }

    #[test]
    fn an_id_only_model_survives_when_no_metadata_is_declared() {
        let cfg = parse_config("active = \"p\"\n\n[providers.p.models.\"m\"]\n");
        let text = toml::to_string_pretty(&cfg).unwrap();
        assert!(text.contains("[providers.p.models.m]"), "{text}");
        let reloaded = parse_config(&text);
        assert!(reloaded.providers["p"].models.contains_key("m"));
    }

    #[test]
    fn provider_metadata_merges_across_files_field_by_field() {
        let base = parse_config(
            "active = \"p\"\n\n[providers.p]\ncontext_window = 200000\nmax_output_tokens = 8192\n",
        );
        let overlay = parse_config("[providers.p]\ncontext_window = 100000\n");
        let mut merged = AppConfig::default();
        merged.merge(base);
        merged.merge(overlay);
        let metadata = &merged.providers["p"].metadata;
        assert_eq!(metadata.context_window, Some(100_000));
        assert_eq!(metadata.max_output_tokens, Some(8192));
    }

    #[test]
    fn model_entry_overrides_provider_metadata() {
        let cfg = parse_config(
            "active = \"p\"\n\n[providers.p]\ncontext_window = 200000\nmax_output_tokens = 8192\n\n[providers.p.models.\"m\"]\ncontext_window = 1000000\n",
        );
        let models: Vec<_> = cfg
            .active_provider_config()
            .unwrap()
            .effective_models()
            .collect();
        assert_eq!(models[0].1.context_window, Some(1_000_000));
        assert_eq!(models[0].1.max_output_tokens, Some(8192));
    }

    #[test]
    fn a_model_declared_under_its_full_slug_merges_onto_the_wire_id() {
        let mut stored = ProviderConfig {
            models: BTreeMap::from([(
                "grok-4.6".to_string(),
                ModelMetadata {
                    context_window: Some(200_000),
                    ..Default::default()
                },
            )]),
            ..provider("xai")
        };
        stored.normalize();
        let overlay = ProviderConfig {
            models: BTreeMap::from([(
                "xai/grok-4.6".to_string(),
                ModelMetadata {
                    max_output_tokens: Some(8_192),
                    ..Default::default()
                },
            )]),
            ..provider("xai")
        };

        stored.merge_fields(&overlay);

        let model = &stored.models["grok-4.6"];
        assert_eq!(model.context_window, Some(200_000));
        assert_eq!(model.max_output_tokens, Some(8_192));
        assert_eq!(stored.models.len(), 1);
    }

    #[test]
    fn provider_views_omit_credentials_in_connection_urls() {
        let config = parse_config(
            r#"
            [providers.gateway]
            api_key = "private-key"
            base_url = "https://user:private-password@example.test/v1"
            alternate_urls = ["https://safe.example/v1", "https://example.test?token=private-token"]

            [providers.ollama]
            model = "local"
            base_url = "http://127.0.0.1:11434"
            "#,
        );
        let settings = config.provider_settings();
        assert_eq!(
            settings["ollama"].base_url.as_deref(),
            Some("http://127.0.0.1:11434")
        );
        assert!(settings["gateway"].base_url.is_none());
        assert!(settings["gateway"].alternate_urls.is_empty());
        let active = config.providers["gateway"].view();
        assert!(active.has_api_key);
        assert!(
            !serde_json::to_string(&(active, settings))
                .unwrap()
                .contains("private-")
        );
    }

    #[test]
    fn the_vendor_of_an_unnamed_provider_comes_from_its_model() {
        let provider = ProviderConfig {
            model: Some("xai/grok-4.6".into()),
            ..Default::default()
        };
        assert_eq!(provider.effective_provider_name(), ProviderName::Grok);

        let unnamed = ProviderConfig::default();
        assert_eq!(unnamed.effective_provider_name(), ProviderName::DeepSeek);
    }

    #[test]
    fn merging_and_filling_are_mirrors() {
        let overlay = ProviderConfig {
            model: Some("overlay".into()),
            base_url: Some("https://example.com".into()),
            ..Default::default()
        };
        let stored = ProviderConfig {
            model: Some("stored".into()),
            ..Default::default()
        };

        let mut merged = stored.clone();
        merged.merge_fields(&overlay);
        assert_eq!(merged.model.as_deref(), Some("overlay"));
        assert_eq!(merged.base_url.as_deref(), Some("https://example.com"));

        let mut filled = stored;
        filled.fill_missing(&overlay);
        assert_eq!(filled.model.as_deref(), Some("stored"));
        assert_eq!(filled.base_url.as_deref(), Some("https://example.com"));
    }

    #[test]
    fn model_entries_merge_by_id_and_stay_sorted() {
        let base = parse_config(
            "[provider]\nname = \"p\"\n\n[[providers.p.models]]\nid = \"b\"\ncontext_window = 1\n",
        );
        let overlay = parse_config(
            "[[providers.p.models]]\nid = \"a\"\ncontext_window = 2\n\n[[providers.p.models]]\nid = \"b\"\ncontext_window = 3\n",
        );
        let mut merged = AppConfig::default();
        merged.merge(base);
        merged.merge(overlay);
        let models: Vec<_> = merged.providers["p"]
            .models
            .iter()
            .map(|(id, metadata)| (id.as_str(), metadata.context_window))
            .collect();
        assert_eq!(models, vec![("a", Some(2)), ("b", Some(3))]);
    }

    #[test]
    fn compact_threshold_defaults_and_merges() {
        let cfg = parse_config("[provider]\nname = \"deepseek\"\n");
        assert_eq!(cfg.compact_threshold, 0.8);

        let mut base = AppConfig::default();
        let overlay = parse_config("compact_threshold = 0.5\n[provider]\nname = \"deepseek\"\n");
        base.merge(overlay);
        assert_eq!(base.compact_threshold, 0.5);
    }

    #[test]
    fn merge_keeps_max_iters_and_subagents() {
        let mut base = AppConfig::default();
        let overlay = parse_config("max_iters = 7\n[subagents]\nmax_concurrent = 2\n");
        base.merge(overlay);
        assert_eq!(base.max_iters, 7);
        assert_eq!(base.subagents.max_concurrent, 2);
        assert_eq!(
            base.subagents.max_iters,
            SubagentConfig::default().max_iters
        );
    }

    #[test]
    fn trace_keep_defaults_and_merges() {
        let cfg = parse_config("[provider]\nname = \"deepseek\"\n");
        assert_eq!(cfg.trace_keep, DEFAULT_KEEP);
        assert_eq!(cfg.trace_max_mb, DEFAULT_MAX_MB);

        let mut base = AppConfig::default();
        let overlay =
            parse_config("trace_keep = 5\ntrace_max_mb = 7\n[provider]\nname = \"deepseek\"\n");
        base.merge(overlay);
        assert_eq!(base.trace_keep, 5);
        assert_eq!(base.trace_max_mb, 7);
    }

    #[test]
    fn long_tasks_preserve_custom_budgets_and_accept_a_separate_limit() {
        let mut config = SubagentConfig::default();
        assert_eq!(config.long_budget(), DEFAULT_MAX_ITERS);
        config.max_iters = 5;
        assert_eq!(config.long_budget(), 5);
        config.merge_fields(&toml::from_str("long_max_iters = 20").unwrap());
        assert_eq!(config.long_budget(), 20);
        assert_eq!(config.max_iters, 5);
        let saved = toml::to_string(&config).unwrap();
        assert_eq!(toml::from_str::<SubagentConfig>(&saved).unwrap(), config);
    }

    #[test]
    fn merge_keeps_the_subagents_the_project_does_not_set() {
        let mut base = AppConfig::default();
        let user = parse_config("[subagents]\nenabled = false\n");
        base.merge(user);
        let project = parse_config("[subagents]\nmax_iters = 9\n");
        base.merge(project);
        assert!(!base.subagents.enabled);
        assert_eq!(base.subagents.max_iters, 9);
    }

    #[test]
    fn merge_keeps_an_mcp_entry_the_project_only_partly_overrides() {
        let mut base = AppConfig::default();
        let user = parse_config(
            "[mcps.filesystem]\ncommand = \"npx\"\nargs = [\"-y\", \"server\"]\n[mcps.filesystem.env]\nFOO = \"bar\"\n",
        );
        base.merge(user);
        let project = parse_config("[mcps.filesystem]\nargs = [\"-y\", \"server\", \"--root\"]\n");
        base.merge(project);

        let server = &base.mcps["filesystem"];
        assert_eq!(server.command, "npx");
        assert_eq!(server.args, ["-y", "server", "--root"]);
        assert_eq!(server.env["FOO"], "bar");
    }

    #[test]
    fn merge_replaces_an_mcp_entry_that_changes_transport() {
        let mut base = AppConfig::default();
        let user = parse_config("[mcps.remote]\nurl = \"https://example.com/mcp\"\n");
        base.merge(user);
        let project = parse_config("[mcps.remote]\ncommand = \"npx\"\nargs = [\"server\"]\n");
        base.merge(project);

        let server = &base.mcps["remote"];
        assert_eq!(server.command, "npx");
        assert_eq!(server.url, None);
    }

    #[test]
    fn old_kind_field_is_ignored() {
        for kind in ["responses", "chat"] {
            let cfg = parse_config(&format!(
                "[provider]\nname = \"deepseek\"\nkind = \"{kind}\"\n"
            ));
            assert!(cfg.active_provider_config().unwrap().protocol.is_none());
        }
    }

    #[tokio::test]
    async fn old_grok_config_canonicalizes_name_and_qualifies_model() {
        let (_tmp, path) = config_file("oven-old-grok");
        std::fs::write(
            &path,
            "[provider]\nname = \"grok\"\nmodel = \"xai/grok-4.6\"\nkind = \"responses\"\n",
        )
        .unwrap();
        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let active = cfg.active_provider_config().unwrap();
        assert_eq!(active.name.as_deref(), Some("xai"));
        assert_eq!(active.model.as_deref(), Some("grok-4.6"));
        assert_eq!(active.effective_model(), "xai/grok-4.6");
        assert!(active.protocol.is_none());
    }

    #[test]
    fn effective_provider_name_uses_canonical_name() {
        let cfg = provider("grok");
        assert_eq!(cfg.effective_provider_name(), ProviderName::Grok);
        assert_eq!(
            ProviderConfig::default().effective_provider_name(),
            ProviderName::DeepSeek
        );
        assert_eq!(
            ProviderConfig {
                model: Some("plain-id".into()),
                ..Default::default()
            }
            .effective_provider_name(),
            ProviderName::Custom("unknown".into())
        );
        assert_eq!(ProviderName::from("kimi"), ProviderName::Moonshot);
        assert_eq!(
            ProviderName::from("my-gateway"),
            ProviderName::Custom("my-gateway".into())
        );
    }

    #[test]
    fn local_providers_keep_model_tags_and_namespaces_without_credentials() {
        for (name, slug, port) in [("llama.cpp", "llamacpp", 8080), ("ollama", "ollama", 11434)] {
            let mut config = ProviderConfig {
                name: Some(name.into()),
                ..Default::default()
            };
            config.normalize();
            assert!(config.needs_setup());
            config.model = Some("team/qwen3.5:9b".into());
            config.normalize();
            config.normalize();
            assert_eq!(config.effective_model(), format!("{slug}/team/qwen3.5:9b"));
            assert_eq!(
                config.effective_base_url().unwrap(),
                format!("http://127.0.0.1:{port}")
            );
            assert_eq!(config.effective_api_key(), "");
            assert!(!config.needs_setup());
            assert!(!config.has_api_key());
            assert!(!config.view().needs_setup());
        }
    }

    #[test]
    fn effective_model_falls_back_to_default() {
        let cfg = ProviderConfig::default();
        assert_eq!(cfg.effective_model(), "deepseek/deepseek-v4-flash");

        let cfg = ProviderConfig {
            model: Some("deepseek-v4-flash".into()),
            name: Some("deepseek".into()),
            ..Default::default()
        };
        assert_eq!(cfg.effective_model(), "deepseek/deepseek-v4-flash");

        // A vendor with no preset falls back under its own name, not deepseek's.
        let cfg = provider("my-proxy");
        assert_eq!(cfg.effective_model(), "my-proxy/deepseek-v4-flash");
    }

    #[test]
    fn configured_credentials_win_over_env() {
        let cfg = ProviderConfig {
            base_url: Some("https://proxy.example".into()),
            api_key: Some("sk-configured".into()),
            ..Default::default()
        };
        assert_eq!(
            cfg.effective_base_url().as_deref(),
            Some("https://proxy.example")
        );
        assert_eq!(cfg.effective_api_key(), "sk-configured");
        assert!(!cfg.needs_setup());
    }

    #[test]
    fn name_presets_base_url_and_model() {
        let mut cfg = provider("moonshot");
        cfg.apply_name_presets();
        assert_eq!(cfg.base_url.as_deref(), Some("https://api.moonshot.cn/v1"));
        assert_eq!(cfg.model.as_deref(), Some("kimi-k3"));
        assert_eq!(cfg.effective_model(), "moonshot/kimi-k3");
        assert_eq!(ProviderConfig::suggested_model("grok"), Some("grok-4.6"));
        assert_eq!(provider("zhipu").effective_model(), "zhipu/glm-5.3");
        let mut grok = provider("grok");
        grok.apply_name_presets();
        assert_eq!(grok.name.as_deref(), Some("xai"));
        assert_eq!(grok.model.as_deref(), Some("grok-4.6"));
        assert_eq!(grok.effective_model(), "xai/grok-4.6");
    }

    #[tokio::test]
    async fn save_provider_at_merges_only_set_fields() {
        let (_tmp, path) = config_file("oven-save-provider");
        std::fs::write(
            &path,
            "max_retries = 9\n\n[provider]\nname = \"proxy\"\nmodel = \"old\"\n",
        )
        .unwrap();

        AppConfig::save_provider_at(
            &path,
            &ProviderConfig {
                protocol: Some(ProviderKind::Responses),
                base_url: Some("https://proxy.example".into()),
                ..provider("proxy")
            },
        )
        .await
        .unwrap();

        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let active = cfg.active_provider_config().unwrap();
        assert_eq!(cfg.max_retries, 9);
        assert_eq!(active.model.as_deref(), Some("old"));
        assert_eq!(active.protocol, Some(ProviderKind::Responses));
        assert_eq!(active.base_url.as_deref(), Some("https://proxy.example"));
        assert!(active.api_key.is_none());
        let text = std::fs::read_to_string(&path).unwrap();
        let retries_at = text.find("max_retries").expect("root max_retries");
        let table_at = text.find("[providers.proxy]").expect("[providers.proxy]");
        assert!(
            text.starts_with("active = \"proxy\"") && retries_at < table_at,
            "root keys must stay above [providers.proxy]: {text}"
        );
    }

    #[tokio::test]
    async fn save_provider_at_rewrites_legacy_provider_block() {
        let (_tmp, path) = config_file("oven-save-provider-repair");
        std::fs::write(&path, "[provider]\nname = \"deepseek\"\nmodel = \"old\"\n").unwrap();

        AppConfig::save_provider_at(&path, &provider("moonshot"))
            .await
            .unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let active = cfg.active_provider_config().unwrap();
        assert_eq!(cfg.max_retries, 2);
        assert_eq!(cfg.request_timeout_secs, 60);
        assert_eq!(active.model.as_deref(), None);
        assert_eq!(active.effective_model(), "moonshot/kimi-k3");
        assert_eq!(active.name.as_deref(), Some("moonshot"));
        assert_eq!(cfg.providers["deepseek"].model.as_deref(), Some("old"));
        assert!(text.contains("active = \"moonshot\""));
        assert!(!text.contains("[provider]\n"));
        assert!(text.find("max_retries").unwrap() < text.find("[providers.").unwrap());
    }

    #[tokio::test]
    async fn save_provider_at_writes_reasoning_effort() {
        let (_tmp, path) = config_file("oven-save-effort");
        AppConfig::save_provider_at(
            &path,
            &ProviderConfig {
                model: Some("gpt-4o".into()),
                reasoning_effort: Some(ReasoningEffort::Medium),
                ..provider("openai")
            },
        )
        .await
        .unwrap();

        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let active = cfg.active_provider_config().unwrap();
        assert_eq!(active.model.as_deref(), Some("gpt-4o"));
        assert_eq!(active.reasoning_effort, Some(ReasoningEffort::Medium));
    }

    #[tokio::test]
    async fn load_migrates_legacy_provider_into_map() {
        let (_tmp, path) = config_file("oven-hydrate-legacy");
        std::fs::write(
            &path,
            "[provider]\nname = \"deepseek\"\napi_key = \"sk-old\"\nmodel = \"deepseek-v4-flash\"\n",
        )
        .unwrap();
        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let active = cfg.active_provider_config().unwrap();
        assert_eq!(active.name.as_deref(), Some("deepseek"));
        assert_eq!(active.api_key.as_deref(), Some("sk-old"));
        let saved = cfg.providers.get("deepseek").expect("hydrated");
        assert_eq!(saved.api_key.as_deref(), Some("sk-old"));
        assert_eq!(saved.model.as_deref(), Some("deepseek-v4-flash"));
        assert_eq!(cfg.configured_providers(), vec!["deepseek"]);
        assert!(!cfg.needs_setup());
    }

    #[tokio::test]
    async fn save_second_vendor_keeps_first() {
        let (_tmp, path) = config_file("oven-save-two");
        save_connection(&path, "deepseek", "sk-ds", "deepseek-v4-flash").await;
        save_connection(&path, "xai", "xai-key", "grok-4.6").await;

        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let active = cfg.active_provider_config().unwrap();
        assert_eq!(active.name.as_deref(), Some("xai"));
        assert_eq!(active.model.as_deref(), Some("grok-4.6"));
        assert_eq!(cfg.providers["deepseek"].api_key.as_deref(), Some("sk-ds"));
        assert_eq!(cfg.providers["xai"].api_key.as_deref(), Some("xai-key"));
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("[providers.deepseek]"));
        assert!(text.contains("[providers.xai]"));
    }

    #[tokio::test]
    async fn save_model_updates_active_and_saved_model_not_api_key() {
        let (_tmp, path) = config_file("oven-save-model");
        save_connection(&path, "deepseek", "sk-ds", "deepseek-v4-flash").await;
        AppConfig::save_provider_at(
            &path,
            &ProviderConfig {
                model: Some("deepseek-chat".into()),
                reasoning_effort: Some(ReasoningEffort::High),
                ..provider("deepseek")
            },
        )
        .await
        .unwrap();

        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        let active = cfg.active_provider_config().unwrap();
        assert_eq!(active.model.as_deref(), Some("deepseek-chat"));
        assert_eq!(active.reasoning_effort, Some(ReasoningEffort::High));
        assert_eq!(active.api_key.as_deref(), Some("sk-ds"));
        assert_eq!(cfg.providers["deepseek"].api_key.as_deref(), Some("sk-ds"));
        assert_eq!(
            cfg.providers["deepseek"].model.as_deref(),
            Some("deepseek-chat")
        );
    }

    #[tokio::test]
    async fn load_selects_active_provider_from_map() {
        let (_tmp, path) = config_file("oven-hydrate-map");
        std::fs::write(
            &path,
            "[provider]\nname = \"xai\"\nmodel = \"grok-4.6\"\n\n[providers.xai]\napi_key = \"xai-key\"\n[providers.deepseek]\napi_key = \"sk-ds\"\nmodel = \"deepseek-v4-flash\"\n",
        )
        .unwrap();
        let cfg = AppConfig::load(Some(&path), None).await.unwrap();
        assert_eq!(
            cfg.active_provider_config().unwrap().api_key.as_deref(),
            Some("xai-key")
        );
        assert_eq!(cfg.providers["deepseek"].api_key.as_deref(), Some("sk-ds"));
        assert_eq!(cfg.configured_providers(), vec!["deepseek", "xai"]);
    }

    #[tokio::test]
    async fn save_at_writes_only_what_the_config_holds() {
        let tmp = tempdir::TempDir::new("oven-save-at").unwrap();
        let path = tmp.path().join("nested").join("config.toml");
        let mut config = AppConfig::empty();
        config.providers.insert(
            "myproxy".into(),
            ProviderConfig {
                api_key: Some("sk-secret".into()),
                model: Some("my-model".into()),
                ..provider("myproxy")
            },
        );
        config.active_provider.name = "myproxy".into();
        AppConfig::save_at(&path, &config).await.unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("active = \"myproxy\""), "{text}");
        assert!(text.contains("[providers.myproxy]"), "{text}");
        assert_eq!(AppConfig::load_file(&path).await.unwrap().unwrap(), config);
    }

    #[tokio::test]
    async fn save_at_leaves_no_temp_files() {
        let (tmp, path) = config_file("oven-save-atomic");
        std::fs::create_dir(&path).unwrap();
        assert!(
            matches!(AppConfig::save_at(&path, &AppConfig::empty()).await, Err(ConfigError::Write(p, _)) if p == path)
        );
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);
        std::fs::remove_dir(&path).unwrap();
        AppConfig::save_at(&path, &AppConfig::empty())
            .await
            .unwrap();
        let mut names: Vec<_> = std::fs::read_dir(tmp.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec![SAVED_CONFIG_FILE.to_string()]);
    }

    #[tokio::test]
    async fn save_at_replaces_shorter_content() {
        let (_tmp, path) = config_file("oven-save-replace");
        let stale = STALE_CONFIG_TAIL.repeat(64);
        std::fs::write(&path, &stale).unwrap();
        let config = AppConfig::empty();
        let expected = toml::to_string_pretty(&config).unwrap();
        assert!(stale.len() > expected.len());
        AppConfig::save_at(&path, &config).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
    }

    #[test]
    fn empty_config_writes_no_provider_and_no_selection() {
        let text = toml::to_string_pretty(&AppConfig::empty()).unwrap();
        assert!(!text.contains("active"), "{text}");
        assert!(!text.contains("deepseek"), "{text}");
        assert!(!text.contains("providers"), "{text}");
    }

    #[tokio::test]
    async fn unnamed_overlay_updates_only_the_selected_provider() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let overlay = ProviderConfig {
            api_key: Some("updated".into()),
            ..Default::default()
        };
        AppConfig::save_at(&path, &AppConfig::empty())
            .await
            .unwrap();
        assert!(matches!(
            AppConfig::save_provider_at(&path, &overlay).await,
            Err(ConfigError::InvalidProvider(_))
        ));
        let mut config = parse_config(
            r#"
            active = "xai"
            [providers.xai]
            api_key = "first"
            [providers.deepseek]
            api_key = "second"
        "#,
        );
        config.select_provider("deepseek").unwrap();
        assert!(config.select_provider("missing").is_err());
        config.active_provider_config_mut().unwrap().model = Some("custom".into());
        AppConfig::save_at(&path, &config).await.unwrap();
        AppConfig::save_provider_at(&path, &overlay).await.unwrap();
        let saved = AppConfig::load_file(&path).await.unwrap().unwrap();
        assert_eq!(saved.active_provider.name, "deepseek");
        assert_eq!(saved.providers["deepseek"].model.as_deref(), Some("custom"));
        assert_eq!(saved.providers["deepseek"].api_key, overlay.api_key);
        assert_eq!(saved.providers["xai"].api_key.as_deref(), Some("first"));
    }

    #[tokio::test]
    async fn malformed_provider_and_blocked_parent_are_reported_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let text = "[providers]\nxai = 42";
        std::fs::write(&path, text).unwrap();
        assert!(
            matches!(AppConfig::load_file(&path).await, Err(ConfigError::Parse(p, _)) if p == path)
        );
        let nested = path.join("config.toml");
        for result in [
            AppConfig::ensure_user_config_at(&nested).await,
            AppConfig::save_at(&nested, &AppConfig::default()).await,
        ] {
            assert!(matches!(result, Err(ConfigError::Write(p, _)) if p == nested));
        }
        assert_eq!(std::fs::read_to_string(path).unwrap(), text);
    }

    #[test]
    fn remove_provider_reselects_the_first_remaining() {
        let mut config = parse_config(
            "active = \"xai\"\n\n[providers.xai]\napi_key = \"x\"\n[providers.deepseek]\napi_key = \"d\"\n",
        );
        assert!(config.remove_provider("xai"));
        assert_eq!(config.active_provider.name, "deepseek");
        assert!(!config.providers.contains_key("xai"));
        assert!(!config.remove_provider("xai"));
    }

    #[test]
    fn remove_provider_clears_the_selection_when_it_was_the_last() {
        let mut config = parse_config("active = \"xai\"\n\n[providers.xai]\napi_key = \"x\"\n");
        assert!(config.remove_provider("grok"));
        assert!(config.providers.is_empty());
        assert!(config.active_provider.name.is_empty());
        let text = toml::to_string_pretty(&config).unwrap();
        assert!(!text.contains("active"), "{text}");
    }

    #[test]
    fn remove_model_clears_the_selected_model() {
        let mut config = parse_config(
            "active = \"p\"\n\n[providers.p]\nmodel = \"gpt-4o\"\n\n[providers.p.models.\"gpt-4o\"]\ncontext_window = 128000\n",
        );
        assert!(config.remove_model("p", "gpt-4o").is_some());
        let provider = &config.providers["p"];
        assert!(provider.model.is_none());
        assert!(provider.models.is_empty());
    }

    #[test]
    fn remove_model_keeps_an_unrelated_selection() {
        let mut config = parse_config(
            "active = \"p\"\n\n[providers.p]\nmodel = \"kept\"\n\n[providers.p.models.\"dropped\"]\n\n[providers.p.models.\"kept\"]\n",
        );
        assert_eq!(config.remove_model("p", "dropped"), Some(false));
        let provider = &config.providers["p"];
        assert_eq!(provider.model.as_deref(), Some("kept"));
        assert!(!provider.models.contains_key("dropped"));
        assert_eq!(config.remove_model("p", "dropped"), None);
        assert_eq!(config.remove_model("nope", "kept"), None);
    }

    #[test]
    fn remove_model_reports_clearing_the_selection() {
        let mut config = parse_config("active = \"p\"\n\n[providers.p]\nmodel = \"gpt-4o\"\n");
        assert_eq!(config.remove_model("p", "gpt-4o"), Some(true));
        assert!(config.providers["p"].model.is_none());
    }

    #[test]
    fn provider_toml_masks_the_api_key() {
        let provider = ProviderConfig {
            base_url: Some("https://proxy.example/v1".into()),
            api_key: Some("sk-secret".into()),
            model: Some("my-model".into()),
            ..provider("myproxy")
        };
        let text = AppConfig::provider_toml(&provider).unwrap();
        assert!(text.contains("[providers.myproxy]"), "{text}");
        assert!(text.contains("<redacted>"), "{text}");
        assert!(!text.contains("sk-secret"), "{text}");
    }
}
