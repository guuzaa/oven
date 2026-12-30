//! Request-only declarations are frozen. A snapshot never owns an executor.
mod arguments;
mod search;

use super::Agent;
use crate::{StepOptions, Tool};
use oven_llm::{Message, Request, Role, Tool as Declaration};
use oven_proto::{APPLY_EDITS, PTC_TOOL};
use oven_proto::{AgentMode, ToolAccess, TurnEvent};
use search::{INVOKE, SEARCH, Search, gateways};
use serde_json::Value;
use std::{
    collections::{BTreeMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
};

fn hash(value: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    value.hash(&mut h);
    h.finish()
}
fn encoded(value: &impl serde::Serialize) -> Vec<u8> {
    serde_json::to_vec(value).expect("serializable request")
}
fn tokens(bytes: usize) -> usize {
    bytes.div_ceil(3)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum DiscoveryMode {
    #[default]
    Auto,
    Off,
    Always,
}

type Version = (String, Arc<Value>);
type Seen = Arc<Mutex<BTreeMap<String, Version>>>;

struct Entry {
    tool: Declaration,
    group: String,
    keywords: Vec<String>,
    live: Arc<dyn Tool>,
    bytes: usize,
}
impl Entry {
    fn version(&self) -> Version {
        (self.group.clone(), self.tool.input_schema.clone())
    }
    fn priority(&self, preferred: &[String]) -> u8 {
        if self.group == "builtin"
            && matches!(
                self.tool.name.as_str(),
                PTC_TOOL
                    | APPLY_EDITS
                    | "file_read"
                    | "file_write"
                    | "file_edit"
                    | "glob"
                    | "grep"
                    | "bash"
                    | "shell"
            )
        {
            0
        } else if preferred.contains(&self.tool.name) {
            1
        } else if self.live.exposure() == "inline" {
            2
        } else if self.group == "builtin" {
            3
        } else {
            4
        }
    }
}

#[derive(Clone, PartialEq)]
struct Stamp {
    version: Version,
    metadata: u64,
    bytes: usize,
}
type Registry = BTreeMap<String, Stamp>;

struct Window {
    mode: AgentMode,
    model: String,
    limits: (usize, usize),
    system: Option<String>,
    tools: Vec<Declaration>,
    tool_hash: u64,
    tool_tokens: usize,
    catalog: String,
    initial: Registry,
    seen: Seen,
}
impl Window {
    fn search(&self) -> bool {
        self.tools.iter().any(|t| t.name == SEARCH)
    }
    fn inline(&self, name: &str) -> bool {
        self.tools.iter().any(|t| t.name == name)
    }
}

#[derive(Default)]
pub(super) struct Discovery {
    number: u64,
    // Tools have immutable declarations for their registration lifetime. Every
    // registry replacement invalidates the slots, including same-name reloads.
    pub(super) active: Option<Vec<usize>>,
    stats: [[usize; 2]; 3],
    window: Option<Window>,
    last: Registry,
    index: std::sync::OnceLock<search::Index>,
    notices: Vec<(usize, String)>,
    pending: Vec<String>,
    last_len: usize,
    history: Vec<(std::sync::Weak<Message>, u64)>,
    pub(super) trace: Option<TurnEvent>,
}

impl Discovery {
    fn annotate_user(&mut self, req: &mut Request, history_len: usize) {
        let search = self.window.as_ref().is_some_and(Window::search);
        if !self.pending.is_empty()
            && let Some(index) =
                (self.last_len..history_len).find(|i| req.messages[*i].role == Role::User)
        {
            let changes = std::mem::take(&mut self.pending).join(", ");
            let hint = if search {
                " Use tool_search for current schemas."
            } else {
                ""
            };
            self.notices
                .push((index, format!("Host tool changes: {changes}.{hint}")));
        }
        self.last_len = history_len;
        for (index, note) in &self.notices {
            if *index < history_len {
                Arc::make_mut(&mut req.messages[*index])
                    .content
                    .push(oven_llm::ContentBlock::text(note.clone()));
            }
        }
    }
    // Committed messages are immutable. Rehash only new or replaced messages.
    fn history_hash(&mut self, messages: &[Arc<Message>]) -> u64 {
        self.history.truncate(messages.len());
        let mut digest = DefaultHasher::new();
        for (index, message) in messages.iter().enumerate() {
            if self
                .history
                .get(index)
                .is_none_or(|(prev, _)| prev.as_ptr() != Arc::as_ptr(message))
            {
                let item = (Arc::downgrade(message), hash(encoded(message)));
                if index == self.history.len() {
                    self.history.push(item)
                } else {
                    self.history[index] = item
                }
            }
            self.history[index].1.hash(&mut digest);
        }
        digest.finish()
    }

    pub(super) fn reset(&mut self) {
        *self = Self {
            number: self.number,
            ..Default::default()
        };
    }
}

fn measure(entries: &[Entry]) -> (Registry, [[usize; 2]; 3]) {
    let mut stats = [[0usize; 2]; 3];
    let mut registry = Registry::new();
    for e in entries {
        let row = &mut stats[if e.group.starts_with("mcp:") {
            2
        } else if e.group.starts_with("js:") {
            1
        } else {
            0
        }];
        row[0] += 1;
        row[1] += tokens(e.bytes);
        registry.insert(
            e.tool.name.clone(),
            Stamp {
                version: e.version(),
                bytes: e.bytes,
                metadata: hash((
                    &e.tool.description,
                    &e.keywords,
                    e.live.exposure(),
                    e.live.revision(),
                )),
            },
        );
    }
    (registry, stats)
}

fn directory(entries: &[Entry], tools: &[Declaration], limit: usize) -> String {
    let mut groups = BTreeMap::<_, Vec<_>>::new();
    for e in entries
        .iter()
        .filter(|e| !tools.iter().any(|t| t.name == e.tool.name))
    {
        groups
            .entry(&e.group)
            .or_default()
            .push(e.tool.name.as_str());
    }
    let mut out = "Deferred tools (tool_search by group or query, page from 1):".to_string();
    if tokens(out.len() + 32) > limit {
        return "Use tool_search".into();
    }
    for (group, mut names) in groups {
        names.sort_unstable();
        let full = format!("\n{group}: {}", names.join(", "));
        let short = format!("\n{group}: {} tools", names.len());
        let line = if tokens(out.len() + full.len() + 32) <= limit {
            full
        } else {
            short
        };
        if tokens(out.len() + line.len() + 32) > limit {
            out.push_str("\nMore groups: page tool_search");
            break;
        }
        out.push_str(&line);
    }
    out
}

// Include the JSON array delimiters and separators in the same estimate as the trace.
fn declaration_tokens(entries: &[Entry]) -> usize {
    tokens(1 + entries.iter().map(|e| e.bytes + 1).sum::<usize>())
}

fn plan(
    entries: &[Entry],
    preferred: &[String],
    budget: usize,
    cap: usize,
    changed: &[String],
    policy: DiscoveryMode,
) -> (Vec<Declaration>, String) {
    let total = declaration_tokens(entries);
    if cap < 2 || policy == DiscoveryMode::Off {
        // Without both gateways a new schema requires a fresh native declaration.
        let mut candidates: Vec<_> = entries.iter().collect();
        candidates.sort_by_key(|e| e.priority(preferred));
        return (
            candidates
                .into_iter()
                .take(cap)
                .map(|e| e.tool.clone())
                .collect(),
            String::new(),
        );
    }
    if entries.is_empty()
        || (policy == DiscoveryMode::Auto
            && entries.len() <= cap
            && total <= budget
            && changed.is_empty()
            && entries.iter().all(|e| e.live.exposure() != "deferred"))
    {
        return (
            entries.iter().map(|e| e.tool.clone()).collect(),
            String::new(),
        );
    }
    let mut candidates: Vec<_> = entries
        .iter()
        .filter(|e| e.live.exposure() != "deferred" && !changed.contains(&e.tool.name))
        .collect();
    candidates.sort_by_key(|e| e.priority(preferred));
    let mut tools = gateways().to_vec();
    let mut used = encoded(&tools).len();
    // Reserve a short directory even when inline declarations fill the window.
    let reserve = 32;
    for e in candidates {
        if (policy == DiscoveryMode::Always || total > budget || entries.len() > cap)
            && e.priority(preferred) == 4
        {
            break;
        }
        if tools.len() >= cap {
            break;
        }
        if tokens(used + e.bytes + 1) + reserve <= budget {
            tools.push(e.tool.clone());
            used += e.bytes + 1;
        }
    }
    let remaining = budget.saturating_sub(tokens(used));
    let catalog = directory(
        entries,
        &tools,
        remaining.min((budget / 4).clamp(128, 2000)),
    );
    (tools, catalog)
}

impl Agent {
    pub(super) fn visible(&self, t: &dyn Tool, options: &StepOptions) -> bool {
        (self.selection.mode() != AgentMode::Ptc || t.name() == PTC_TOOL)
            && !matches!(t.name(), SEARCH | INVOKE)
            && t.available_in(self.selection.permissions(), self.selection.ask())
            && self.selection.allows(t.name())
            && options.allows(t.name())
            && (!t.caps().plan_only || self.selection.offer_plan_tools())
            && self.selection.tool_access(t.caps().permission) != ToolAccess::Hidden
    }

    fn entries(&self, options: &StepOptions) -> Vec<Entry> {
        self.tools
            .iter()
            .filter(|t| self.visible(t.as_ref(), options))
            .map(|t| {
                let tool = Declaration {
                    name: t.name().into(),
                    description: Some(
                        t.description_in(self.selection.permissions(), self.selection.ask())
                            .into(),
                    ),
                    input_schema: t.schema(),
                };
                let bytes = self
                    .discovery
                    .last
                    .get(&tool.name)
                    .filter(|_| self.discovery.active.is_some())
                    .map_or_else(|| encoded(&tool).len(), |s| s.bytes);
                Entry {
                    tool,
                    bytes,
                    group: t.group(),
                    keywords: t.keywords().to_vec(),
                    live: t.clone(),
                }
            })
            .collect()
    }

    fn declaration_limits(&self) -> (usize, usize) {
        let router = self.router();
        let info = router.resolve_model(&self.model());
        let cap = info
            .and_then(|m| m.capabilities.max_declared_tools)
            .unwrap_or(128) as usize;
        let context = info.map_or(0, |m| m.context_window) as usize;
        let budget = if context == 0 {
            8192
        } else {
            (context / 8).clamp(512, 8192)
        };
        // A one-tool provider window also disables search/invoke gateways.
        (
            budget,
            if self.selection.mode() == AgentMode::Ptc {
                cap.min(1)
            } else {
                cap
            },
        )
    }

    // Preflight must not consume pending tool notices or freeze a discovery window.
    pub(super) fn preview_tools(
        &self,
        req: &mut Request,
        options: &StepOptions,
        visible: &[usize],
    ) {
        let (budget, cap) = self.declaration_limits();
        let (tools, catalog) = if let Some(w) = &self.discovery.window
            && self.discovery.active.as_deref() == Some(visible)
            && w.mode == self.mode()
            && w.model == self.model().as_str()
            && w.limits == (budget, cap)
            && w.system == req.system
        {
            (w.tools.clone(), w.catalog.clone())
        } else {
            plan(
                &self.entries(options),
                &options.prefer_tools,
                budget,
                cap,
                &[],
                self.discovery_mode,
            )
        };
        req.tools = tools;
        if !catalog.is_empty() {
            req.push_message(Message::user_text(catalog));
        }
    }

    fn refresh_window(
        &mut self,
        req: &Request,
        options: &StepOptions,
        visible: Vec<usize>,
    ) -> &'static str {
        let mode = self.mode();
        let model = self.model().to_string();
        let (budget, cap) = self.declaration_limits();
        if self.discovery.active.as_ref() == Some(&visible)
            && let Some(w) = &self.discovery.window
            && w.mode == mode
            && w.model == model
            && w.system == req.system
            && w.limits == (budget, cap)
            && (options.tools.is_none()
                && self
                    .selection
                    .mode_spec()
                    .is_none_or(|spec| spec.tools.is_none())
                || w.initial
                    .keys()
                    .all(|n| self.selection.allows(n) && options.allows(n)))
        {
            return "stable";
        }
        let entries = self.entries(options);
        let (registry, stats) = measure(&entries);
        let state = &mut self.discovery;
        state.active = Some(visible);
        state.stats = stats;
        let mut changed = Vec::new();
        let mut added = false;
        let mut restricted = state.window.as_ref().is_some_and(|w| {
            w.initial
                .keys()
                .any(|name| !self.selection.allows(name) || !options.allows(name))
        });
        if let Some(window) = &state.window {
            for (name, stamp) in &registry {
                let previous = match state.last.get(name) {
                    None => {
                        added = true;
                        state.pending.push(format!("added {name}"));
                        window.initial.get(name)
                    }
                    Some(old) if old != stamp => {
                        state.pending.push(format!("updated {name}"));
                        Some(old)
                    }
                    _ => continue,
                };
                if previous.is_some_and(|old| old.version != stamp.version) {
                    changed.push(name.clone());
                }
            }
            for (name, old) in &state.last {
                if registry.contains_key(name) {
                    continue;
                }
                // Removed QuickJS registrations can represent a revoked grant.
                if (old.version.0.starts_with("js:")
                    && !registry.values().any(|s| s.version.0 == old.version.0))
                    || self.tools.iter().any(|t| {
                        t.name() == name && (t.available() || !old.version.0.starts_with("mcp:"))
                    })
                {
                    restricted = true;
                } else {
                    state.pending.push(format!("unavailable {name}"))
                }
            }
        }
        let reason = match &state.window {
            None if state.number == 0 => "first",
            None => "history_reset",
            Some(w) if w.mode != mode => "mode",
            Some(w) if w.model != model || w.system != req.system => "model_or_system",
            Some(w) if w.limits != (budget, cap) => "provider_limits",
            Some(_) if restricted => "permissions",
            Some(_)
                if (cap < 2 || self.discovery_mode == DiscoveryMode::Off)
                    && registry != state.last =>
            {
                "native_registry"
            }
            Some(w) if !w.search() && (added || !changed.is_empty()) => "discovery_required",
            Some(_) if registry != state.last => "registry",
            _ => "stable",
        };
        if !matches!(reason, "stable" | "registry") {
            state.number += 1;
            if restricted || reason == "mode" {
                state.pending.clear();
                state.notices.clear();
            }
            let (tools, catalog) = plan(
                &entries,
                &options.prefer_tools,
                budget,
                cap,
                &changed,
                self.discovery_mode,
            );
            let bytes = encoded(&tools);
            state.window = Some(Window {
                mode,
                model,
                limits: (budget, cap),
                system: req.system.clone(),
                tools,
                tool_hash: hash(&bytes),
                tool_tokens: tokens(bytes.len()),
                catalog,
                initial: registry.clone(),
                seen: Default::default(),
            });
        }
        if let Some(w) = &state.window {
            w.seen
                .lock()
                .unwrap()
                .retain(|name, version| registry.get(name).is_some_and(|s| s.version == *version));
        }
        if state.last != registry {
            state.index.take();
        }
        state.last = registry;
        reason
    }

    pub(super) fn discover(
        &mut self,
        req: &mut Request,
        options: &StepOptions,
        history_len: usize,
        visible: Vec<usize>,
    ) {
        let reason = self.refresh_window(req, options, visible);
        let state = &mut self.discovery;
        let stats = state.stats;
        state.annotate_user(req, history_len);
        let w = state.window.as_ref().unwrap();
        req.tools = w.tools.clone();
        req.system = w.system.clone();
        let preferred: std::collections::BTreeSet<_> = options
            .prefer_tools
            .iter()
            .filter(|n| state.last.contains_key(*n))
            .collect();
        if !preferred.is_empty() {
            req.messages.push(Arc::new(Message::user_text(format!(
                "Preferred tools: {}",
                preferred
                    .into_iter()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(", ")
            ))))
        }
        let catalog_hash = hash(&w.catalog);
        let catalog_tokens = tokens(w.catalog.len());
        let catalog = (!w.catalog.is_empty()).then(|| Arc::new(Message::user_text(&w.catalog)));
        let tools_hash = w.tool_hash;
        let tool_tokens = w.tool_tokens;
        state.trace = Some(TurnEvent::ToolDiscovery {
            window: state.number,
            reason: reason.into(),
            system_hash: hash(&req.system),
            tools_hash,
            catalog_hash,
            history_hash: state.history_hash(&req.messages[..history_len]),
            tail_hash: hash(encoded(&&req.messages[history_len..])),
            history_messages: history_len,
            builtin: stats[0],
            js: stats[1],
            mcp: stats[2],
            declared: [req.tools.len(), tool_tokens],
            catalog_tokens,
            cache_hit_bps: None,
        });
        if let Some(catalog) = catalog {
            req.messages.insert(0, catalog)
        }
    }

    pub(super) fn resolve_discovery(
        &self,
        name: &mut String,
        input: &mut Value,
        options: &StepOptions,
    ) -> Result<Option<Arc<dyn Tool>>, String> {
        let Some(w) = &self.discovery.window else {
            return Ok(None);
        };
        let invoke = name == INVOKE;
        if invoke || name == SEARCH {
            if !w.search() {
                return Err("tool discovery unavailable".into());
            }
            if !invoke {
                if !input.is_object() {
                    return Err("expected search arguments object".into());
                }
                return Ok(Some(Arc::new(Search {
                    entries: self.entries(options),
                    index: self
                        .discovery
                        .index
                        .get_or_init(|| {
                            Arc::new(
                                self.discovery
                                    .last
                                    .keys()
                                    .map(|n| (n.clone(), Default::default()))
                                    .collect(),
                            )
                        })
                        .clone(),
                    preferred: options.prefer_tools.clone(),
                    seen: w.seen.clone(),
                    mode: w.mode,
                })));
            }
            *name = input["name"]
                .as_str()
                .ok_or("expected target name")?
                .to_owned();
            *input = input["arguments"].take();
            if matches!(name.as_str(), SEARCH | INVOKE) || !input.is_object() {
                return Err("invalid target or arguments".into());
            }
        }
        let Some(current) = self.discovery.last.get(name) else {
            if self.selection.ask()
                && self.tools.iter().any(|t| {
                    t.name() == name
                        && self.selection.tool_access(t.caps().permission) == ToolAccess::Hidden
                })
            {
                return Err(format!("{name} unavailable in Ask mode"));
            }
            if invoke || w.initial.contains_key(name) {
                return Err(format!("{name} unavailable"));
            }
            return Ok(None);
        };
        let inline = w.inline(name)
            && w.initial
                .get(name)
                .is_some_and(|s| s.version == current.version);
        if !w.search() && !inline {
            return Err(format!("{name} unavailable within provider tool limit"));
        }
        if !inline && (!invoke || w.seen.lock().unwrap().get(name) != Some(&current.version)) {
            return Err(format!(
                "Use tool_search for the current schema of {name}, then tool_invoke"
            ));
        }
        if invoke {
            arguments::validate(&current.version.1, input)?
        }
        Ok(None)
    }
}

// Dynamic declarations are an experimental control for provider comparisons only.
#[cfg(test)]
impl Agent {
    pub(super) fn replay_native(&mut self) {
        let entries = self.entries(&Default::default());
        let w = self.discovery.window.as_mut().unwrap();
        w.tools.retain(|t| t.name != INVOKE);
        if let Some(search) = w.tools.iter_mut().find(|t| t.name == SEARCH) {
            search.description=Some("Find tools by exact name, keywords or group (js:id, mcp:server). Returned tools become callable directly on the next step.".into());
        }
        for e in entries {
            if !w.inline(&e.tool.name) && w.seen.lock().unwrap().contains_key(&e.tool.name) {
                w.tools.push(e.tool)
            }
        }
        let bytes = encoded(&w.tools);
        w.tool_hash = hash(&bytes);
        w.tool_tokens = tokens(bytes.len());
    }
}

#[cfg(test)]
mod tests {
    use super::super::stub_tools::StubTool;
    use super::*;

    #[test]
    fn directory_and_declarations_share_one_budget() {
        let tools = (0..40)
            .map(|_| Arc::new(StubTool::new("test_tool", "ok")) as Arc<dyn Tool>)
            .collect();
        let agent = Agent::new(oven_llm::Router::new(), tools);
        let mut entries = agent.entries(&Default::default());
        for (i, entry) in entries.iter_mut().enumerate() {
            entry.tool.name = format!("test_tool_{i}");
            entry.bytes = encoded(&entry.tool).len();
        }
        for budget in [512, 513, 640, 800, 1024, 1500] {
            let (tools, catalog) = plan(&entries, &[], budget, 128, &[], DiscoveryMode::Always);
            let used = tokens(encoded(&tools).len()) + tokens(catalog.len());
            assert!(used <= budget, "{used} > {budget}");
            assert!(catalog.contains("tool_search"));
        }
    }

    #[test]
    fn exact_budget_and_count_boundaries() {
        let tools = ["file_read", "grep", "bash"]
            .map(|name| Arc::new(StubTool::new(name, "OK")) as Arc<dyn Tool>);
        let agent = Agent::new(oven_llm::Router::new(), tools.into());
        let entries = agent.entries(&Default::default());
        let cost = declaration_tokens(&entries);
        let names = |budget, cap, mode| {
            let (tools, directory) = plan(&entries, &[], budget, cap, &[], mode);
            assert!(tools.len() <= cap);
            assert_eq!(
                directory.is_empty(),
                !tools.iter().any(|t| t.name == SEARCH)
            );
            tools.into_iter().map(|t| t.name).collect::<Vec<_>>()
        };
        let full = ["file_read", "grep", "bash"];
        assert_eq!(names(cost, 3, DiscoveryMode::Auto), full);
        assert_eq!(names(cost + 1, 3, DiscoveryMode::Auto), full);
        assert_eq!(names(cost - 1, 3, DiscoveryMode::Auto), [SEARCH, INVOKE]);
        for mode in [
            DiscoveryMode::Auto,
            DiscoveryMode::Always,
            DiscoveryMode::Off,
        ] {
            assert!(names(8192, 0, mode).is_empty());
            assert_eq!(names(8192, 1, mode), ["file_read"]);
        }
        assert_eq!(names(8192, 2, DiscoveryMode::Auto), [SEARCH, INVOKE]);
        assert_eq!(names(8192, 2, DiscoveryMode::Always), [SEARCH, INVOKE]);
        assert_eq!(names(8192, 2, DiscoveryMode::Off), ["file_read", "grep"]);
        assert_eq!(names(cost - 1, 3, DiscoveryMode::Off), full);
        assert_eq!(
            names(8192, 3, DiscoveryMode::Always),
            [SEARCH, INVOKE, "file_read"]
        );
        assert_eq!(
            plan(&entries[..2], &[], 8192, 2, &[], DiscoveryMode::Auto)
                .0
                .len(),
            2
        );
    }
}
