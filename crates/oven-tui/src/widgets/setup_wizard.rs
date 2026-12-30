use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use oven_app::ProviderView;
use oven_app::complete;
use oven_app::config::ProviderConfig;
use oven_llm::canonical_vendor;
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::list;
use crate::core::theme;

const KEEP: &str = "keep current";

const NAME_ITEMS: [(&str, &str); 17] = [
    ("openai", "OpenAI"),
    ("deepseek", "DeepSeek"),
    ("zhipu", "Zhipu (GLM) · Pay-as-you-go API"),
    ("xai", "Grok"),
    ("minimax", "MiniMax"),
    ("custom", "Custom gateway"),
    ("llamacpp", "llama.cpp"),
    ("ollama", "Ollama"),
    ("zhipu-coding", "Zhipu (GLM) · Coding Plan"),
    ("zai-coding", "Z.AI (GLM) · Coding Plan"),
    ("bailian-coding", "Alibaba Bailian · Coding Plan"),
    ("bailian-token", "Alibaba Bailian · Token Plan"),
    ("volcengine-coding", "Volcengine Ark · Coding Plan"),
    ("zai", "Z.AI (GLM) · Pay-as-you-go API"),
    ("bailian", "Alibaba Bailian · Pay-as-you-go API"),
    ("volcengine", "Volcengine Ark · Pay-as-you-go API"),
    (KEEP, "Keep the current provider"),
];

const PROTOCOL_ITEMS: [(&str, &str); 4] = [
    ("completions", "OpenAI Chat Completions"),
    ("responses", "OpenAI Responses API"),
    ("llamacpp", "llama.cpp"),
    ("ollama", "Ollama"),
];

#[derive(Debug)]
pub(crate) enum SetupWizardAction {
    Handled,
    Submit(String),
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Name,
    CustomName,
    BaseUrl,
    Protocol,
    Model,
    ApiKey,
}

pub(crate) struct SetupWizard {
    current: ProviderView,
    configured: Vec<String>,
    draft: ProviderConfig,
    stage: Stage,
    selected: usize,
    buffer: String,
    open: bool,
}

impl SetupWizard {
    pub(crate) fn new(current: ProviderView) -> Self {
        Self::with_configured(current, Vec::new())
    }

    pub(crate) fn with_configured(current: ProviderView, configured: Vec<String>) -> Self {
        Self {
            current,
            configured,
            draft: ProviderConfig::default(),
            stage: Stage::Name,
            selected: 0,
            buffer: String::new(),
            open: false,
        }
    }

    pub(crate) fn is_open(&self) -> bool {
        self.open
    }

    pub(crate) fn set_current(&mut self, current: &ProviderView) {
        self.current.clone_from(current);
    }

    pub(crate) fn set_configured(&mut self, configured: &[String]) {
        self.configured = configured.to_vec();
    }

    pub(crate) fn open(&mut self) {
        self.open = true;
        self.draft = ProviderConfig::default();
        self.enter_stage(Stage::Name);
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.draft = ProviderConfig::default();
        self.stage = Stage::Name;
        self.selected = 0;
        self.buffer.clear();
    }

    pub(crate) fn height(&self) -> u16 {
        if !self.open {
            return 0;
        }
        match self.stage {
            Stage::Name | Stage::Protocol => list::bounded_rows(self.matches().len()),
            Stage::CustomName | Stage::BaseUrl | Stage::Model | Stage::ApiKey => 1,
        }
    }

    pub(crate) fn hint(&self) -> &'static str {
        match self.stage {
            Stage::Name if self.matches().is_empty() => "edit filter · esc close",
            Stage::Protocol if self.matches().is_empty() => "edit filter · esc back",
            Stage::Name => "enter select · ↑↓ move · esc close",
            Stage::Protocol => "enter select · ↑↓ move · esc back",
            Stage::CustomName | Stage::BaseUrl | Stage::Model => "enter continue · esc back",
            Stage::ApiKey if self.requires_new_key() && self.buffer.trim().is_empty() => {
                "enter an API key · esc back"
            }
            Stage::ApiKey => "enter save · esc back",
        }
    }

    pub(crate) fn prompt_hint(&self) -> &'static str {
        match self.stage {
            Stage::Name => "choose a provider",
            Stage::Protocol => "choose an API protocol",
            Stage::CustomName | Stage::BaseUrl | Stage::Model | Stage::ApiKey => "",
        }
    }

    /// What the composer shows at this stage: the masked key, the typed text,
    /// or the filter narrowing a list.
    pub(crate) fn prompt_value(&self) -> Option<String> {
        match self.stage {
            Stage::Name | Stage::Protocol => (!self.buffer.is_empty()).then(|| self.buffer.clone()),
            Stage::ApiKey => Some("*".repeat(self.buffer.chars().count())),
            Stage::CustomName | Stage::BaseUrl | Stage::Model => Some(self.buffer.clone()),
        }
    }

    /// Indices of the listed stage's items the typed filter selects, or the
    /// whole list while the filter is empty.
    pub(crate) fn matches(&self) -> Vec<usize> {
        complete::select(self.items().iter().map(|(id, _)| *id), &self.buffer)
    }

    pub(crate) fn draw(&self, f: &mut Frame<'_>, area: Rect) {
        if !self.open {
            return;
        }
        match self.stage {
            Stage::Name | Stage::Protocol => {
                let items = self.items();
                list::draw_choice_list(
                    f,
                    area,
                    if self.stage == Stage::Name {
                        "no matching providers"
                    } else {
                        "no matching protocols"
                    },
                    self.matches().into_iter().map(|idx| items[idx]),
                    self.selected,
                );
            }
            Stage::CustomName => Self::draw_label(f, area, "name · gateway id (e.g. my-proxy)"),
            Stage::BaseUrl => Self::draw_label(f, area, "base_url · required"),
            Stage::Model => Self::draw_label(f, area, "model · enter local model ID including tag"),
            Stage::ApiKey => {
                let label = if self.draft.local_protocol().is_some() {
                    "api_key · optional"
                } else if self.requires_new_key() {
                    "api_key · required"
                } else {
                    "api_key · empty keeps saved"
                };
                let provider = self.draft.name.as_ref().or(self.current.name.as_ref());
                let label =
                    provider.map_or_else(|| label.to_owned(), |name| format!("{label} · {name}"));
                Self::draw_label(f, area, &label);
            }
        }
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> SetupWizardAction {
        if let Some(ch) = typing_char(key) {
            self.buffer.push(ch);
        } else if key.code == KeyCode::Backspace {
            self.buffer.pop();
        } else {
            return match self.stage {
                Stage::Name => self.handle_name_key(key),
                Stage::CustomName => self.handle_text_stage(key, Stage::CustomName),
                Stage::BaseUrl => self.handle_text_stage(key, Stage::BaseUrl),
                Stage::Model => self.handle_text_stage(key, Stage::Model),
                Stage::Protocol => self.handle_protocol_key(key),
                Stage::ApiKey => self.handle_api_key(key),
            };
        }
        self.selected = 0;
        SetupWizardAction::Handled
    }

    pub(crate) fn paste(&mut self, text: &str) {
        if !matches!(
            self.stage,
            Stage::ApiKey | Stage::CustomName | Stage::BaseUrl | Stage::Model
        ) {
            return;
        }
        let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        self.buffer.push_str(&cleaned);
    }

    fn enter_stage(&mut self, stage: Stage) {
        self.stage = stage;
        self.selected = 0;
        self.buffer.clear();
        match stage {
            Stage::Name => self.selected = preselect_name(&self.current),
            Stage::Protocol | Stage::CustomName | Stage::BaseUrl | Stage::Model | Stage::ApiKey => {
            }
        }
    }

    fn handle_name_key(&mut self, key: KeyEvent) -> SetupWizardAction {
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => {
                let Some(id) = self.selected_id() else {
                    return SetupWizardAction::Handled;
                };
                self.draft = ProviderConfig::default();
                match id {
                    KEEP => {
                        self.draft.name = None;
                        self.enter_stage(Stage::ApiKey);
                    }
                    "custom" => self.enter_stage(Stage::CustomName),
                    name => {
                        self.draft.name = Some(name.to_string());
                        self.enter_connection();
                    }
                }
                SetupWizardAction::Handled
            }
            KeyCode::Esc => {
                self.close();
                SetupWizardAction::Close
            }
            _ => self.handle_list_key(key),
        }
    }

    fn enter_connection(&mut self) {
        self.enter_stage(if self.draft.local_protocol().is_some() {
            Stage::Model
        } else {
            Stage::ApiKey
        });
    }

    fn handle_text_stage(&mut self, key: KeyEvent, stage: Stage) -> SetupWizardAction {
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => {
                let value = self.buffer.trim();
                if value.is_empty() {
                    return SetupWizardAction::Handled;
                }
                match stage {
                    Stage::Model => {
                        if value.contains(char::is_whitespace) {
                            return SetupWizardAction::Handled;
                        }
                        self.draft.model = Some(value.to_owned());
                        self.enter_stage(Stage::ApiKey);
                    }
                    Stage::CustomName => {
                        self.draft.name = Some(canonical_vendor(value));
                        self.enter_stage(Stage::BaseUrl);
                    }
                    Stage::BaseUrl => {
                        self.draft.base_url = Some(value.to_string());
                        self.enter_stage(Stage::Protocol);
                    }
                    _ => {}
                }
                SetupWizardAction::Handled
            }
            KeyCode::Esc => {
                let back = match stage {
                    Stage::Model if self.draft.base_url.is_some() => Stage::Protocol,
                    Stage::BaseUrl => Stage::CustomName,
                    _ => Stage::Name,
                };
                self.enter_stage(back);
                if back == Stage::CustomName {
                    self.buffer = self.draft.name.clone().unwrap_or_default();
                }
                SetupWizardAction::Handled
            }
            _ => SetupWizardAction::Handled,
        }
    }

    /// Typing at a list stage narrows it instead of moving the cursor; `Tab`
    /// writes the highlighted item into the composer filter.
    fn handle_list_key(&mut self, key: KeyEvent) -> SetupWizardAction {
        if key.code == KeyCode::Tab
            && let Some(id) = self.selected_id()
        {
            self.buffer = id.to_string();
            self.selected = 0;
        } else {
            let rows = self.matches().len();
            list::cycle_key(key, &mut self.selected, rows);
        }
        SetupWizardAction::Handled
    }

    fn handle_protocol_key(&mut self, key: KeyEvent) -> SetupWizardAction {
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => {
                if let Some(id) = self.selected_id() {
                    self.draft.protocol = ProviderConfig::parse_protocol(id);
                    self.enter_connection();
                }
                SetupWizardAction::Handled
            }
            KeyCode::Esc => {
                self.enter_stage(Stage::BaseUrl);
                self.buffer = self.draft.base_url.clone().unwrap_or_default();
                SetupWizardAction::Handled
            }
            _ => self.handle_list_key(key),
        }
    }

    fn handle_api_key(&mut self, key: KeyEvent) -> SetupWizardAction {
        match key.code {
            KeyCode::Enter if key.modifiers.is_empty() => {
                let value = self.buffer.trim();
                if value.is_empty() && self.requires_new_key() {
                    return SetupWizardAction::Handled;
                }
                self.draft.api_key = nonempty(value);
                if let Some(line) = compose(&self.draft) {
                    self.close();
                    SetupWizardAction::Submit(line)
                } else {
                    self.close();
                    SetupWizardAction::Close
                }
            }
            KeyCode::Esc => {
                if self.draft.local_protocol().is_some() {
                    self.enter_stage(Stage::Model);
                    self.buffer = self.draft.model.take().unwrap_or_default();
                } else if self.draft.base_url.is_some() {
                    self.enter_stage(Stage::Protocol);
                    self.selected = PROTOCOL_ITEMS
                        .iter()
                        .position(|(id, _)| {
                            ProviderConfig::parse_protocol(id) == self.draft.protocol
                        })
                        .unwrap_or_default();
                } else {
                    self.enter_stage(Stage::Name);
                    self.selected = NAME_ITEMS
                        .iter()
                        .position(|(id, _)| *id == self.draft.name.as_deref().unwrap_or(KEEP))
                        .unwrap_or_default();
                }
                SetupWizardAction::Handled
            }
            _ => SetupWizardAction::Handled,
        }
    }

    fn requires_new_key(&self) -> bool {
        if self.draft.local_protocol().is_some() {
            return false;
        }
        let Some(name) = self.draft.name.as_deref() else {
            return self.current.needs_setup();
        };
        if self.current.name.as_deref() == Some(name) && self.current.has_api_key {
            return false;
        }
        !self.configured.iter().any(|s| s == name)
    }

    fn items(&self) -> &'static [(&'static str, &'static str)] {
        match self.stage {
            Stage::Name => &NAME_ITEMS,
            Stage::Protocol => &PROTOCOL_ITEMS,
            Stage::CustomName | Stage::BaseUrl | Stage::Model | Stage::ApiKey => &[],
        }
    }

    fn selected_id(&self) -> Option<&'static str> {
        let idx = *self.matches().get(self.selected)?;
        Some(self.items()[idx].0)
    }

    fn draw_label(f: &mut Frame<'_>, area: Rect, label: &str) {
        f.render_widget(
            Paragraph::new(Line::from(Span::styled(label, theme::dim()))),
            area,
        );
    }
}

fn compose(draft: &ProviderConfig) -> Option<String> {
    let mut parts = vec!["/setup".to_string()];
    if let Some(n) = &draft.name {
        parts.push(format!("name={n}"));
    }
    if let Some(u) = &draft.base_url {
        parts.push(format!("base_url={u}"));
    }
    if let Some(p) = draft.protocol {
        parts.push(format!("protocol={p}"));
    }
    if let Some(k) = &draft.api_key {
        parts.push(format!("api_key={k}"));
    }
    if let Some(model) = &draft.model {
        parts.push(format!("model={model}"));
    }
    if parts.len() == 1 {
        None
    } else {
        Some(parts.join(" "))
    }
}

fn nonempty(value: &str) -> Option<String> {
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

fn preselect_name(current: &ProviderView) -> usize {
    let Some(slug) = current
        .name
        .as_deref()
        .map(canonical_vendor)
        .filter(|s| !s.is_empty())
    else {
        return NAME_ITEMS.len() - 1;
    };
    NAME_ITEMS
        .iter()
        .position(|(id, _)| *id == slug)
        .unwrap_or(NAME_ITEMS.len() - 1)
}

fn typing_char(key: KeyEvent) -> Option<char> {
    match key.code {
        KeyCode::Char(ch)
            if !key
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SUPER) =>
        {
            Some(ch)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn open() -> SetupWizard {
        let mut w = SetupWizard::new(ProviderView::default());
        w.open();
        w
    }

    #[test]
    fn coding_plan_does_not_reuse_an_api_credential() {
        let mut w = SetupWizard::with_configured(ProviderView::default(), vec!["zhipu".into()]);
        w.open();
        type_filter(&mut w, "zhipu-coding");
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::ApiKey);
        assert!(w.requires_new_key());
        w.paste("plan-key");
        let SetupWizardAction::Submit(line) = w.handle_key(key(KeyCode::Enter)) else {
            panic!()
        };
        assert_eq!(line, "/setup name=zhipu-coding api_key=plan-key");
        let mut cfg = oven_app::parse_provider_setup(line.trim_start_matches("/setup ")).unwrap();
        cfg.apply_name_presets();
        assert_eq!(
            cfg.effective_base_url().as_deref(),
            Some("https://open.bigmodel.cn/api/coding/paas/v4")
        );
        assert_eq!(cfg.effective_model(), "zhipu-coding/glm-5.4");
    }

    #[test]
    fn enter_on_deepseek_composes_command_without_kind() {
        let mut w = SetupWizard::new(ProviderView {
            name: Some("deepseek".into()),
            ..Default::default()
        });
        w.open();
        assert!(matches!(
            w.handle_key(key(KeyCode::Enter)),
            SetupWizardAction::Handled
        ));
        assert_eq!(w.stage, Stage::ApiKey);
        for ch in "sk-secret".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        match w.handle_key(key(KeyCode::Enter)) {
            SetupWizardAction::Submit(line) => {
                assert_eq!(line, "/setup name=deepseek api_key=sk-secret");
            }
            other => panic!("expected Submit, got {other:?}"),
        }
        assert!(!w.is_open());
    }

    #[test]
    fn an_unconfigured_default_has_no_saved_key_to_keep() {
        let mut w = SetupWizard::new(ProviderView {
            name: Some("deepseek".into()),
            ..Default::default()
        });
        w.open();
        w.handle_key(key(KeyCode::Enter));
        assert!(w.requires_new_key());
        assert!(matches!(
            w.handle_key(key(KeyCode::Enter)),
            SetupWizardAction::Handled
        ));
        assert_eq!(w.stage, Stage::ApiKey);
    }

    #[test]
    fn keep_current_with_empty_key_closes() {
        let mut w = SetupWizard::new(ProviderView {
            name: Some("openai".into()),
            model: Some("openai/gpt-4o".into()),
            has_api_key: true,
            ..Default::default()
        });
        w.open();
        for _ in 0..NAME_ITEMS.len() - 1 {
            w.handle_key(key(KeyCode::Down));
        }
        w.handle_key(key(KeyCode::Enter));
        match w.handle_key(key(KeyCode::Enter)) {
            SetupWizardAction::Close => {}
            other => panic!("expected Close, got {other:?}"),
        }
        assert!(!w.is_open());
    }

    #[test]
    fn keep_current_only_sends_api_key() {
        let mut w = SetupWizard::new(ProviderView {
            name: Some("openai".into()),
            ..Default::default()
        });
        w.open();
        for _ in 0..NAME_ITEMS.len() - 1 {
            w.handle_key(key(KeyCode::Down));
        }
        w.handle_key(key(KeyCode::Enter));
        for ch in "sk-new".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        match w.handle_key(key(KeyCode::Enter)) {
            SetupWizardAction::Submit(line) => {
                assert_eq!(line, "/setup api_key=sk-new");
            }
            other => panic!("expected Submit, got {other:?}"),
        }
    }

    #[test]
    fn switching_to_configured_provider_keeps_saved_key() {
        let mut w = SetupWizard::with_configured(
            ProviderView {
                name: Some("deepseek".into()),
                ..Default::default()
            },
            vec!["deepseek".into(), "zhipu".into()],
        );
        w.open();
        w.handle_key(key(KeyCode::Down));
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::ApiKey);
        match w.handle_key(key(KeyCode::Enter)) {
            SetupWizardAction::Submit(line) => {
                assert_eq!(line, "/setup name=zhipu");
            }
            other => panic!("expected Submit, got {other:?}"),
        }
    }

    #[test]
    fn local_server_accepts_a_tagged_model_without_a_key() {
        let mut wizard = open();
        type_filter(&mut wizard, "ollama");
        wizard.handle_key(key(KeyCode::Enter));
        assert_eq!(wizard.stage, Stage::Model);
        wizard.handle_key(key(KeyCode::Enter));
        assert_eq!(wizard.stage, Stage::Model);
        wizard.paste("team/model:8b");
        wizard.handle_key(key(KeyCode::Enter));
        assert_eq!(wizard.stage, Stage::ApiKey);
        assert!(matches!(wizard.handle_key(key(KeyCode::Enter)),
            SetupWizardAction::Submit(line) if line == "/setup name=ollama model=team/model:8b"));
    }

    #[test]
    fn switching_provider_requires_api_key() {
        let mut w = SetupWizard::new(ProviderView {
            name: Some("deepseek".into()),
            has_api_key: true,
            ..Default::default()
        });
        w.open();
        w.handle_key(key(KeyCode::Down));
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::ApiKey);
        assert!(matches!(
            w.handle_key(key(KeyCode::Enter)),
            SetupWizardAction::Handled
        ));
        assert_eq!(w.stage, Stage::ApiKey);
        assert!(w.is_open());
        for ch in "sk-new".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        match w.handle_key(key(KeyCode::Enter)) {
            SetupWizardAction::Submit(line) => {
                assert_eq!(line, "/setup name=zhipu api_key=sk-new");
            }
            other => panic!("expected Submit, got {other:?}"),
        }
    }

    #[test]
    fn grok_writes_canonical_xai() {
        let mut w = SetupWizard::new(ProviderView {
            name: Some("grok".into()),
            ..Default::default()
        });
        w.open();
        assert_eq!(NAME_ITEMS[w.selected].0, "xai");
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::ApiKey);
        for ch in "xai-key".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        match w.handle_key(key(KeyCode::Enter)) {
            SetupWizardAction::Submit(line) => {
                assert_eq!(line, "/setup name=xai api_key=xai-key");
            }
            other => panic!("expected Submit, got {other:?}"),
        }
    }

    #[test]
    fn custom_asks_for_base_url_and_protocol() {
        let mut w = open();
        w.selected = NAME_ITEMS
            .iter()
            .position(|(id, _)| *id == "custom")
            .unwrap();
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::CustomName);
        for ch in "my-proxy".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::BaseUrl);
        for ch in "https://proxy.example/v1".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::Protocol);
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::ApiKey);
        for ch in "sk-gw".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        match w.handle_key(key(KeyCode::Enter)) {
            SetupWizardAction::Submit(line) => {
                assert_eq!(
                    line,
                    "/setup name=my-proxy base_url=https://proxy.example/v1 protocol=completions api_key=sk-gw"
                );
            }
            other => panic!("expected Submit, got {other:?}"),
        }
    }

    #[test]
    fn esc_on_first_stage_closes() {
        let mut w = open();
        assert!(matches!(
            w.handle_key(key(KeyCode::Esc)),
            SetupWizardAction::Close
        ));
        assert!(!w.is_open());
    }

    #[test]
    fn esc_on_api_key_returns_to_name() {
        let mut w = open();
        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::ApiKey);
        w.handle_key(key(KeyCode::Esc));
        assert_eq!(w.stage, Stage::Name);
        assert!(w.is_open());
    }

    #[test]
    fn api_key_is_masked_in_buffer_draw_state() {
        let mut w = open();
        w.enter_stage(Stage::ApiKey);
        for ch in "abcd".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(w.buffer, "abcd");
        assert_eq!(w.prompt_value().as_deref(), Some("****"));
        assert_eq!(w.prompt_hint(), "");
    }

    #[test]
    fn custom_name_and_base_url_echo_typed_text() {
        let mut w = open();
        w.enter_stage(Stage::CustomName);
        assert_eq!(w.prompt_value().as_deref(), Some(""));
        for ch in "my-proxy".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(w.prompt_value().as_deref(), Some("my-proxy"));

        w.handle_key(key(KeyCode::Enter));
        assert_eq!(w.stage, Stage::BaseUrl);
        assert_eq!(w.prompt_value().as_deref(), Some(""));
        for ch in "https://proxy.example/v1".chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
        assert_eq!(
            w.prompt_value().as_deref(),
            Some("https://proxy.example/v1")
        );
        assert_eq!(w.prompt_hint(), "");
    }

    #[test]
    fn list_stages_show_hint_not_mask() {
        let w = open();
        assert_eq!(w.prompt_hint(), "choose a provider");
        assert!(w.prompt_value().is_none());
    }

    #[test]
    fn shift_uppercase_chars_are_kept_in_api_key() {
        let mut w = open();
        w.enter_stage(Stage::ApiKey);
        for (ch, mods) in [
            ('s', KeyModifiers::NONE),
            ('k', KeyModifiers::NONE),
            ('-', KeyModifiers::NONE),
            ('6', KeyModifiers::NONE),
            ('T', KeyModifiers::SHIFT),
            ('B', KeyModifiers::SHIFT),
            ('p', KeyModifiers::NONE),
        ] {
            w.handle_key(KeyEvent::new(KeyCode::Char(ch), mods));
        }
        assert_eq!(w.buffer, "sk-6TBp");
    }

    #[test]
    fn paste_strips_whitespace_from_api_key() {
        let mut w = open();
        w.enter_stage(Stage::ApiKey);
        w.paste("sk-6TBpKsAJ\nQuU31N8 ");
        assert_eq!(w.buffer, "sk-6TBpKsAJQuU31N8");
    }

    fn provider_index(id: &str) -> usize {
        NAME_ITEMS.iter().position(|(name, _)| *name == id).unwrap()
    }

    fn type_filter(w: &mut SetupWizard, filter: &str) {
        for ch in filter.chars() {
            w.handle_key(key(KeyCode::Char(ch)));
        }
    }

    #[test]
    fn typing_narrows_the_provider_list() {
        let mut w = open();
        type_filter(&mut w, "de");
        assert_eq!(w.matches(), vec![provider_index("deepseek")]);
        assert_eq!(w.prompt_value().as_deref(), Some("de"));
    }

    #[test]
    fn backspace_widens_the_provider_filter() {
        let mut w = open();
        type_filter(&mut w, "dex");
        assert!(w.matches().is_empty());

        w.handle_key(key(KeyCode::Backspace));
        assert_eq!(w.matches(), vec![provider_index("deepseek")]);
    }

    #[test]
    fn tab_writes_the_highlighted_provider_into_the_composer() {
        let mut w = open();
        type_filter(&mut w, "zh");
        assert!(matches!(
            w.handle_key(key(KeyCode::Tab)),
            SetupWizardAction::Handled
        ));
        assert_eq!(w.prompt_value().as_deref(), Some("zhipu"));
        assert_eq!(
            w.matches(),
            vec![provider_index("zhipu"), provider_index("zhipu-coding")]
        );
    }

    #[test]
    fn enter_accepts_the_filtered_provider_and_clears_the_filter() {
        let mut w = open();
        type_filter(&mut w, "zh");
        assert!(matches!(
            w.handle_key(key(KeyCode::Enter)),
            SetupWizardAction::Handled
        ));
        assert_eq!(w.stage, Stage::ApiKey);
        assert_eq!(w.draft.name.as_deref(), Some("zhipu"));
        assert_eq!(w.prompt_value().as_deref(), Some(""));
    }

    #[test]
    fn unmatched_filter_does_not_leave_the_stage() {
        let mut w = open();
        type_filter(&mut w, "zzz");
        assert!(w.matches().is_empty());
        assert!(matches!(
            w.handle_key(key(KeyCode::Enter)),
            SetupWizardAction::Handled
        ));
        assert_eq!(w.stage, Stage::Name);
        assert!(w.is_open());
    }

    #[test]
    fn typing_narrows_the_protocol_list() {
        let mut w = open();
        w.enter_stage(Stage::Protocol);
        type_filter(&mut w, "res");
        assert_eq!(w.matches(), vec![1]);

        w.handle_key(key(KeyCode::Enter));
        assert_eq!(
            w.draft.protocol,
            ProviderConfig::parse_protocol(PROTOCOL_ITEMS[1].0)
        );
    }
}
