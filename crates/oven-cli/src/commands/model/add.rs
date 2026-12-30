//! `oven model add`: an onboarding walk that turns answers into one provider
//! table. Every question is also a flag, so the same code serves a script.

use std::fmt::Write as _;
use std::time::Duration;

use clap::Args as ClapArgs;
use oven_app::config::{
    AppConfig, Billing, CONNECTION_PRESETS, ModelMetadata, ProviderConfig, connection_preset,
};
use oven_app::{AppError, provider_catalog, provider_models, verify};
use oven_llm::{
    ModelInfo, ParseEffortError, ProviderKind, ProviderName, ReasoningEffort, canonical_vendor,
};

use super::{Context, MILLION, THOUSAND};
use crate::commands::prompt::{PromptError, Prompter, Stdin, choose, required_text};

/// How long the endpoint's model list and the verification request may take.
const REMOTE_TIMEOUT: Duration = Duration::from_secs(5);
const VERIFY_TIMEOUT: Duration = Duration::from_secs(15);

/// Preset vendors the walk offers, in menu order.
const CUSTOM: &str = "custom";
const DEFAULT_PROTOCOL: ProviderKind = ProviderKind::Completions;
const DEFAULT_PROTOCOL_TEXT: &str = "completions";
/// The wire protocols a provider can speak.
const PROTOCOLS: [&str; 5] = ["completions", "responses", "messages", "llamacpp", "ollama"];

#[derive(Debug, ClapArgs)]
pub(crate) struct Args {
    /// Provider slug to configure; asked when omitted
    provider: Option<String>,
    /// Endpoint URL; required for a vendor oven does not ship
    #[arg(long)]
    base_url: Option<String>,
    /// Wire protocol for a custom provider, including llamacpp and ollama
    #[arg(long)]
    protocol: Option<String>,
    /// API key to save
    #[arg(long, conflicts_with = "api_key_env")]
    api_key: Option<String>,
    /// Read the key from `OVEN_API_KEY` instead of saving it
    #[arg(long)]
    api_key_env: bool,
    /// Wire id of the model to add
    #[arg(long)]
    model: Option<String>,
    /// Context window in tokens; `200k` and `1m` are accepted
    #[arg(long)]
    context_window: Option<String>,
    /// Max output tokens; `200k` and `1m` are accepted
    #[arg(long)]
    max_output_tokens: Option<String>,
    /// Mark the model as lacking tool support
    #[arg(long)]
    no_tools: bool,
    /// Mark the model as lacking image input support
    #[arg(long)]
    no_vision: bool,
    /// Model reasoning override (default, on, none, minimal, low, medium, high, xhigh, max or tokens)
    #[arg(long)]
    reasoning_effort: Option<String>,
    /// Make the added provider active and use its model
    #[arg(long)]
    activate: bool,
    /// Skip the one-token connectivity check
    #[arg(long)]
    no_verify: bool,
    /// Write without showing the preview
    #[arg(long, short = 'y')]
    yes: bool,
}

/// A provider table ready to write, and whether writing it also selects it.
#[derive(Debug)]
struct Plan {
    /// The provider table. Its own name is the slug it is filed under.
    provider: ProviderConfig,
    id: String,
    activate: bool,
}

impl Plan {
    /// The slug the table is filed under.
    fn slug(&self) -> &str {
        self.provider.name.as_deref().unwrap_or_default()
    }
}

pub(crate) async fn run(ctx: &Context, args: &Args) -> Result<String, AppError> {
    let mut prompter = Stdin::new();
    let plan = plan(&mut prompter, ctx, args).await?;
    if !args.yes {
        prompter.say(&AppConfig::provider_toml(&plan.provider)?);
        let question = format!("write it to {}?", oven_host::display_path(ctx.user_path()?));
        if !prompter.confirm(&question, true) {
            return Ok("aborted; nothing written".into());
        }
    }
    apply(ctx, &plan).await
}

async fn plan(p: &mut dyn Prompter, ctx: &Context, args: &Args) -> Result<Plan, AppError> {
    let slug = resolve_slug(p, ctx, args)?;
    let existing = ctx.config.providers.get(&slug);
    let mut provider = existing.cloned().unwrap_or_default();
    provider.name = Some(slug.clone());
    let cloud = connection_preset(&slug);
    if existing.is_none()
        && args.base_url.is_none()
        && let Some(cloud) = cloud
    {
        provider.base_url = Some(cloud.endpoint.into());
        provider.protocol = Some(ProviderKind::Completions);
        provider.model = Some(cloud.model.into());
        let access = billing_label(&cloud.billing);
        p.say(&format!("{} · {access} · {}", cloud.name, cloud.endpoint));
    }
    let preset = !provider.is_custom_vendor();

    if provider.protocol.is_none() && args.protocol.is_none() {
        provider.protocol = ProviderKind::local_preset(&slug);
    }
    if let Some(kind) = args
        .protocol
        .as_deref()
        .and_then(ProviderConfig::parse_protocol)
        && kind.local_url().is_some()
        && !preset
    {
        provider.protocol = Some(kind);
    }
    provider.base_url = resolve_base_url(p, &provider, args, preset)?;
    provider.protocol = resolve_protocol(p, &provider, args, preset)?;
    // The key the user file holds. A key the project file holds stays there:
    // copying it into the user file would carry it out of the project.
    let saved = ctx.user_key(&slug).filter(|key| !key.is_empty());
    let user_key = if cloud.is_some() {
        connection_key(p, ctx, args, &slug, &provider)?
    } else if args.api_key.is_none()
        && !args.api_key_env
        && (provider.local_protocol().is_some()
            || existing.is_some_and(|previous| {
                previous.has_api_key() && previous.base_url == provider.base_url
            }))
    {
        saved.map(str::to_owned)
    } else {
        resolve_key(p, saved, &provider, args, preset)?
    };
    provider.api_key = if cloud.is_some() {
        user_key.clone()
    } else {
        draft_key(ctx, &slug, user_key.as_deref()).await?
    };
    let effort = args
        .reasoning_effort
        .as_deref()
        .map(parse_effort)
        .transpose()?;

    let remote = match args.model {
        Some(_) => Vec::new(),
        None => remote_ids(p, ctx, &provider).await,
    };
    let id = resolve_model(p, &provider, args, &remote)?;
    let shipped = provider_catalog(&provider)
        .into_iter()
        .find(|info| info.id == id);
    if let Some(metadata) = resolve_metadata(p, &provider, &id, args, shipped.as_ref())? {
        provider.models.insert(id.clone(), metadata);
    }

    // Selecting the provider is what makes the new model current, so it only
    // happens when asked or when nothing usable is selected already.
    let selected = ctx
        .config
        .active_provider_config()
        .is_some_and(|active| !active.needs_setup());
    let activate = args.activate || !selected;
    if activate || ctx.config.active_provider.name != slug || provider.model.as_ref() == Some(&id) {
        provider.merge_fields(&ProviderConfig {
            model: Some(id.clone()),
            reasoning_effort: effort,
            ..Default::default()
        });
    } else if let Some(effort) = effort {
        if effort == ReasoningEffort::Default {
            provider.model_efforts.remove(&id);
        } else {
            provider.model_efforts.insert(id.clone(), effort);
        }
    }
    provider.normalize();

    if !args.no_verify {
        verify_draft(p, &provider, &slug, &id).await?;
    }
    // The file that is written holds the user's own key.
    provider.api_key = user_key;
    Ok(Plan {
        id,
        provider,
        activate,
    })
}

// Discovery and verification must use the new key. The merged config still
// contains the old user key, so read the project override independently.
async fn draft_key(
    ctx: &Context,
    slug: &str,
    user_key: Option<&str>,
) -> Result<Option<String>, AppError> {
    let project = AppConfig::load_file(&ctx.project_path).await?;
    Ok(project
        .as_ref()
        .and_then(|config| config.providers.get(slug))
        .and_then(|provider| provider.api_key.as_deref())
        .or(user_key)
        .map(str::to_owned))
}

async fn verify_draft(
    p: &mut dyn Prompter,
    provider: &ProviderConfig,
    slug: &str,
    id: &str,
) -> Result<(), AppError> {
    let mut draft = provider.clone();
    draft.model = Some(id.to_string());
    draft.normalize();
    match verify(&draft, VERIFY_TIMEOUT).await {
        Ok(elapsed) => {
            p.say(&format!(
                "verified {slug}/{id} in {} ms",
                elapsed.as_millis()
            ));
            Ok(())
        }
        Err(error) => {
            p.say(&format!("verification failed: {error}"));
            if p.confirm("save anyway?", false) {
                Ok(())
            } else {
                Err(AppError::Runtime("aborted; nothing written".into()))
            }
        }
    }
}

async fn apply(ctx: &Context, plan: &Plan) -> Result<String, AppError> {
    let path = ctx.user_path()?;
    let slug = plan.slug().to_string();
    let mut config = AppConfig::load_file(path)
        .await?
        .unwrap_or_else(AppConfig::empty);
    config.providers.insert(slug.clone(), plan.provider.clone());
    if plan.activate {
        config.active_provider.name = slug.clone();
    }
    AppConfig::save_at(path, &config).await?;

    let mut text = format!(
        "saved {slug}/{} to {}",
        plan.id,
        oven_host::display_path(path)
    );
    if plan.activate {
        let _ = write!(text, "\nactive model is now {}", active_model(&config));
    } else {
        let _ = write!(text, "\nactive model unchanged: {}", active_model(&config));
    }
    if connection_preset(&slug).is_none() && ctx.project_declares(&slug).await {
        let _ = write!(
            text,
            "\nnote: {} also declares {} and takes precedence",
            oven_host::display_path(&ctx.project_path),
            slug
        );
    }
    Ok(text)
}

fn active_model(config: &AppConfig) -> String {
    config
        .active_provider_config()
        .map(ProviderConfig::effective_model)
        .unwrap_or_else(|| "(none)".to_string())
}

fn billing_label(billing: &Billing) -> &'static str {
    match billing {
        Billing::CodingPlan => "coding plan",
        Billing::Metered => "pay-as-you-go API",
    }
}

fn resolve_slug(p: &mut dyn Prompter, ctx: &Context, args: &Args) -> Result<String, AppError> {
    if let Some(raw) = &args.provider {
        return check_slug(raw);
    }
    let mut items: Vec<String> = ProviderName::known()
        .iter()
        .map(|name| name.slug().to_string())
        .collect();
    let default = items.first().cloned();
    items.extend(["llamacpp".to_owned(), "ollama".to_owned()]);
    items.extend(CONNECTION_PRESETS.iter().map(|p| p.slug.to_owned()));
    for slug in ctx.config.providers.keys() {
        if !items.contains(slug) {
            items.push(slug.clone());
        }
    }
    items.push(CUSTOM.to_string());
    let labels: Vec<_> = items
        .iter()
        .map(|slug| {
            if let Some(preset) = connection_preset(slug)
                && ctx
                    .config
                    .providers
                    .get(slug)
                    .is_none_or(|p| p.base_url.as_deref() == Some(preset.endpoint))
            {
                return format!("{slug} · {}", billing_label(&preset.billing));
            }
            slug.clone()
        })
        .collect();
    let answer = choose(p, "provider", &labels, default.as_deref(), "provider")?;
    let answer = labels
        .iter()
        .position(|s| *s == answer)
        .map_or(answer.as_str(), |index| items[index].as_str());
    if answer == CUSTOM {
        return check_slug(&required_text(p, "provider name", None, "provider")?);
    }
    check_slug(answer)
}

fn check_slug(raw: &str) -> Result<String, AppError> {
    match canonical_vendor(raw.trim()) {
        slug if slug.is_empty() => Err(AppError::Runtime("provider name is required".into())),
        slug => Ok(slug),
    }
}

fn resolve_base_url(
    p: &mut dyn Prompter,
    provider: &ProviderConfig,
    args: &Args,
    preset: bool,
) -> Result<Option<String>, AppError> {
    if let Some(url) = &args.base_url {
        return Ok(Some(check_url(url)?));
    }
    if provider.base_url.is_some() {
        return Ok(provider.base_url.clone());
    }
    if let Some(kind) = provider.local_protocol() {
        return Ok(kind.local_url().map(str::to_owned));
    }
    if preset {
        return Ok(None);
    }
    Ok(Some(check_url(&required_text(
        p,
        "base_url",
        None,
        "--base-url",
    )?)?))
}

fn check_url(raw: &str) -> Result<String, AppError> {
    let url = raw.trim();
    if url.starts_with("http://") || url.starts_with("https://") {
        return Ok(url.to_string());
    }
    Err(AppError::Runtime(format!(
        "invalid base_url '{raw}'; expected an http:// or https:// URL"
    )))
}

fn resolve_protocol(
    p: &mut dyn Prompter,
    provider: &ProviderConfig,
    args: &Args,
    preset: bool,
) -> Result<Option<ProviderKind>, AppError> {
    if let Some(raw) = &args.protocol {
        if preset {
            let name = provider.name.as_deref().unwrap_or("a known vendor");
            return Err(AppError::Runtime(format!(
                "--protocol does not apply to '{name}': a known vendor speaks its own protocol"
            )));
        }
        return Ok(Some(check_protocol(raw)?));
    }
    if let Some(kind) = provider.protocol {
        return Ok(Some(kind));
    }
    if preset {
        return Ok(None);
    }
    if !p.interactive() {
        return Ok(Some(DEFAULT_PROTOCOL));
    }
    let items: Vec<String> = PROTOCOLS.iter().map(|kind| kind.to_string()).collect();
    let answer = choose(
        p,
        "protocol",
        &items,
        Some(DEFAULT_PROTOCOL_TEXT),
        "--protocol",
    )?;
    Ok(Some(check_protocol(&answer)?))
}

fn check_protocol(raw: &str) -> Result<ProviderKind, AppError> {
    ProviderConfig::parse_protocol(raw).ok_or_else(|| {
        AppError::Runtime(format!(
            "invalid protocol '{raw}'; expected {}",
            PROTOCOLS.join(", ")
        ))
    })
}

// A plan and its metered API can be operated by the same vendor. Never reuse a
// key from another URL, the workspace or an implicit environment fallback.
fn connection_key(
    p: &mut dyn Prompter,
    ctx: &Context,
    args: &Args,
    slug: &str,
    provider: &ProviderConfig,
) -> Result<Option<String>, AppError> {
    if args.api_key_env {
        return Ok(None);
    }
    let saved = ctx
        .user_config
        .providers
        .get(slug)
        .filter(|saved| saved.base_url == provider.base_url)
        .and_then(|saved| saved.api_key.as_deref())
        .filter(|key| !key.trim().is_empty());
    let key = if let Some(key) = args.api_key.as_deref().or(saved) {
        check_key(key)
    } else {
        match p.secret("api_key for this connection") {
            Ok(Some(entered)) => check_key(&entered),
            Err(PromptError::Cancelled) => return Err(AppError::Runtime("cancelled".into())),
            _ => String::new(),
        }
    };
    if key.is_empty() {
        return Err(AppError::Runtime(format!(
            "an API key for {slug} is required (or --api-key-env)"
        )));
    }
    Ok(Some(key))
}

/// The key to save in the user file.
///
/// `saved` is the key the user file already holds and `running` the provider
/// as it will run: a key the project file holds stays there and is never
/// copied into the user one.
fn resolve_key(
    p: &mut dyn Prompter,
    saved: Option<&str>,
    running: &ProviderConfig,
    args: &Args,
    preset: bool,
) -> Result<Option<String>, AppError> {
    if args.api_key_env {
        return Ok(None);
    }
    if let Some(key) = &args.api_key {
        return Ok(Some(check_key(key)));
    }
    let prompt = if saved.is_some() {
        "api_key (empty keeps the saved key)"
    } else {
        "api_key (empty uses OVEN_API_KEY)"
    };
    match p.secret(prompt) {
        Ok(Some(entered)) if !entered.trim().is_empty() => Ok(Some(check_key(&entered))),
        Ok(_) => Ok(saved.map(str::to_string)),
        Err(PromptError::Cancelled) => Err(AppError::Runtime("cancelled".into())),
        Err(_) => {
            if saved.is_some() {
                Ok(saved.map(str::to_string))
            } else if preset && running.effective_api_key().is_empty() {
                Err(AppError::Runtime(
                    "--api-key is required for a preset vendor (or --api-key-env)".into(),
                ))
            } else {
                Ok(None)
            }
        }
    }
}

/// A key pasted with its header, or with the whitespace a copy drags along,
/// must still end up usable.
fn check_key(raw: &str) -> String {
    let key = raw.trim();
    key.strip_prefix("Bearer ").unwrap_or(key).to_string()
}

/// What the endpoint says it serves. A failure is said out loud and the walk
/// carries on with the shipped catalog, which needs no network.
async fn remote_ids(p: &mut dyn Prompter, ctx: &Context, provider: &ProviderConfig) -> Vec<String> {
    if provider.local_protocol().is_none() && !provider.has_api_key() {
        return Vec::new();
    }
    let timeout = ctx.config.request_timeout().min(REMOTE_TIMEOUT);
    match provider_models(provider, timeout).await {
        Ok(models) => models.into_iter().map(|model| model.id).collect(),
        Err(error) => {
            p.say(&format!("could not list models: {error}"));
            Vec::new()
        }
    }
}

fn resolve_model(
    p: &mut dyn Prompter,
    provider: &ProviderConfig,
    args: &Args,
    remote: &[String],
) -> Result<String, AppError> {
    if let Some(raw) = &args.model {
        return check_model(raw, provider);
    }
    let mut items = remote.to_vec();
    for info in provider_catalog(provider) {
        if !items.contains(&info.id) {
            items.push(info.id);
        }
    }
    let default = provider.model.clone().or_else(|| items.first().cloned());
    let answer = choose(p, "model id", &items, default.as_deref(), "--model")?;
    check_model(&answer, provider)
}

fn check_model(raw: &str, provider: &ProviderConfig) -> Result<String, AppError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(AppError::Runtime("model id is required".into()));
    }
    let slug = provider.name.as_deref().unwrap_or_default();
    match raw.split_once('/') {
        Some((vendor, wire)) if canonical_vendor(vendor) == slug && !wire.is_empty() => {
            Ok(wire.to_string())
        }
        Some(_) if provider.local_protocol().is_some() => Ok(raw.to_string()),
        Some((vendor, _)) => Err(AppError::Runtime(format!(
            "invalid model id '{raw}'; it names provider '{}', not '{slug}'",
            canonical_vendor(vendor)
        ))),
        None => Ok(raw.to_string()),
    }
}

/// What to declare under the model id, or `None` when a shipped model needs no
/// declaration at all. A declared entry replaces the catalog's rather than
/// merging with it, so an override of a shipped model is seeded with the whole
/// catalog entry: changing the window must not zero the output limit.
fn resolve_metadata(
    p: &mut dyn Prompter,
    provider: &ProviderConfig,
    id: &str,
    args: &Args,
    shipped: Option<&ModelInfo>,
) -> Result<Option<ModelMetadata>, AppError> {
    let mut metadata = provider.models.get(id).cloned().unwrap_or_default();
    if let Some(raw) = &args.context_window {
        metadata.context_window = Some(parse_tokens(raw)?);
    }
    if let Some(raw) = &args.max_output_tokens {
        metadata.max_output_tokens = Some(parse_tokens(raw)?);
    }
    if args.no_tools {
        metadata.supports_tools = Some(false);
    }
    if args.no_vision {
        metadata.supports_vision = Some(false);
    }

    // A model oven ships already has limits and capabilities; asking again
    // would only invite a wrong answer. A script answers nothing.
    if shipped.is_none() && p.interactive() {
        if metadata.context_window.is_none()
            && let Some(raw) = optional(p, "context_window (empty = unknown)")?
        {
            metadata.context_window = Some(parse_tokens(&raw)?);
        }
        if metadata.max_output_tokens.is_none()
            && let Some(raw) = optional(p, "max_output_tokens (empty = unknown)")?
        {
            metadata.max_output_tokens = Some(parse_tokens(&raw)?);
        }
        // Supported is the default, so only a "no" is worth writing down.
        if metadata.supports_tools.is_none() && !p.confirm("supports tools?", true) {
            metadata.supports_tools = Some(false);
        }
        if metadata.supports_vision.is_none() && !p.confirm("supports vision?", true) {
            metadata.supports_vision = Some(false);
        }
    }

    let Some(info) = shipped else {
        return Ok(Some(metadata));
    };
    let mut full = ModelMetadata::from_info(info);
    full.merge_fields(&metadata);
    Ok((full != ModelMetadata::from_info(info)).then_some(full))
}

fn optional(p: &mut dyn Prompter, prompt: &str) -> Result<Option<String>, AppError> {
    match p.text(prompt, None) {
        Ok(Some(value)) => Ok(Some(value).filter(|value| !value.is_empty())),
        Ok(None) => Ok(None),
        // No more input means no more answers, not a failure of the walk.
        Err(PromptError::Ended) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn parse_tokens(raw: &str) -> Result<u32, AppError> {
    let raw = raw.trim().to_ascii_lowercase();
    let (digits, scale) = match raw.strip_suffix('k') {
        Some(head) => (head, u64::from(THOUSAND)),
        None => match raw.strip_suffix('m') {
            Some(head) => (head, u64::from(MILLION)),
            None => (raw.as_str(), 1),
        },
    };
    digits
        .trim()
        .parse::<u64>()
        .ok()
        .and_then(|value| value.checked_mul(scale))
        .and_then(|value| u32::try_from(value).ok())
        .ok_or_else(|| {
            AppError::Runtime(format!(
                "invalid token count '{raw}'; expected a number, `200k` or `1m`"
            ))
        })
}

fn parse_effort(raw: &str) -> Result<ReasoningEffort, AppError> {
    raw.parse()
        .map_err(|err: ParseEffortError| AppError::Runtime(err.to_string()))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::commands::prompt::scripted::Scripted;

    fn context(config: &str) -> Context {
        let config: AppConfig = toml::from_str(config).unwrap();
        Context {
            user_path: Some(PathBuf::from("/tmp/does-not-exist/config.toml")),
            project_path: PathBuf::from("/tmp/does-not-exist/.oven.toml"),
            user_config: config.clone(),
            config,
        }
    }

    fn args(provider: &str) -> Args {
        Args {
            provider: Some(provider.to_string()),
            base_url: None,
            protocol: None,
            api_key: None,
            api_key_env: false,
            model: None,
            context_window: None,
            max_output_tokens: None,
            no_tools: false,
            no_vision: false,
            reasoning_effort: None,
            activate: false,
            no_verify: true,
            yes: true,
        }
    }

    #[tokio::test]
    async fn coding_plan_needs_explicit_credentials_when_the_address_changes() {
        let ctx = context(
            "[providers.zhipu-coding]\napi_key = 'saved'\nbase_url = 'https://local.example/v1'\n",
        );
        let mut args = args("zhipu-coding");
        args.model = Some("glm-5.4".into());
        let mut p = Scripted::silent();
        let unchanged = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(unchanged.provider.api_key.as_deref(), Some("saved"));
        args.base_url = Some("https://other.example/v1".into());
        let error = plan(&mut p, &ctx, &args).await.unwrap_err();
        assert!(error.to_string().contains("--api-key-env"));
        args.api_key_env = true;
        let changed = plan(&mut p, &ctx, &args).await.unwrap();
        assert!(changed.provider.api_key.is_none());
    }

    #[tokio::test]
    async fn coding_plan_uses_its_own_key_and_address_without_touching_metered_api() {
        let ctx = context(
            "active = 'zhipu'\n[providers.zhipu]\napi_key = 'api-key'\nmodel = 'glm-5.3'\n",
        );
        let mut args = args("zhipu-coding");
        args.model = Some("glm-5.4".into());
        let mut p = Scripted::new()
            .secrets(["plan-key"])
            .texts(["", ""])
            .confirms([true, false]);
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(plan.provider.api_key.as_deref(), Some("plan-key"));
        assert_eq!(
            plan.provider.base_url.as_deref(),
            Some("https://open.bigmodel.cn/api/coding/paas/v4")
        );
        assert_eq!(plan.provider.protocol, Some(ProviderKind::Completions));
        assert_eq!(plan.provider.effective_model(), "zhipu-coding/glm-5.4");
        assert!(!plan.activate);
        assert_eq!(
            ctx.config.providers["zhipu"].api_key.as_deref(),
            Some("api-key")
        );
    }

    #[tokio::test]
    async fn a_preset_vendor_only_needs_a_key_and_a_model() {
        let ctx = context("");
        let mut args = args("grok");
        args.model = Some("grok-4.6".into());
        let mut p = Scripted::new().secrets(["xai-key"]);
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(plan.slug(), "xai");
        assert_eq!(plan.provider.name.as_deref(), Some("xai"));
        assert_eq!(plan.provider.api_key.as_deref(), Some("xai-key"));
        assert_eq!(plan.provider.model.as_deref(), Some("grok-4.6"));
        assert!(plan.provider.protocol.is_none());
        assert!(plan.provider.base_url.is_none());
        assert!(plan.activate, "nothing usable is selected yet");
    }

    #[tokio::test]
    async fn a_custom_vendor_asks_for_the_endpoint_and_the_limits() {
        let ctx = context("");
        let mut args = args("my-proxy");
        args.model = Some("my-model".into());
        let mut p = Scripted::new()
            .texts(["https://proxy.example/v1", "1", "200k", "8k"])
            .secrets(["sk-gw"])
            .confirms([false, false]);
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(
            plan.provider.base_url.as_deref(),
            Some("https://proxy.example/v1")
        );
        assert_eq!(plan.provider.protocol, Some(ProviderKind::Completions));
        assert_eq!(plan.provider.model.as_deref(), Some("my-model"));
        let metadata = &plan.provider.models["my-model"];
        assert_eq!(metadata.context_window, Some(200_000));
        assert_eq!(metadata.max_output_tokens, Some(8_000));
        assert_eq!(metadata.supports_tools, Some(false));
        assert_eq!(metadata.supports_vision, Some(false));
    }

    #[tokio::test]
    async fn a_scripted_custom_vendor_defaults_to_completions() {
        let ctx = context("");
        let mut args = args("my-proxy");
        args.base_url = Some("https://proxy.example/v1".into());
        args.model = Some("my-model".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(plan.provider.protocol, Some(ProviderKind::Completions));
    }

    #[test]
    fn the_walk_picks_a_listed_model_by_number() {
        let provider = ProviderConfig {
            name: Some("my-proxy".into()),
            base_url: Some("https://proxy.example/v1".into()),
            ..Default::default()
        };
        let mut p = Scripted::new().texts(["2"]);
        let remote = vec!["my-model".to_string(), "my-model-mini".to_string()];
        let id = resolve_model(&mut p, &provider, &args("my-proxy"), &remote).unwrap();
        assert_eq!(id, "my-model-mini");
        assert!(p.said.iter().any(|line| line.contains("my-model")));
    }

    #[tokio::test]
    async fn adding_another_model_skips_the_saved_key_prompt() {
        let ctx = context(
            r#"[providers.deepseek]
api_key = "shared"
base_url = "https://proxy.example/v1"
model = "deepseek-v4-flash""#,
        );
        let mut args = args("deepseek");
        args.model = Some("deepseek-v4-pro".into());
        let mut p = Scripted::new();
        let saved = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(saved.provider.api_key.as_deref(), Some("shared"));
        args.base_url = saved.provider.base_url;
        let same_url = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(same_url.provider.api_key.as_deref(), Some("shared"));
        args.api_key = Some("replacement".into());
        let replaced = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(replaced.provider.api_key.as_deref(), Some("replacement"));
    }

    #[tokio::test]
    async fn adding_to_a_selected_provider_does_not_switch_the_model() {
        let ctx = context(
            "active = \"deepseek\"\n\n[providers.deepseek]\napi_key = \"k\"\nmodel = \"deepseek-v4-flash\"\n",
        );
        let mut args = args("deepseek");
        args.api_key_env = true;
        args.model = Some("deepseek-v4-pro".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert!(!plan.activate);
        assert_eq!(
            plan.provider.model.as_deref(),
            Some("deepseek-v4-flash"),
            "the selected model must not change"
        );
        assert!(
            plan.provider.models.is_empty(),
            "a shipped model with nothing to override is not declared: the \
             declaration would replace the catalog entry, not merge with it"
        );
    }

    #[tokio::test]
    async fn overriding_a_shipped_model_keeps_the_rest_of_its_catalog_entry() {
        let ctx = context("");
        let mut args = args("deepseek");
        args.api_key = Some("k".into());
        args.model = Some("deepseek-v4-flash".into());
        args.context_window = Some("500k".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        let metadata = &plan.provider.models["deepseek-v4-flash"];
        assert_eq!(metadata.context_window, Some(500_000));
        assert_eq!(metadata.max_output_tokens, Some(384_000));
        assert_eq!(metadata.supports_tools, Some(true));
    }

    #[tokio::test]
    async fn another_provider_keeps_its_own_default_model() {
        let ctx = context(
            "active = \"deepseek\"\n\n[providers.deepseek]\napi_key = \"k\"\nmodel = \"deepseek-v4-flash\"\n",
        );
        let mut args = args("xai");
        args.api_key = Some("xai-key".into());
        args.model = Some("grok-4.6".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert!(!plan.activate);
        assert_eq!(plan.provider.model.as_deref(), Some("grok-4.6"));
    }

    #[tokio::test]
    async fn a_script_must_pass_every_required_flag() {
        let ctx = context("");
        let mut p = Scripted::silent();
        let error = plan(&mut p, &ctx, &args("my-proxy")).await.unwrap_err();
        assert!(error.to_string().contains("--base-url"), "{error}");
    }

    #[tokio::test]
    async fn a_model_of_another_provider_is_rejected() {
        let ctx = context("");
        let mut args = args("my-proxy");
        args.base_url = Some("https://proxy.example/v1".into());
        args.model = Some("xai/grok-4.6".into());
        let mut p = Scripted::silent();
        let error = plan(&mut p, &ctx, &args).await.unwrap_err();
        assert!(
            error.to_string().contains("names provider 'xai'"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn the_added_provider_takes_over_when_nothing_usable_is_saved() {
        let ctx = context(
            "active = \"deepseek\"\n\n[providers.deepseek]\nmodel = \"deepseek-v4-flash\"\n",
        );
        if !ctx.config.needs_setup() {
            return;
        }
        let mut args = args("my-proxy");
        args.base_url = Some("https://proxy.example/v1".into());
        args.model = Some("my-model".into());
        args.api_key = Some("sk".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert!(
            plan.activate,
            "deepseek has no key, so it cannot stay active"
        );
    }

    #[test]
    fn a_bearer_prefix_is_stripped_from_the_key() {
        assert_eq!(check_key(" Bearer sk-1 "), "sk-1");
        assert_eq!(check_key("sk-2"), "sk-2");
    }

    #[test]
    fn token_suffixes_scale_and_overflow_fails() {
        assert_eq!(parse_tokens("200k").unwrap(), 200_000);
        assert_eq!(parse_tokens("1M").unwrap(), 1_000_000);
        assert_eq!(parse_tokens("8192").unwrap(), 8_192);
        assert!(parse_tokens("abc").is_err());
        assert!(parse_tokens("99999999999").is_err());
    }

    #[test]
    fn a_non_http_endpoint_is_rejected() {
        assert!(check_url("ftp://example.com").is_err());
        assert!(check_url("https://example.com/v1").is_ok());
    }

    #[tokio::test]
    async fn apply_writes_only_the_user_file() {
        let tmp = tempdir::TempDir::new("oven-add").unwrap();
        let user = tmp.path().join("config.toml");
        let ctx = Context {
            user_path: Some(user.clone()),
            project_path: tmp.path().join(".oven.toml"),
            user_config: AppConfig::empty(),
            config: AppConfig::empty(),
        };
        let plan = Plan {
            id: "my-model".into(),
            provider: ProviderConfig {
                name: Some("my-proxy".into()),
                base_url: Some("https://proxy.example/v1".into()),
                api_key: Some("sk-gw".into()),
                model: Some("my-model".into()),
                ..Default::default()
            },
            activate: true,
        };
        let text = apply(&ctx, &plan).await.unwrap();
        assert!(
            text.contains("active model is now my-proxy/my-model"),
            "{text}"
        );
        let written = AppConfig::load_file(&user).await.unwrap().unwrap();
        assert_eq!(written.active_provider.name, "my-proxy");
        assert_eq!(
            written.providers["my-proxy"].model.as_deref(),
            Some("my-model")
        );
        assert!(!tmp.path().join(".oven.toml").exists());
    }

    #[tokio::test]
    async fn a_missing_provider_names_the_argument() {
        let ctx = context("");
        let mut args = args("openai");
        args.provider = None;
        let mut p = Scripted::silent();
        let error = resolve_slug(&mut p, &ctx, &args).unwrap_err();
        assert_eq!(
            error.to_string(),
            "provider is required (stdin is not a terminal)"
        );
    }

    #[tokio::test]
    async fn a_protocol_flag_is_refused_for_a_known_vendor() {
        let ctx = context("");
        let mut args = args("grok");
        args.model = Some("grok-4.6".into());
        args.protocol = Some("responses".into());
        args.api_key = Some("sk-user".into());
        let mut p = Scripted::silent();
        let error = plan(&mut p, &ctx, &args).await.unwrap_err();
        assert!(
            error
                .to_string()
                .contains("--protocol does not apply to 'xai'"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_protocol_flag_reaches_a_custom_vendor() {
        let ctx = context("");
        let mut args = args("my-proxy");
        args.model = Some("my-model".into());
        args.base_url = Some("https://proxy.example/v1".into());
        args.protocol = Some("responses".into());
        args.api_key = Some("sk-user".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(plan.provider.protocol, Some(ProviderKind::Responses));
    }

    #[test]
    fn an_unknown_protocol_names_the_ones_that_work() {
        let error = check_protocol("chat").unwrap_err();
        assert_eq!(
            error.to_string(),
            "invalid protocol 'chat'; expected completions, responses, messages, llamacpp, ollama"
        );
    }

    #[tokio::test]
    async fn draft_uses_the_replacement_or_environment_unless_the_project_sets_a_key() {
        let tmp = tempdir::TempDir::new("oven-draft").unwrap();
        let mut ctx = context("[providers.openai]\napi_key = 'old'");
        ctx.project_path = tmp.path().join(".oven.toml");
        assert_eq!(
            draft_key(&ctx, "openai", Some("new"))
                .await
                .unwrap()
                .as_deref(),
            Some("new")
        );
        assert_eq!(draft_key(&ctx, "openai", None).await.unwrap(), None);

        std::fs::write(&ctx.project_path, "[providers.openai]\napi_key = 'old'").unwrap();
        for key in [Some("new"), None] {
            assert_eq!(
                draft_key(&ctx, "openai", key).await.unwrap().as_deref(),
                Some("old")
            );
        }
    }

    #[tokio::test]
    async fn a_project_key_stays_in_the_project_file() {
        let tmp = tempdir::TempDir::new("oven-add").unwrap();
        let user = tmp.path().join("config.toml");
        let ctx = Context {
            user_path: Some(user.clone()),
            project_path: tmp.path().join(".oven.toml"),
            user_config: AppConfig::empty(),
            config: toml::from_str("[providers.openai]\napi_key = \"sk-project\"\n").unwrap(),
        };
        let mut args = args("openai");
        args.model = Some("gpt-4".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(
            plan.provider.api_key, None,
            "the project key must not be saved"
        );

        apply(&ctx, &plan).await.unwrap();
        let written = AppConfig::load_file(&user).await.unwrap().unwrap();
        assert_eq!(written.providers["openai"].api_key, None);
    }

    #[tokio::test]
    async fn the_user_key_survives_a_project_that_declares_the_same_provider() {
        let tmp = tempdir::TempDir::new("oven-add").unwrap();
        let user = tmp.path().join("config.toml");
        let ctx = Context {
            user_path: Some(user.clone()),
            project_path: tmp.path().join(".oven.toml"),
            user_config: toml::from_str("[providers.openai]\napi_key = \"sk-user\"\n").unwrap(),
            config: toml::from_str("[providers.openai]\napi_key = \"sk-project\"\n").unwrap(),
        };
        let mut args = args("openai");
        args.model = Some("gpt-4".into());
        let mut p = Scripted::silent();
        let plan = plan(&mut p, &ctx, &args).await.unwrap();
        assert_eq!(plan.provider.api_key.as_deref(), Some("sk-user"));

        apply(&ctx, &plan).await.unwrap();
        let written = AppConfig::load_file(&user).await.unwrap().unwrap();
        assert_eq!(
            written.providers["openai"].api_key.as_deref(),
            Some("sk-user")
        );
    }
}
