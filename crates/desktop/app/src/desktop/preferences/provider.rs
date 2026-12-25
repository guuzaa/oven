use crate::desktop::{Field, Key, Panel, Session};
use gpui::{App, Entity, ScrollHandle, Window, px};
use oven_llm::{ModelId, ProviderKind, ProviderName};

#[derive(PartialEq, Eq)]
pub(in crate::desktop) enum SetupMode {
    Connect,
    AddModel,
    Manage { with_model: bool },
}

pub(in crate::desktop) struct LocalModels {
    pub kind: ProviderKind,
    pub endpoint: String,
    pub result: Result<Vec<String>, Key>,
}

pub(in crate::desktop) struct ProviderForm {
    pub discovery: Option<Entity<LocalModels>>,
    pub mode: SetupMode,
    pub preset: Option<ProviderName>,
    pub provider: Entity<Field>,
    pub key: Entity<Field>,
    pub endpoint: Entity<Field>,
    pub alternates: Vec<Entity<Field>>,
    had_alternates: bool,
    pub model: Entity<Field>,
    pub window: Entity<Field>,
    pub output: Entity<Field>,
    pub protocol: Option<ProviderKind>,
    pub configuring: bool,
    pub invalid: Option<Entity<Field>>,
    pub scroll: ScrollHandle,
}

impl ProviderForm {
    pub fn new(cx: &mut App) -> Self {
        Self {
            discovery: None,
            mode: SetupMode::Connect,
            preset: None,
            provider: Field::new(Key::Provider, false, cx),
            key: Field::new(Key::ApiCredential, true, cx),
            endpoint: Field::new(Key::Endpoint, false, cx),
            alternates: Vec::new(),
            had_alternates: false,
            model: Field::new(Key::ModelId, false, cx),
            window: Field::new(Key::Optional, false, cx),
            output: Field::new(Key::Optional, false, cx),
            protocol: None,
            configuring: false,
            invalid: None,
            scroll: ScrollHandle::new(),
        }
    }

    pub fn custom_protocol(&self) -> bool {
        matches!(self.preset, None | Some(ProviderName::Custom(_)))
    }

    pub fn local(&self) -> bool {
        self.local_kind().is_some()
    }

    pub fn local_kind(&self) -> Option<ProviderKind> {
        self.protocol
            .or_else(|| {
                self.preset
                    .as_ref()
                    .and_then(|p| ProviderKind::local_preset(p.slug()))
            })
            .filter(|kind| kind.local_url().is_some())
    }

    pub fn local_models<'a>(&self, cx: &'a App) -> Option<&'a Result<Vec<String>, Key>> {
        let models = self.discovery.as_ref()?.read(cx);
        (models.kind == self.local_kind()? && models.endpoint == self.endpoint.read(cx).text.trim())
            .then_some(&models.result)
    }

    pub fn edits_model(&self) -> bool {
        !matches!(self.mode, SetupMode::Manage { with_model: false })
    }

    pub fn manage_connection(&mut self, cx: &App) {
        self.mode = SetupMode::Manage {
            with_model: [&self.model, &self.window, &self.output]
                .iter()
                .any(|f| !f.read(cx).text.is_empty()),
        };
        self.scroll.set_offset(Default::default());
    }

    pub fn fields(&self) -> Vec<&Entity<Field>> {
        let mut fields = Vec::new();
        if self.preset.is_none() {
            fields.push(&self.provider);
        }
        if self.mode != SetupMode::AddModel && !self.local() {
            fields.push(&self.key);
        }
        if self.edits_model() {
            fields.push(&self.model);
        }
        if self.mode != SetupMode::AddModel {
            fields.push(&self.endpoint);
            fields.extend(&self.alternates);
            if self.local() {
                fields.push(&self.key);
            }
        }
        if self.edits_model() && self.custom_protocol() {
            fields.extend([&self.window, &self.output]);
        }
        fields
    }

    // Validation can add a banner and shrink the viewport. Measure after layout.
    pub fn reveal(&self, field: &Entity<Field>, w: &mut Window) {
        let field = field.clone();
        let scroll = self.scroll.clone();
        w.on_next_frame(move |w, cx| {
            if !field.read(cx).focus.is_focused(w) {
                return;
            }
            let bounds = field.read(cx).bounds();
            let viewport = scroll.bounds();
            let mut offset = scroll.offset();
            if bounds.top() < viewport.top() + px(32.) {
                offset.y += viewport.top() + px(32.) - bounds.top();
            } else if bounds.bottom() > viewport.bottom() - px(12.) {
                offset.y -= bounds.bottom() - viewport.bottom() + px(12.);
            } else {
                return;
            }
            scroll.set_offset(offset);
            w.refresh();
        });
    }

    pub fn arguments(&self, cx: &App) -> Result<String, (Key, &Entity<Field>)> {
        let name = self.provider.read(cx).text.trim();
        let model = self.model.read(cx).text.trim();
        if name.is_empty() || name.contains(['/', ':', '=']) || name.contains(char::is_whitespace) {
            return Err((Key::InvalidProvider, &self.provider));
        }
        let custom = self.custom_protocol();
        if custom && !matches!(ProviderName::from(name), ProviderName::Custom(_)) {
            return Err((Key::ReservedProvider, &self.provider));
        }
        let required = self.mode == SetupMode::Connect
            && !self.local()
            && self
                .preset
                .as_ref()
                .and_then(ProviderName::base_url)
                .is_none();
        let mut args = format!("name={name}");
        if self.mode != SetupMode::AddModel {
            self.connection_arguments(&mut args, required, cx)?;
        }
        if !self.edits_model() {
            return Ok(args);
        }
        let nested = model.contains('/')
            && (oven_models::snapshot().metadata(name, model).is_some()
                || self.local() && !model.starts_with(&format!("{name}/")));
        if ((required || self.local() || self.mode != SetupMode::Connect) && model.is_empty())
            || model.contains(char::is_whitespace)
            || !nested
                && ModelId::from(model)
                    .vendor()
                    .is_some_and(|v| !ProviderName::from(name).matches_vendor(v))
        {
            return Err((Key::InvalidModel, &self.model));
        }
        if !model.is_empty() {
            if nested {
                args.push_str(&format!(" model={name}/{model}"));
            } else {
                args.push_str(&format!(" model={model}"));
            }
        }
        if custom {
            let window = limit(&self.window.read(cx).text).map_err(|e| (e, &self.window))?;
            let output = limit(&self.output.read(cx).text).map_err(|e| (e, &self.output))?;
            if matches!((window, output), (Some(w), Some(o)) if o > w) {
                return Err((Key::InvalidLimits, &self.output));
            }
            if let Some(n) = window {
                args.push_str(&format!(" context_window={n}"));
            }
            if let Some(n) = output {
                args.push_str(&format!(" max_output_tokens={n}"));
            }
        }
        Ok(args)
    }

    fn connection_arguments(
        &self,
        args: &mut String,
        required: bool,
        cx: &App,
    ) -> Result<(), (Key, &Entity<Field>)> {
        let key = self.key.read(cx).text.trim();
        if (self.mode == SetupMode::Connect && !self.local() && key.is_empty())
            || key.contains(char::is_whitespace)
        {
            return Err((Key::InvalidCredential, &self.key));
        }
        if !key.is_empty() {
            args.push_str(&format!(" api_key={key}"));
        }
        if self.custom_protocol()
            && let Some(protocol) = self.protocol
        {
            args.push_str(&format!(" protocol={protocol}"));
        }
        let endpoint = self.endpoint.read(cx).text.trim();
        if ((required || !self.alternates.is_empty()) && endpoint.is_empty())
            || (!endpoint.is_empty() && !valid_url(endpoint))
        {
            return Err((Key::InvalidUrl, &self.endpoint));
        }
        if !endpoint.is_empty() {
            args.push_str(&format!(" base_url={endpoint}"));
        }
        let mut seen = vec![endpoint.trim_end_matches('/')];
        for field in &self.alternates {
            let url = field.read(cx).text.trim();
            if !valid_url(url) {
                return Err((Key::InvalidUrl, field));
            }
            let normalized = url.trim_end_matches('/');
            if seen.contains(&normalized) {
                return Err((Key::DuplicateUrl, field));
            }
            seen.push(normalized);
            args.push_str(&format!(" alternate_url={url}"));
        }
        if self.alternates.is_empty() && self.had_alternates {
            args.push_str(" alternate_url=-");
        }
        Ok(())
    }
}

fn valid_url(url: &str) -> bool {
    !url.contains(char::is_whitespace)
        && !url.contains('\\')
        && url::Url::parse(url).is_ok_and(|u| {
            u.has_host()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
        })
        && url
            .strip_prefix("https://")
            .or_else(|| url.strip_prefix("http://"))
            .is_some_and(|rest| !rest.is_empty() && !rest.starts_with('/'))
}

fn limit(value: &str) -> Result<Option<u32>, Key> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    value
        .parse::<u32>()
        .ok()
        .filter(|n| *n > 0)
        .map(Some)
        .ok_or(Key::InvalidLimits)
}

pub(in crate::desktop) fn configured(
    levels: &oven_app::AppLevels,
    provider: &ProviderName,
) -> bool {
    levels
        .configured_providers
        .iter()
        .any(|n| n == provider.slug())
        || !levels.provider.needs_setup()
            && levels.provider.name.as_deref() == Some(provider.slug())
}

impl Session {
    pub(in crate::desktop) fn configure(&mut self, provider: ProviderName, cx: &mut App) {
        if self.setup.configuring {
            return;
        }
        self.prepare_setup(provider, None, cx);
        self.open_panel(Panel::Setup, false);
    }

    pub(in crate::desktop) fn prepare_setup(
        &mut self,
        provider: ProviderName,
        selected: Option<&str>,
        cx: &mut App,
    ) {
        self.setup
            .prepare(provider, selected, Some(&self.frame.levels), cx);
        self.dismiss_error();
    }
}

impl ProviderForm {
    pub fn prepare(
        &mut self,
        provider: ProviderName,
        selected: Option<&str>,
        levels: Option<&oven_app::AppLevels>,
        cx: &mut App,
    ) {
        let name = provider.slug();
        self.discovery = None;
        let catalog = oven_models::snapshot();
        let connection = catalog.connection(&provider);
        let active = levels
            .map(|l| &l.provider)
            .filter(|p| p.name.as_deref() == Some(name));
        let saved = levels.is_some_and(|l| configured(l, &provider));
        self.mode = if saved {
            SetupMode::AddModel
        } else {
            SetupMode::Connect
        };
        // Don't overwrite another saved provider's endpoint or model with catalog defaults.
        let endpoint = active
            .and_then(|p| p.base_url.as_deref())
            .or_else(|| connection.endpoint.filter(|_| !saved));
        let model = selected
            .or_else(|| active.filter(|_| !saved).and_then(|p| p.model.as_deref()))
            .or_else(|| connection.model.filter(|_| !saved));
        self.alternates.clear();
        if let Some(provider) = active {
            for url in &provider.alternate_urls {
                let field = Field::new(Key::Endpoint, false, cx);
                field.update(cx, |f, cx| f.set(url.clone(), cx));
                self.alternates.push(field);
            }
        }
        self.had_alternates = !self.alternates.is_empty();
        self.invalid = None;
        self.scroll = ScrollHandle::new();
        for (field, value) in [
            (&self.provider, name),
            (&self.endpoint, endpoint.unwrap_or_default()),
            (&self.model, model.unwrap_or_default()),
            (&self.key, ""),
            (&self.window, ""),
            (&self.output, ""),
        ] {
            field.update(cx, |f, cx| f.set(value.to_owned(), cx));
        }
        self.protocol = if saved {
            active.and_then(|p| p.protocol)
        } else {
            active
                .and_then(|p| p.protocol)
                .or(connection.protocol)
                .or(Some(ProviderKind::Completions))
        };
        self.preset = (saved
            || !matches!(provider, ProviderName::Custom(_))
            || catalog.provider(name).is_some()
            || connection.endpoint.is_some())
        .then_some(provider);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validates_optional_limits_and_endpoints() {
        assert_eq!(limit(" "), Ok(None));
        assert_eq!(limit(" 128000 "), Ok(Some(128000)));
        for value in ["-1", "0", "1.1", "4294967296"] {
            assert!(limit(value).is_err());
        }
        assert!(valid_url("http://localhost:8000/v1"));
        assert!(!valid_url("https://"));
        assert!(valid_url("https://[::1]:8443/v1/"));
        for url in [
            "https://foo bar",
            "http://:80",
            "https://example:bad",
            "https:///path",
            "http://example?x=1",
            "https://example/#fragment",
        ] {
            assert!(!valid_url(url), "{url}");
        }
    }
}
