use super::Active;
use super::Plugins;
use async_trait::async_trait;
use oven_agent::{FinishDecision, Step, Tool, ToolOutcome, TurnContext, TurnHooks};
use oven_proto::{AgentError, DecisionSource};
use serde_json::{Value, json};
use std::sync::Arc;

struct ExtensionTool {
    revision: String,
    keywords: Vec<String>,
    exposure: String,
    handle: Arc<Active>,
    name: String,
    description: String,
    schema: Arc<Value>,
}

fn wants_reads(h: &Active) -> bool {
    ["call_tool", "fs", "search"]
        .iter()
        .any(|cap| h.manifest().capabilities.contains(*cap))
}

fn snapshot(ctx: &TurnContext) -> Value {
    json!({"turn":{"id":ctx.turn_id.0},"mode":ctx.mode().label(),"planning":ctx.planning(),"ask_restricted":ctx.ask_restricted()})
}

// The host checks the common shape. Plugins own domain-specific constraints.
fn validate_args(schema: &Value, args: &Value) -> Result<(), String> {
    let object = args.as_object().ok_or("expected an object")?;
    if let Some(required) = schema.get("required") {
        for key in required.as_array().ok_or("invalid required list")? {
            let key = key.as_str().ok_or("invalid required key")?;
            if !object.contains_key(key) {
                return Err(format!("missing argument {key}"));
            }
        }
    }
    for (key, value) in object {
        let Some(property) = schema["properties"].get(key) else {
            if schema["additionalProperties"] == false {
                return Err(format!("unknown argument {key}"));
            }
            continue;
        };
        let valid = match property["type"].as_str() {
            Some("string") => value.is_string(),
            Some("integer") => value.is_i64() || value.is_u64(),
            Some("number") => value.is_number(),
            Some("boolean") => value.is_boolean(),
            Some("object") => value.is_object(),
            Some("array") => value.is_array(),
            Some("null") => value.is_null(),
            _ => true,
        };
        if !valid {
            return Err(format!("invalid type for {key}"));
        }
    }
    Ok(())
}

#[async_trait]
impl Tool for ExtensionTool {
    fn revision(&self) -> &str {
        &self.revision
    }
    fn group(&self) -> String {
        format!("js:{}", self.handle.manifest().id)
    }
    fn available(&self) -> bool {
        self.handle.active()
    }
    fn available_in(&self, settings: oven_proto::PermissionSettings, _ask: bool) -> bool {
        settings.integrations() && self.available()
    }
    fn keywords(&self) -> &[String] {
        &self.keywords
    }
    fn exposure(&self) -> &str {
        &self.exposure
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        &self.description
    }
    fn schema(&self) -> Arc<Value> {
        self.schema.clone()
    }
    async fn run(&self, args: &Value, ctx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        if !ctx.permissions().integrations() {
            return Err("Extension tools unavailable in restricted mode".into());
        }
        validate_args(&self.schema, args)
            .map_err(|e| format!("{}: {}: {e}", self.handle.manifest().id, self.name))?;
        let result = self
            .handle
            .call(
                &format!("tool:{}", self.name),
                snapshot(ctx),
                args.clone(),
                Some(ctx),
            )
            .await?;
        let text = match result {
            Value::String(text) => text,
            other => serde_json::to_string(&other)?,
        };
        Ok(text.into())
    }
}

#[derive(Debug)]
pub(in crate::runtime) struct Hooks {
    active: Vec<Arc<Active>>,
    // Command-local tools require an explicit selection from their owner.
    command_defaults: Option<(String, Vec<String>)>,
    aborted: std::sync::atomic::AtomicBool,
}

impl Plugins {
    pub(in crate::runtime) fn release_turn(&self) {
        for handle in self.entries.values().filter_map(|p| p.handle.as_ref()) {
            handle.release_turn();
        }
    }
    pub(in crate::runtime) fn tools(&self, command: Option<&Arc<Active>>) -> Vec<Arc<dyn Tool>> {
        let mut tools: Vec<Arc<dyn Tool>> = vec![];
        for h in self
            .entries
            .values()
            .filter_map(|p| p.handle.as_ref())
            .chain(command.filter(|c| c.is_bundled()))
        {
            let owner = command.is_some_and(|c| Arc::ptr_eq(c, h));
            for r in h
                .registrations()
                .iter()
                .filter(|r| r.kind == "tool" && (!r.command_only || owner))
            {
                tools.push(Arc::new(ExtensionTool {
                    revision: self
                        .entries
                        .get(&h.manifest().id)
                        .map(|p| p.info.digest.clone())
                        .unwrap_or_default(),
                    keywords: r.keywords.clone(),
                    exposure: r.exposure.clone(),
                    handle: h.clone(),
                    name: r.name.clone(),
                    description: r.description.clone(),
                    schema: Arc::new(r.parameters.clone()),
                }));
            }
        }
        tools
    }
    pub(in crate::runtime) fn prepare_turn(
        &self,
        command: Option<Arc<Active>>,
        agent: &mut oven_agent::Agent,
    ) -> Option<Arc<Hooks>> {
        if let Some(owner) = &command {
            agent.set_extension_tools(self.tools(Some(owner)));
        }
        // Installed plugins already participate in hook ordering.
        let bundled_command = command.filter(|owner| owner.is_bundled());
        let command_defaults = bundled_command.as_ref().map(|command| {
            let names = agent
                .builtin_names()
                .map(str::to_owned)
                .chain(
                    self.entries
                        .values()
                        .flat_map(|p| p.info.tools.iter().cloned()),
                )
                .collect();
            (command.manifest().id.clone(), names)
        });
        let extensions = self
            .entries
            .values()
            .filter_map(|p| p.handle.as_ref())
            .filter(|p| {
                wants_reads(p)
                    || p.registrations()
                        .iter()
                        .any(|r| r.kind == "hook" && r.name != "session_start")
            })
            .cloned();
        let active: Vec<_> = bundled_command.into_iter().chain(extensions).collect();
        (!active.is_empty()).then(|| {
            Arc::new(Hooks {
                active,
                command_defaults,
                aborted: Default::default(),
            })
        })
    }
}

impl Hooks {
    pub(in crate::runtime) fn aborted(&self) -> bool {
        self.aborted.load(std::sync::atomic::Ordering::Relaxed)
    }
    async fn invoke(
        &self,
        name: &str,
        ctx: &TurnContext,
        data: impl FnOnce() -> Value,
    ) -> Result<Vec<(&str, Value)>, (&str, String)> {
        let owner = self.command_defaults.as_ref().map(|(id, _)| id.as_str());
        let controls_phase = matches!(name, "before_step" | "before_finish");
        if controls_phase
            && let Some(id) = owner
            && !self
                .active
                .iter()
                .any(|p| p.manifest().id == id && p.active())
        {
            self.aborted
                .store(true, std::sync::atomic::Ordering::Relaxed);
            return Err((id, "command worker stopped".into()));
        }
        let subscribers = self
            .active
            .iter()
            .filter(|p: &&Arc<Active>| {
                // A dead worker must still fail this turn's request/tool gates.
                !p.disabled_by_user()
                    && p.registrations()
                        .iter()
                        .any(|r| r.kind == "hook" && r.name == name)
            })
            .collect::<Vec<_>>();
        if subscribers.is_empty() {
            return Ok(vec![]);
        }
        let mut context = snapshot(ctx);
        if let (Some(dst), Value::Object(extra)) = (context.as_object_mut(), data()) {
            dst.extend(extra)
        }
        let mut results = vec![];
        for plugin in subscribers {
            let result = plugin
                .call(name, context.clone(), Value::Null, Some(ctx))
                .await;
            let id = plugin.manifest().id.as_str();
            let command = owner == Some(id);
            if plugin.disabled_by_user() && !command {
                continue;
            }
            match result {
                Ok(Value::Null) => {}
                Ok(value) => results.push((plugin, value)),
                Err(e)
                    if matches!(name, "before_step" | "build_context")
                        || (command && controls_phase) =>
                {
                    self.aborted
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    return Err((id, format!("{name}: {e}")));
                }
                Err(e) if name == "before_tool_call" => return Err((id, e)),
                Err(e) => {
                    tracing::warn!(plugin=%plugin.manifest().id,hook=name,error=%e,"plugin hook failed")
                }
            }
        }
        Ok(results.into_iter()
            // A later worker exit must not discard an already returned restriction.
            .filter(|(p,_)| !p.disabled_by_user())
            .map(|(p,value)| {
                if value.get("instruction").is_some() {
                    tracing::debug!(section=%format_args!("{}.{}",p.manifest().id,name),"plugin instruction");
                }
                (p.manifest().id.as_str(), value)
            }).collect())
    }
}

fn append_instruction(output: &mut String, result: &Value) -> bool {
    let Some(s) = result.get("instruction").and_then(Value::as_str) else {
        return false;
    };
    if s.trim().is_empty() || output.len() + s.len() + usize::from(!output.is_empty()) > 16384 {
        return false;
    }
    if !output.is_empty() {
        output.push('\n');
    }
    output.push_str(s);
    true
}

fn instructions(results: &[(&str, Value)]) -> String {
    let mut output = String::new();
    for (_, result) in results {
        append_instruction(&mut output, result);
    }
    output
}

#[async_trait]
impl TurnHooks for Hooks {
    fn needs_read_tools(&self) -> bool {
        self.active.iter().any(|h| h.active() && wants_reads(h))
    }
    async fn before_turn(&self, ctx: &TurnContext) -> String {
        instructions(
            &self
                .invoke("before_turn", ctx, || Value::Null)
                .await
                .unwrap_or_default(),
        )
    }
    async fn context(
        &self,
        ctx: &TurnContext,
        index: usize,
    ) -> Result<oven_agent::StepOptions, String> {
        let mut results = Vec::new();
        for name in ["before_step", "build_context"] {
            results.extend(
                self.invoke(name, ctx, || json!({"index":index}))
                    .await
                    .map_err(|(id, e)| format!("{id} {e}"))?,
            );
        }
        let mut tools = self
            .command_defaults
            .as_ref()
            .and_then(|(owner, defaults)| {
                let selected = results
                    .iter()
                    .any(|(id, value)| *id == owner && value.get("tools").is_some());
                (!selected).then(|| defaults.clone())
            });
        for list in results.iter().filter_map(|(_, v)| v.get("tools")) {
            let names = serde_json::from_value::<Vec<String>>(list.clone()).unwrap_or_default();
            if let Some(existing) = &mut tools {
                existing.retain(|name| names.contains(name));
            } else {
                tools = Some(names)
            }
        }
        Ok(oven_agent::StepOptions {
            prefer_tools: results
                .iter()
                .filter_map(|(_, v)| v["prefer_tools"].as_array())
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect(),
            instruction: instructions(&results),
            tools,
        })
    }
    async fn before_tool(&self, ctx: &TurnContext, name: &str, args: &Value) -> Result<(), String> {
        for (_, decision) in self
            .invoke("before_tool_call", ctx, || json!({"name":name,"args":args}))
            .await
            .map_err(|(_, e)| e)?
        {
            match decision["block"].as_bool() {
                Some(true) => {
                    return Err(decision["reason"]
                        .as_str()
                        .unwrap_or("blocked by plugin")
                        .to_owned());
                }
                Some(false) => {}
                None => return Err("invalid before_tool_call decision".into()),
            }
        }
        Ok(())
    }
    async fn after_step(&self, ctx: &TurnContext, index: usize, step: &Step) {
        for call in &step.calls {
            let _ = self
                .invoke(
                    "after_tool_call",
                    ctx,
                    || json!({"index":index,"name":call.name,"outcome":call.outcome}),
                )
                .await;
        }
        let _ = self
            .invoke(
                "after_step",
                ctx,
                || json!({"index":index,"text":step.text,"final":step.is_final()}),
            )
            .await;
    }
    async fn finish(&self, ctx: &TurnContext, index: usize, step: &Step) -> FinishDecision {
        let decisions = match self
            .invoke(
                "before_finish",
                ctx,
                || json!({"index":index,"text":step.text}),
            )
            .await
        {
            Ok(decisions) => decisions,
            Err((id, reason)) => {
                return FinishDecision::Abort(DecisionSource {
                    plugin_id: id.to_owned(),
                    reason: Some(reason),
                });
            }
        };
        let mut instruction = String::new();
        let mut sources = Vec::new();
        for (id, d) in decisions {
            let source = || DecisionSource {
                plugin_id: id.to_owned(),
                reason: d["reason"]
                    .as_str()
                    .map(|s| s[..s.floor_char_boundary(1024)].to_owned()),
            };
            match d["action"].as_str() {
                Some("abort") => {
                    self.aborted
                        .store(true, std::sync::atomic::Ordering::Relaxed);
                    return FinishDecision::Abort(source());
                }
                Some("continue") if append_instruction(&mut instruction, &d) => {
                    sources.push(source())
                }
                _ => {}
            }
        }
        if sources.is_empty() {
            FinishDecision::Accept
        } else {
            FinishDecision::Continue(instruction, sources)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn gate_decision_survives_worker_exit_during_next_hook() {
        use crate::capabilities::subagent::Subagents;
        use crate::core::{event::EventBus, state::app_state};
        use crate::runtime::{scheduler::Scheduler, shared::Shared, snapshot::Publisher};
        use oven_plugin::Runtime;

        let agent = oven_agent::Agent::new(oven_llm::Router::new(), vec![]);
        let shared = Arc::new(Shared::new(
            Publisher::new(app_state(
                &agent,
                Default::default(),
                vec![],
                Default::default(),
            )),
            EventBus::new(),
            Subagents::bare(agent.id(), agent.router_handle()),
            &agent,
            None,
            Arc::new(Scheduler::default()),
            tokio::sync::watch::channel(true).1,
        ));
        let ctx = TurnContext::new(
            oven_proto::TurnId::next(),
            Default::default(),
            agent.selection(),
        );
        let gate = oven_js::JsRuntime
            .load(
                r#"// @plugin gate
// @api 1
// @capabilities before_tool_call
oven.on("before_tool_call", () => ({block:true, reason:"denied"}));"#
                    .into(),
                Box::new(|_| {}),
            )
            .await
            .unwrap();
        let worker = gate.clone();
        let next = oven_js::JsRuntime
            .load(
                r#"// @plugin next
// @api 1
// @capabilities before_tool_call, notify
oven.on("before_tool_call", () => { oven.notify("stop"); return {block:false} });"#
                    .into(),
                // Stop the instance without marking it as disabled by the user.
                Box::new(move |_| worker.disable()),
            )
            .await
            .unwrap();
        let hooks = Hooks {
            active: [gate, next]
                .into_iter()
                .map(|p| Active::bundled_command(p, &shared, std::path::Path::new(".")))
                .collect(),
            command_defaults: None,
            aborted: Default::default(),
        };
        let result = hooks.before_tool(&ctx, "bash", &json!({})).await;
        assert!(hooks.active[0].stopped());
        assert_eq!(result, Err("denied".into()));
    }

    #[test]
    fn checks_tool_arguments_before_js_runs() {
        let schema = json!({"required":["n"],"properties":{"n":{"type":"integer"}},"additionalProperties":false});
        for args in [
            json!(false),
            json!({}),
            json!({"n":1.5}),
            json!({"n":1,"x":true}),
        ] {
            assert!(validate_args(&schema, &args).is_err());
        }
        assert!(validate_args(&schema, &json!({"n":1})).is_ok());
    }
}
