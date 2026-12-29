//! The runtime owns the registry. Changes are published only at turn boundaries.
mod adapters;
mod host;
mod storage;
use super::Runtime;
use futures::FutureExt;
pub(super) use host::Active;
use oven_errors::{Code, Report};
use oven_plugin::{Registration, Runtime as PluginRuntime};
use oven_proto::{AppEventKind, Input, PluginInfo, QueuedInput, TurnId};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
};

pub(super) fn disable_id(input: &Input) -> Option<&str> {
    let Input::Slash { name, args } = input else {
        return None;
    };
    let mut words = args.split_whitespace();
    if name == "plugins" && words.next() == Some("disable") {
        return words.next();
    }
    None
}

#[derive(Default)]
struct Candidate {
    info: PluginInfo,
    source: String,
    handle: Option<Arc<Active>>,
}

pub(super) struct Plugins {
    backend: Arc<dyn PluginRuntime>,
    home: Option<PathBuf>,
    root: PathBuf,
    entries: BTreeMap<String, Candidate>,
    generation: u64,
    saved: Option<(PathBuf, BTreeMap<String, String>)>,
    pending: BTreeMap<String, Candidate>,
    diagnostics: Option<String>,
}

impl Plugins {
    pub(super) fn new(root: &Path, config: Option<&Path>, backend: Arc<dyn PluginRuntime>) -> Self {
        let home = config
            .and_then(Path::parent)
            .filter(|_| {
                oven_host::environment::var("OVEN_NO_PLUGINS")
                    .ok()
                    .is_none()
            })
            .map(Path::to_owned);
        Self {
            home,
            root: root.to_owned(),
            backend,
            entries: Default::default(),
            generation: 0,
            saved: None,
            pending: Default::default(),
            diagnostics: None,
        }
    }

    fn discover(
        backend: &dyn PluginRuntime,
        home: &Path,
        root: &Path,
    ) -> (BTreeMap<String, Candidate>, Vec<String>) {
        let mut entries = BTreeMap::<String, Candidate>::new();
        let mut errors = Vec::new();
        for dir in [home.join("plugins"), root.join(".oven/plugins")] {
            let files = match dir.read_dir() {
                Ok(files) => files,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => {
                    errors.push(e.to_string());
                    continue;
                }
            };
            for file in files.flatten() {
                let path = file.path();
                if path.is_symlink() || !backend.supports(&path) {
                    continue;
                }
                let mut candidate = match Candidate::read(backend, &path) {
                    Ok(candidate) => candidate,
                    Err(e) => {
                        errors.push(format!("{}: {e}", oven_host::display_path(&path)));
                        continue;
                    }
                };
                // Never execute a disabled plugin just to populate its list entry.
                candidate.info.description =
                    std::fs::read_to_string(candidate.description_path(home)).unwrap_or_default();
                let id = candidate.info.id.clone();
                match entries.get_mut(&id) {
                    Some(first) if first.info.origin != candidate.info.origin => {
                        first.info.error = Some(format!("duplicate plugin ID: {id}"));
                    }
                    Some(_) => {}
                    None => {
                        entries.insert(id, candidate);
                    }
                }
            }
        }
        (entries, errors)
    }
}

fn collect_command_metadata(
    r: &Registration,
    subcommands: &mut Vec<(String, String)>,
    panels: &mut Vec<(String, String)>,
) -> Result<(), String> {
    if let Some(title) = &r.panel {
        let title = title.trim();
        if r.kind != "command"
            || title.is_empty()
            || title.chars().count() > 48
            || title.contains(char::is_control)
        {
            return Err(format!("invalid workbench panel for /{}", r.name));
        }
        panels.push((r.name.clone(), title.to_owned()));
    }

    let mut children = std::collections::HashSet::new();
    for (name, hint) in &r.subcommands {
        if r.kind != "command" || !oven_plugin::valid_name(name) || !children.insert(name) {
            return Err(format!(
                "invalid or duplicate subcommand /{} {name}",
                r.name
            ));
        }
        subcommands.push((format!("{} {name}", r.name), hint.clone()));
    }
    Ok(())
}

impl Candidate {
    fn toggle_command(&self) -> String {
        if self.handle.is_some() {
            format!("disable {}", self.info.id)
        } else {
            format!("enable {} {}", self.info.id, &self.info.digest[..12])
        }
    }

    fn deactivate(&mut self) {
        if let Some(h) = self.handle.take() {
            h.disable()
        }
        self.info.commands.clear();
        self.info.panels.clear();
        self.info.subcommands.clear();
        self.info.tools.clear();
        self.info.hooks.clear();
        self.info.generation = None;
    }

    fn read(backend: &dyn PluginRuntime, path: &Path) -> Result<Self, String> {
        let path = path.canonicalize().map_err(|e| e.to_string())?;
        let (manifest, source) = backend.snapshot(&path)?;
        let origin = path.to_str().ok_or("invalid plugin path")?.to_owned();
        if !oven_plugin::valid_name(backend.id()) || !oven_plugin::valid_name(&manifest.id) {
            return Err("invalid runtime or plugin name".into());
        }
        let mut hasher = Sha256::new();
        hasher.update([0]);
        hasher.update(backend.id());
        hasher.update([0]);
        let digest = format!(
            "{:x}",
            hasher
                .chain_update(origin.as_bytes())
                .chain_update([0])
                .chain_update(source.as_bytes())
                .finalize()
        );
        Ok(Self {
            info: PluginInfo {
                origin,
                digest,
                id: manifest.id,
                capabilities: manifest.capabilities.into_iter().collect(),
                ..PluginInfo::default()
            },
            source,
            handle: None,
        })
    }
    fn description_path(&self, home: &Path) -> PathBuf {
        home.join("plugin-descriptions").join(&self.info.digest)
    }
    fn grant(&self, home: &Path) -> PathBuf {
        home.join("plugin-grants").join(&self.info.digest)
    }
    fn summary(&self) -> String {
        let status = self
            .info
            .error
            .as_deref()
            .unwrap_or(if self.handle.is_some() {
                "enabled"
            } else {
                "disabled"
            });
        format!(
            "{} [{}] {}\n{}\nTools: {}  Hooks: {}",
            self.info.id,
            status,
            self.info.capabilities.join(", "),
            oven_host::display_path(&self.info.origin),
            self.info.tools.join(", "),
            self.info.hooks.join(", ")
        )
    }
}

impl Runtime {
    pub(super) fn retire_stopped_plugins(&mut self) {
        let mut stopped = Vec::new();
        for (id, candidate) in &mut self.plugins.entries {
            if candidate.handle.as_ref().is_some_and(|h| h.stopped()) {
                candidate.deactivate();
                candidate.info.error = Some("worker stopped".into());
                stopped.push(id.clone());
            }
        }
        if stopped.is_empty() {
            return;
        }
        self.publish_plugins();
        self.shared.state.send_modify(|state| {
            for id in &stopped {
                Arc::make_mut(&mut state.plugin_status).remove(id);
            }
            state.plugin_notice = Some(Arc::new(format!(
                "Plugin stopped: {}. To review and re-enable, run /plugins inspect {}.",
                stopped.join(", "),
                stopped[0]
            )));
        });
    }

    fn publish_plugins(&mut self) {
        self.agent.set_extension_tools(self.plugins.tools(None));
        *self
            .shared
            .plugin_switches
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self
            .plugins
            .entries
            .values()
            .filter_map(|p| p.handle.as_ref().map(Arc::downgrade))
            .collect();
        let plugins = Arc::new(
            self.plugins
                .entries
                .values()
                .map(|c| c.info.clone())
                .collect(),
        );
        self.shared.state.send_modify(|s| s.plugins = plugins);
    }

    // Hide exact copies of enabled commands, but keep edited copies visible.
    fn skip_bundled_copies(&self, entries: &mut BTreeMap<String, Candidate>) {
        if self.plugins.backend.id() == "js" {
            let state = self.shared.state.borrow();
            entries.retain(|id, candidate| {
                candidate.info.error.is_some()
                    || !state.has_bundled_command(id)
                    || oven_js::command_source(id) != Some(candidate.source.as_str())
            });
        }
    }

    pub(super) async fn load_plugins(&mut self) {
        if self.control.selection().permissions().guard_context() {
            return;
        }
        self.plugins.saved = None;
        let Some(home) = self.plugins.home.clone() else {
            return;
        };
        let root = self.plugins.root.clone();
        if self.plugins.entries.is_empty()
            && self.plugins.diagnostics.is_none()
            && !home.join("plugins").exists()
            && !root.join(".oven/plugins").exists()
        {
            return;
        }
        // drive() accepts controller commands while discovery runs. Mark
        // the session before that await, not after activation has happened.
        self.control.approvals.legacy_context = true;
        let config = home.clone();
        let backend = self.plugins.backend.clone();
        let result = self
            .control
            .drive(tokio::task::spawn_blocking(move || {
                Plugins::discover(backend.as_ref(), &config, &root)
            }))
            .await;
        let (mut entries, errors) = match result {
            Ok(r) => r,
            Err(e) => {
                self.emit_error(crate::errors::report(&e, Code::RequestFailed));
                return;
            }
        };
        self.plugins.diagnostics = (!errors.is_empty()).then(|| errors.join("\n"));
        self.shared.state.send_modify(|s| {
            s.plugin_review = None;
            s.plugin_notice = None;
        });
        self.plugins.pending.clear();
        self.skip_bundled_copies(&mut entries);
        self.plugins.entries = entries;
        let ids: Vec<_> = self
            .plugins
            .entries
            .iter()
            .filter(|(_, p)| p.info.error.is_none() && p.grant(&home).is_file())
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            if let Err(error) = self.activate(&id, false).await {
                self.plugins.entries.get_mut(&id).unwrap().info.error = Some(error.clone());
                self.emit_error(Report::new(Code::RequestFailed, error));
            }
        }
        self.publish_plugins();
        if self.plugins.diagnostics.is_some()
            || self
                .plugins
                .entries
                .values()
                .any(|p| p.info.error.is_some())
        {
            self.shared.state.send_modify(|s| {
                s.plugin_notice = Some(Arc::new(
                    "Some plugins could not load. See /plugins for details.".into(),
                ))
            });
        }
    }

    fn check_tool_name(&self, name: &str) -> Result<(), String> {
        if matches!(name, "tool_search" | "tool_invoke")
            || self.agent.builtin_names().any(|n| n == name)
            || self
                .plugins
                .entries
                .values()
                .any(|entry| entry.info.tools.iter().any(|n| n == name))
        {
            return Err(format!("duplicate tool {name}"));
        }
        Ok(())
    }

    fn reserved_command_names(&self) -> std::collections::HashSet<String> {
        let mut names = self
            .shared
            .slash
            .commands()
            .into_iter()
            .map(|(name, _)| name)
            .collect::<std::collections::HashSet<_>>();
        names.extend(
            [
                "plugins",
                "mode",
                "preview",
                "attach",
                "detach",
                "paste-image",
            ]
            .map(String::from),
        );
        names.extend(
            self.plugins
                .entries
                .values()
                .flat_map(|p| p.info.commands.iter().map(|(n, _)| n.clone())),
        );
        names.extend(
            self.shared
                .state
                .borrow()
                .bundled_commands
                .iter()
                .map(|(name, _)| name.clone()),
        );
        names
    }

    async fn activate(&mut self, id: &str, save: bool) -> Result<(), String> {
        if self.shared.state.borrow().has_bundled_command(id) {
            return Err(format!(
                "Plugin ID {id} is reserved by the bundled /{id} command"
            ));
        }
        let p = self.plugins.entries.get(id).ok_or("unknown plugin")?;
        if p.info
            .error
            .as_ref()
            .is_some_and(|e| e.starts_with("duplicate plugin ID"))
        {
            return Err("duplicate plugin ID".into());
        }
        if p.handle.is_some() {
            return Ok(());
        }
        let state = self.shared.state.clone();
        let load = self.plugins.backend.load(
            p.source.clone(),
            Box::new(move |text| state.send_modify(|s| s.plugin_notice = Some(Arc::new(text)))),
        );
        let handle = self
            .control
            .drive(std::panic::AssertUnwindSafe(load).catch_unwind())
            .await
            .map_err(|_| format!("plugin {id} panicked during initialization"))??;
        if handle.manifest().id != p.info.id
            || !handle
                .manifest()
                .capabilities
                .iter()
                .eq(&p.info.capabilities)
        {
            return Err("plugin manifest changed during activation".into());
        }
        let handle = Active::new(
            handle,
            &self.shared,
            self.plugins.home.as_deref().ok_or("plugins disabled")?,
            &self.plugins.root,
            &p.info.origin,
            self.plugins.backend.id(),
        );
        let mut names = self.reserved_command_names();
        let mut commands = vec![];
        let mut subcommands = vec![];
        let mut panels = vec![];
        let mut tools = vec![];
        let mut seen = std::collections::HashSet::new();
        for r in handle.registrations() {
            let cap = match r.kind.as_str() {
                "command" | "prompt" | "tool" => r.kind.as_str(),
                "hook" if oven_plugin::HOOKS.contains(&r.name.as_str()) => r.name.as_str(),
                _ => return Err(format!("unknown registration {}", r.kind)),
            };
            if !handle.manifest().capabilities.contains(cap)
                || !oven_plugin::valid_name(&r.name)
                || (r.command_only
                    && (r.kind != "tool" || !handle.manifest().capabilities.contains("command")))
                || !seen.insert((&r.kind, &r.name))
            {
                return Err(format!("invalid registration {} {}", r.kind, r.name));
            }
            match r.kind.as_str() {
                "command" | "prompt" => {
                    if !names.insert(r.name.clone()) {
                        return Err(format!("command already registered: /{}", r.name));
                    }
                    collect_command_metadata(r, &mut subcommands, &mut panels)?;
                    commands.push((r.name.clone(), r.description.clone()));
                }
                "tool" => {
                    if r.parameters["type"] != "object" {
                        return Err(format!("{} requires an object schema", r.name));
                    }
                    self.check_tool_name(&r.name)?;
                    tools.push(r.name.clone())
                }
                _ => {}
            }
        }
        if handle
            .registrations()
            .iter()
            .any(|r| r.name == "session_start" && r.kind == "hook")
        {
            self.control
                .drive(handle.call("session_start", json!({}), Value::Null, None))
                .await?;
        }
        if save {
            let grant = p.grant(self.plugins.home.as_ref().ok_or("plugins disabled")?);
            tokio::fs::create_dir_all(grant.parent().unwrap())
                .await
                .map_err(|e| e.to_string())?;
            tokio::fs::write(grant, b"approved\n")
                .await
                .map_err(|e| e.to_string())?;
        }
        self.plugins.generation += 1;
        let p = self.plugins.entries.get_mut(id).unwrap();
        p.info.generation = Some(self.plugins.generation);
        p.info.description = commands
            .iter()
            .filter(|(_, text)| !text.trim().is_empty())
            .min_by_key(|(name, _)| name != id)
            .map(|(_, text)| text.clone())
            .unwrap_or_default();
        p.info.commands = commands;
        p.info.panels = panels;
        p.info.subcommands = subcommands;
        p.info.tools = tools;
        p.info.hooks = handle
            .registrations()
            .iter()
            .filter(|r| r.kind == "hook")
            .map(|r| r.name.clone())
            .collect();
        p.info.error = None;
        p.handle = Some(handle);
        Ok(())
    }

    pub(super) async fn manage_plugins(&mut self, args: &str) {
        self.control.approvals.legacy_context = true;
        if args.trim() == "reload" {
            self.reload_plugins().await;
            return;
        }
        if args.trim() == "close" {
            self.shared.state.send_modify(|s| s.plugin_review = None);
            self.shared.notify("Closed plugins".into());
            return;
        }
        match self.plugin_action(args).await {
            Ok(message) => {
                let mut words = args.split_whitespace();
                let action = words.next().unwrap_or("list");
                let button = if action == "inspect" {
                    words
                        .next()
                        .and_then(|id| {
                            self.plugins
                                .pending
                                .get(id)
                                .or_else(|| self.plugins.entries.get(id))
                        })
                        .map(Candidate::toggle_command)
                } else {
                    None
                };
                let show = matches!(action, "list" | "inspect" | "storage");
                self.shared.state.send_modify(|s| {
                    s.plugin_review = show.then(|| {
                        Arc::new(oven_proto::PluginReview {
                            display_only: action == "storage",
                            text: message.clone(),
                            action: button,
                        })
                    })
                });
                self.shared.notify(message)
            }
            Err(e) => self.emit_error(Report::new(Code::RequestFailed, e)),
        }
    }

    async fn reload_plugins(&mut self) {
        let Some(home) = self.plugins.home.clone() else {
            self.emit_error(Report::new(Code::RequestFailed, "plugins disabled"));
            return;
        };
        let grants: Vec<_> = self
            .plugins
            .entries
            .iter()
            .filter(|(_, p)| p.handle.is_some())
            .map(|(id, p)| (id.clone(), p.grant(&home)))
            .collect();
        let root = self.plugins.root.clone();
        let backend = self.plugins.backend.clone();
        let result = self
            .control
            .drive(tokio::task::spawn_blocking(move || {
                let (next, errors) = Plugins::discover(backend.as_ref(), &home, &root);
                let revoked: Vec<_> = grants
                    .into_iter()
                    .filter_map(|(id, path)| (!path.is_file()).then_some(id))
                    .collect();
                (next, errors, revoked)
            }))
            .await;
        let (mut next, errors, revoked) = match result {
            Ok(v) => v,
            Err(e) => {
                self.emit_error(crate::errors::report(&e, Code::RequestFailed));
                return;
            }
        };
        // A broken update may keep an approved snapshot alive, never a revoked one.
        if !revoked.is_empty() {
            for id in revoked {
                self.plugins.entries.get_mut(&id).unwrap().deactivate();
                self.plugins.pending.remove(&id);
            }
            self.shared.state.send_modify(|s| s.plugin_review = None);
            if !errors.is_empty() {
                self.publish_plugins();
            }
        }
        self.plugins.diagnostics = (!errors.is_empty()).then(|| errors.join("\n"));
        if let Some(errors) = &self.plugins.diagnostics {
            self.emit_error(Report::new(Code::RequestFailed, errors.clone()));
            return;
        }
        self.plugins.pending.clear();
        self.skip_bundled_copies(&mut next);
        for (id, old) in &mut self.plugins.entries {
            if let Some(candidate) = next.get_mut(id)
                && old.handle.is_some()
            {
                std::mem::swap(old, candidate);
                if old.info.digest != candidate.info.digest || old.info.error.is_some() {
                    self.plugins.pending.insert(id.clone(), std::mem::take(old));
                }
            }
        }
        self.plugins.entries = next;
        self.publish_plugins();
        self.shared.state.send_modify(|s| s.plugin_review = None);
        let pending = &self.plugins.pending;
        self.shared.notify(if pending.is_empty() {
            "Plugins refreshed".into()
        } else {
            let mut list = format!("Plugin updates pending ({})", pending.len());
            for id in pending.keys() {
                list.push_str("\n/plugins inspect ");
                list.push_str(id);
            }
            list
        });
    }

    async fn plugin_action(&mut self, args: &str) -> Result<String, String> {
        let home = self.plugins.home.clone().ok_or("plugins disabled")?;
        let mut words = args.split_whitespace();
        let action = words.next().unwrap_or("list");
        if action == "list" {
            let list = self
                .plugins
                .entries
                .values()
                .map(Candidate::summary)
                .chain(self.plugins.diagnostics.iter().cloned())
                .collect::<Vec<_>>()
                .join("\n");
            return Ok(format!(
                "{list}\n/plugins inspect <id> · /plugins disable <id> · /plugins storage <id> [global] [clear]"
            ));
        }
        let id = words.next().ok_or("expected plugin ID")?;
        if action == "storage" {
            let candidate = self.plugins.entries.get(id).ok_or("unknown plugin")?;
            let storage = storage::Storage::new(
                &home,
                &self.plugins.root,
                &candidate.info.origin,
                self.plugins.backend.id(),
                id,
            );
            return storage.manage(id, &words.collect::<Vec<_>>()).await;
        }
        if action == "enable"
            && let Some(candidate) = self.plugins.pending.remove(id)
        {
            if words.next() != Some(&candidate.info.digest[..12]) {
                self.plugins.pending.insert(id.into(), candidate);
                return Err(format!("Review the source first: /plugins inspect {id}"));
            }
            let old = self
                .plugins
                .entries
                .insert(id.into(), candidate)
                .ok_or("missing active version")?;
            if let Err(e) = self.activate(id, true).await {
                let mut failed = self.plugins.entries.insert(id.into(), old).unwrap();
                failed.info.error = Some(e.clone());
                self.plugins.pending.insert(id.into(), failed);
                return Err(e);
            }
            if let Some(h) = &old.handle {
                h.disable();
            }
            self.publish_plugins();
            return Ok(self.plugins.entries[id].summary());
        }
        let p = self.plugins.entries.get_mut(id).ok_or("unknown plugin")?;
        match action {
            "inspect" => {
                if let Some(update) = self.plugins.pending.get(id) {
                    let diff =
                        similar::TextDiff::from_lines(p.source.as_str(), update.source.as_str())
                            .unified_diff()
                            .to_string();
                    return Ok(format!(
                        "{}\nChanges\n{diff}\n{}\n/plugins enable {id} {}",
                        update.summary(),
                        update.source,
                        &update.info.digest[..12]
                    ));
                }
                let action = if p.handle.is_some() {
                    format!("disable {id}")
                } else {
                    format!("enable {id} {}", &p.info.digest[..12])
                };
                return Ok(format!("{}\n{}\n/plugins {action}", p.summary(), p.source));
            }
            "enable" => {
                if words.next() != Some(&p.info.digest[..12]) {
                    return Err(format!("Review the source first: /plugins inspect {id}"));
                }
                if let Err(error) = self.activate(id, true).await {
                    self.plugins.entries.get_mut(id).unwrap().info.error = Some(error.clone());
                    self.publish_plugins();
                    return Err(error);
                }
            }
            "disable" => {
                let grant = p.grant(&home);
                let path = p.description_path(&home);
                let description = p.info.description.clone();
                p.deactivate();
                self.publish_plugins();
                if let Err(e) = tokio::fs::remove_file(grant).await
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return Err(e.to_string());
                }
                // Cache only display text, separately from approvals and keyed by snapshot.
                if !description.is_empty()
                    && tokio::fs::create_dir_all(path.parent().unwrap())
                        .await
                        .is_ok()
                {
                    let _ = tokio::fs::write(path, description).await;
                }
            }
            _ => return Err("Expected list, inspect, storage, enable or disable".into()),
        }
        self.publish_plugins();
        Ok(self.plugins.entries[id].summary())
    }

    pub(super) async fn run_plugin_command(
        &mut self,
        name: &str,
        args: &str,
        queued: &QueuedInput,
    ) {
        self.control.approvals.legacy_context = true;
        let generation = queued.plugin_generation;
        // A bundled command is instantiated only on dequeue. It never joins the
        // installed plugin registry or receives callbacks on other turns.
        let plugin = if let Some(generation) = generation {
            let Some(handle) = self
                .plugins
                .entries
                .values()
                .find(|p| p.info.generation == Some(generation))
                .and_then(|p| p.handle.clone())
            else {
                self.emit_error(Report::new(
                    Code::RequestFailed,
                    format!("Expired plugin command /{name}"),
                ));
                return;
            };
            handle
        } else {
            let Some(source) = oven_js::command_source(name) else {
                self.emit_error(Report::new(
                    Code::RequestFailed,
                    format!("Unknown bundled command /{name}"),
                ));
                return;
            };
            let backend = oven_js::JsRuntime;
            match self
                .control
                .drive(backend.load(source.into(), Box::new(|_| {})))
                .await
            {
                Ok(handle) => Active::bundled_command(handle, &self.shared, &self.root),
                Err(error) => {
                    self.emit_error(Report::new(Code::RequestFailed, error));
                    return;
                }
            }
        };
        let Some(reg) = plugin
            .registrations()
            .iter()
            .find(|r| r.name == name && matches!(r.kind.as_str(), "command" | "prompt"))
        else {
            self.emit_error(Report::new(Code::RequestFailed, "Unknown plugin command"));
            return;
        };
        if generation.is_none() {
            for tool in plugin.registrations().iter().filter(|r| r.kind == "tool") {
                if let Err(error) = self.check_tool_name(&tool.name) {
                    self.emit_error(Report::new(Code::RequestFailed, error));
                    return;
                }
            }
        }
        // Bind command state to this turn even if validation fails before it starts.
        let turn_id = TurnId::next();
        let key = format!("{}:{name}", reg.kind);
        let mut ctx = json!({"turn":{"id":turn_id.0}});
        if generation.is_none() && name == "usage" {
            let dir =
                super::trace_directory(&self.root, self.session.as_ref().map(|s| s.dir.as_path()));
            let read = crate::trace::usage_context(dir.as_deref(), oven_host::now_ms());
            match self.control.drive(read).await {
                Ok(data) => ctx["usage"] = data["usage"].clone(),
                Err(error) => {
                    self.emit_error(crate::errors::report(&error, Code::TraceFailed));
                    return;
                }
            }
        }
        let result = self
            .control
            .drive(plugin.call(&key, ctx, json!(args), None))
            .await;
        self.retire_stopped_plugins();
        let output = match result {
            Ok(v) => v,
            Err(e) => {
                self.emit_error(Report::new(
                    Code::RequestFailed,
                    format!("plugin {}: {e}", plugin.manifest().id),
                ));
                return;
            }
        };
        if reg.kind == "command" && output["type"] == "display" {
            plugin.release_turn();
            let Some(content) = output["content"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 65536)
            else {
                self.emit_error(Report::new(
                    Code::RequestFailed,
                    "Expected nonempty display content up to 64 KiB",
                ));
                return;
            };
            self.shared.state.send_modify(|state| {
                state.plugin_review = Some(Arc::new(oven_proto::PluginReview {
                    display_only: true,
                    text: format!("/{name}\n{content}"),
                    action: None,
                }));
            });
            self.shared.notify(content.to_owned());
            return;
        }
        let input = output.as_str().or_else(|| output["user_input"].as_str());
        let Some(input) = input.filter(|s| !s.trim().is_empty() && s.len() <= 65536) else {
            self.emit_error(Report::new(
                Code::RequestFailed,
                "Expected a nonempty plugin prompt up to 64 KiB",
            ));
            return;
        };
        let instructions = if let Some(value) = output.get("instructions") {
            let Ok(lines) = serde_json::from_value::<Vec<String>>(value.clone()) else {
                self.emit_error(Report::new(
                    Code::RequestFailed,
                    "Expected instructions array",
                ));
                return;
            };
            let text = lines.join("\n");
            if !plugin.manifest().capabilities.contains("prompt") || text.len() > 16384 {
                self.emit_error(Report::new(
                    Code::RequestFailed,
                    "Invalid prompt capability or size",
                ));
                return;
            }
            text
        } else {
            String::new()
        };
        // Echo the original command only once validation succeeds. Expanded
        // templates and plugin instructions belong to the model request.
        self.emit(AppEventKind::InputStarted(queued.clone()));
        self.start_with_instructions(
            turn_id,
            Some((input.to_owned(), vec![])),
            instructions,
            serde_json::from_value(output.get("prefer_tools").cloned().unwrap_or_default())
                .unwrap_or_default(),
            (generation.is_none() || plugin.registrations().iter().any(|r| r.command_only))
                .then_some(plugin),
            None,
        )
        .await;
    }
}

// An advisory snapshot only. Never restore grants or run code from session data.
impl Runtime {
    fn plugin_versions(&self) -> BTreeMap<String, String> {
        self.plugins
            .entries
            .iter()
            .filter(|(_, p)| p.handle.as_ref().is_some_and(|h| h.active()))
            .map(|(id, p)| (id.clone(), p.info.digest.clone()))
            .collect()
    }

    pub(super) async fn check_session_plugins(&mut self) {
        if self.control.selection().permissions().guard_context() {
            return;
        }
        let Some(store) = &self.session else { return };
        if store.session_id().is_none() || self.plugins.home.is_none() {
            return;
        }
        let session = store.current();
        let path = session.path().to_owned();
        let dir = store.dir.clone();
        let saved = match oven_store::blocking(move || {
            oven_store::sessions::plugins(&dir, session.id(), None)
        })
        .await
        {
            Ok(saved) if saved.is_empty() => return,
            Ok(saved) => saved,
            Err(error) => {
                tracing::warn!(%error,"could not load session plugins");
                return;
            }
        };
        let active = self.plugin_versions();
        let missing = saved
            .iter()
            .filter(|(id, digest)| active.get(*id) != Some(*digest))
            .map(|(id, _)| id.as_str())
            .collect::<Vec<_>>();
        if !missing.is_empty() {
            self.shared.state.send_modify(|s| {
                s.plugin_notice = Some(Arc::new(format!(
                    "Session plugins missing or changed ({}). Check /plugins.\n{}",
                    missing.len(),
                    missing.join(", ")
                )))
            });
        }
        self.plugins.saved = Some((path, saved));
    }

    pub(super) async fn save_session_plugins(&mut self) {
        if self.control.selection().permissions().guard_context() {
            return;
        }
        if self.plugins.home.is_none()
            || (self.plugins.entries.is_empty() && self.plugins.saved.is_none())
        {
            return;
        }
        let Some(store) = &self.session else {
            return;
        };
        let active = self.plugin_versions();
        if active.is_empty() && self.plugins.saved.is_none() {
            return;
        }
        let session = store.current();
        let path = session.path().to_owned();
        if self
            .plugins
            .saved
            .as_ref()
            .is_some_and(|(p, v)| p == &path && v == &active)
        {
            return;
        }
        let dir = store.dir.clone();
        let plugins = active.clone();
        if let Err(error) = oven_store::blocking(move || {
            oven_store::sessions::plugins(&dir, session.id(), Some(&plugins))
        })
        .await
        {
            tracing::warn!(%error, "could not save session plugin list");
        } else {
            self.plugins.saved = Some((path, active));
        }
    }
}
