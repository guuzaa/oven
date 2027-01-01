//! The worker describes literal replacements. Only this separate write tool
//! can commit them, once, in the same turn and mode as the preview.
use crate::session::changes::valid_path;
use async_trait::async_trait;
use oven_agent::{Tool, ToolCaps, ToolOutcome, TurnContext};
use oven_host::{Operation, Services, Workspace};
use oven_proto::{APPLY_EDITS, AgentError, ToolPermission, ToolView, TurnId};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
    sync::{Arc, Mutex},
    time::Duration,
};

const FILES: usize = 100;
const FILE_BYTES: usize = 64 * 1024;
const TOTAL_BYTES: usize = 2 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(15);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Edit {
    path: String,
    old_string: String,
    new_string: String,
}

impl Edit {
    fn replace(&self, content: &str) -> Result<String, String> {
        let old = self.old_string.as_str();
        if old.is_empty() || old == self.new_string || self.new_string.contains('\0') {
            return Err(format!("invalid or unchanged replacement in {}", self.path));
        }
        let pos = content
            .find(old)
            .ok_or_else(|| format!("old_string missing in {}", self.path))?;
        if content.rfind(old) != Some(pos) {
            return Err(format!("old_string is ambiguous in {}", self.path));
        }
        let mut updated = content.to_owned();
        updated.replace_range(pos..pos + old.len(), &self.new_string);
        if updated.len() > FILE_BYTES {
            return Err(format!(
                "edited file exceeds {FILE_BYTES} bytes: {}",
                self.path
            ));
        }
        Ok(updated)
    }

    fn arguments(&self) -> Value {
        json!({"path":self.path,"edit":[{"old_string":self.old_string,"new_string":self.new_string}]})
    }

    fn preview(&self, detail: &mut String) {
        let _ = writeln!(detail, "\n{}", self.path);
        for (sign, text) in [('-', &self.old_string), ('+', &self.new_string)] {
            for line in text.lines() {
                let _ = writeln!(detail, "{sign} {line}");
            }
        }
    }
}

struct Target {
    edit: Edit,
    version: String,
    identity: String,
}

struct Proposal {
    id: String,
    turn: TurnId,
    epoch: u64,
    edits: Vec<Target>,
}

#[derive(Clone)]
pub(crate) struct Apply {
    workspace: Workspace,
    pending: Arc<Mutex<Option<Proposal>>>,
    schema: Arc<Value>,
}

struct Host<'a>(&'a TurnContext);

#[async_trait]
impl Services for Host<'_> {
    async fn authorize(&self, op: Operation, args: &Value) -> Result<oven_host::Execution, String> {
        match op {
            Operation::Snapshot => self.0.authorize_ptc("file_read", args).await,
            Operation::Write => {
                let mut cx = self.0.clone();
                cx.check_operation(APPLY_EDITS, ToolPermission::Write)?;
                if cx.ptc_epoch() != self.0.ptc_epoch() || !cx.ptc_allows("file_edit") {
                    return Err("batch edit permission changed".into());
                }
                Ok(())
            }
            _ => Err("unsupported edit operation".into()),
        }?;
        Ok(if self.0.permissions().restricted() {
            oven_host::Execution::Restricted
        } else {
            oven_host::Execution::Direct
        })
    }
    async fn session(&self, _: Operation, _: &Value) -> Result<Value, String> {
        Err("session unavailable".into())
    }
}

#[derive(Deserialize)]
struct Snapshot {
    version: String,
    content: String,
    identity: String,
}

impl Apply {
    pub(super) fn new(workspace: Workspace) -> Self {
        Self {
            workspace,
            pending: Default::default(),
            schema: crate::capabilities::view::activity_schema(Arc::new(
                json!({"type":"object","properties":{"proposal":{"type":"string"}},"required":["proposal"],"additionalProperties":false}),
            )),
        }
    }

    pub(super) fn isolated(&self) -> Self {
        Self {
            pending: Default::default(),
            ..self.clone()
        }
    }

    /// The worker can request a commit. Only the host can issue a
    /// receipt. Edit requests are exclusive within the worker protocol.
    pub(super) async fn dispatch(
        &self,
        cx: &TurnContext,
        name: &str,
        args: &mut Value,
        record: &Mutex<super::Record>,
    ) -> Result<Value, String> {
        if record.lock().unwrap().receipt.is_some() {
            return Err("one batch commit per program".into());
        }
        if name == "proposeEdits" {
            let mut nested = cx.clone();
            nested.call_id = Some(oven_proto::ToolCallId::next());
            let edits = args["edits"].take();
            if edits.to_string().len() > 32 * 1024 {
                return Err("proposal exceeds 32 KiB".into());
            }
            let mut detail = String::new();
            let summary = self.propose(&nested, edits, &mut detail).await?;
            record.lock().unwrap().edit_detail = detail;
            return Ok(summary);
        }
        let input = json!({"proposal":args["proposal"]});
        let (output, detail, ms) = cx.dispatch_ptc(Arc::new(self.clone()), &input).await?;
        let mut data: Value = serde_json::from_str(&output).map_err(|e| e.to_string())?;
        let mut log = record.lock().unwrap();
        log.confirm_scope(&mut data);
        let mut summary = json!({"requested":data["requested"],"verified":data["verified"],"failed":data["failed"]});
        for field in ["glob", "matched", "modified", "scopeComplete"] {
            if let Some(value) = data.get(field) {
                summary[field] = value.clone();
            }
        }
        data["ms"] = json!(ms);
        if log.effects.iter().any(|effect| effect["tool"] == "bash") {
            data["preceding_effects"] = json!(log.effects.len());
        }
        log.receipt = Some(data);
        log.edit_detail = detail.unwrap_or_default();
        Ok(summary)
    }

    async fn snapshot(&self, cx: &TurnContext, path: &str) -> Result<Snapshot, String> {
        let value = self
            .workspace
            .invoke(
                &Host(cx),
                Operation::Snapshot,
                &json!({"path":path,"max_bytes":FILE_BYTES}),
                &cx.cancellation,
            )
            .await?;
        serde_json::from_value(value).map_err(|e| e.to_string())
    }

    async fn propose(
        &self,
        cx: &TurnContext,
        input: Value,
        detail: &mut String,
    ) -> Result<Value, String> {
        let edits: Vec<Edit> =
            serde_json::from_value(input).map_err(|e| format!("proposeEdits: {e}"))?;
        if edits.is_empty() || edits.len() > FILES {
            return Err(format!("proposeEdits requires 1..={FILES} files"));
        }
        let mut seen = HashSet::new();
        let mut bytes = 0;
        let mut prepared = Vec::new();
        for edit in edits {
            if !valid_path(&edit.path) || edit.path.trim() != edit.path {
                return Err(format!("invalid relative path: {}", edit.path));
            }
            let snapshot = self.snapshot(cx, &edit.path).await?;
            if !seen.insert(snapshot.identity.clone()) {
                return Err(format!("duplicate target: {}", edit.path));
            }
            let updated = edit.replace(&snapshot.content)?;
            bytes += updated.len().max(snapshot.content.len());
            if bytes > TOTAL_BYTES {
                return Err("proposal exceeds 2 MiB".into());
            }
            edit.preview(detail);
            prepared.push(Target {
                edit,
                version: snapshot.version,
                identity: snapshot.identity,
            });
        }
        let id = format!(
            "edit_{}_{}",
            cx.turn_id.0,
            cx.call_id.ok_or("missing call id")?.0
        );
        let summary = json!({"proposal":id,"files":prepared.len(),"replacements":prepared.len(),"conflicts":0});
        *self.pending.lock().unwrap() = Some(Proposal {
            id,
            turn: cx.turn_id,
            epoch: cx.ptc_epoch(),
            edits: prepared,
        });
        Ok(summary)
    }

    async fn preflight(
        &self,
        cx: &TurnContext,
        proposal: Proposal,
    ) -> Result<Vec<(Target, String)>, AgentError> {
        // Finish every preflight before publishing the first change. Recheck
        // each version inside the workspace write lock as well.
        let mut writes = Vec::new();
        for target in proposal.edits {
            let edit = &target.edit;
            cx.authorize_ptc("file_edit", &edit.arguments()).await?;
            let snapshot = self.snapshot(cx, &edit.path).await?;
            if snapshot.version != target.version || snapshot.identity != target.identity {
                return Err(
                    format!("stale proposal: {} changed, no files written", edit.path).into(),
                );
            }
            let updated = edit.replace(&snapshot.content)?;
            writes.push((target, updated));
        }
        Ok(writes)
    }

    async fn publish(
        &self,
        cx: &TurnContext,
        writes: Vec<(Target, String)>,
    ) -> Result<ToolOutcome, AgentError> {
        let mut changes = BTreeMap::<(String, String), Vec<String>>::new();
        let mut failures = Vec::new();
        let mut detail = String::new();
        let mut verified = 0;
        let total = writes.len();
        for (
            Target {
                edit,
                version,
                identity,
            },
            content,
        ) in writes
        {
            let args = json!({"path":edit.path,"content":content,"expected_version":version,"expected_identity":identity,"max_bytes":FILE_BYTES});
            let result = self
                .workspace
                .invoke(&Host(cx), Operation::Write, &args, &cx.cancellation)
                .await;
            if let Err(error) = result {
                failures.push(json!({"path":edit.path,"error":error,"written":false}));
                continue;
            }
            match self.snapshot(cx, &edit.path).await {
                Ok(s) if s.content == content => verified += 1,
                other => failures.push(json!({"path":edit.path,"written":true,
                    "error":other.err().unwrap_or_else(||"verification mismatch".into())})),
            }
            edit.preview(&mut detail);
            changes
                .entry((edit.old_string, edit.new_string))
                .or_default()
                .push(edit.path);
        }
        let changes: Vec<_> = changes
            .into_iter()
            .map(|((old, new), paths)| json!({"paths":paths,"old_string":old,"new_string":new}))
            .collect();
        let mut output =
            json!({"requested":total,"verified":verified,"failed":failures,"changes":changes});
        // Keep published paths and retry status intact even for verbose OS errors.
        if output.to_string().len() > ToolOutcome::MAX_OUTPUT_BYTES - 2048
            && let Some(failed) = output["failed"].as_array_mut()
        {
            for item in failed {
                item["error"] = json!("check file before retry");
            }
        }
        if changes.is_empty() {
            return Err(output.to_string().into());
        }
        Ok(ToolOutcome {
            output: output.to_string(),
            detail: Some(detail),
            ..Default::default()
        })
    }
}

#[async_trait]
impl Tool for Apply {
    fn name(&self) -> &str {
        APPLY_EDITS
    }
    fn exposure(&self) -> &str {
        "inline"
    }
    fn description(&self) -> &str {
        "Commit the latest proposeEdits ID from this turn. Checks every file before writing, verifies each result. Check failed and retry only those paths with a new proposal."
    }
    fn schema(&self) -> Arc<Value> {
        self.schema.clone()
    }
    fn caps(&self) -> ToolCaps {
        ToolCaps {
            permission: ToolPermission::Write,
            exclusive: true,
            ..Default::default()
        }
    }
    fn view(&self, args: &Value) -> ToolView {
        crate::capabilities::view::present_tool(self.name(), args)
    }
    async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let id = args["proposal"].as_str().ok_or("proposal ID required")?;
        let proposal = self
            .pending
            .lock()
            .unwrap()
            .take_if(|p| p.id == id && p.turn == cx.turn_id && p.epoch == cx.ptc_epoch())
            .ok_or("unknown, expired or already used proposal")?;
        let mut local = cx.clone();
        local.cancellation = cx.cancellation.child_token();
        let _guard = local.cancellation.clone().drop_guard();
        let commit = async {
            let writes = self.preflight(&local, proposal).await?;
            self.publish(&local, writes).await
        };
        tokio::select! {
            biased;
            _=cx.ptc_cancelled()=>Err(AgentError::cancelled()),
            result=tokio::time::timeout(DEADLINE,commit)=>result.map_err(|_|AgentError::new("edit deadline exceeded; check files for partial changes"))?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_agent::Selection;
    use oven_proto::{AgentMode, ToolCallId};

    fn context() -> TurnContext {
        let selection = Selection::new(AgentMode::Ptc, oven_llm::ModelId::new("test"), None);
        let mut cx = TurnContext::new(TurnId::next(), Default::default(), selection);
        cx.call_id = Some(ToolCallId::next());
        cx
    }

    #[tokio::test]
    async fn change_after_preflight_preserves_other_writes_and_allows_selective_retry() {
        let dir = tempfile::tempdir().unwrap();
        let apply = Apply::new(Workspace::new(dir.path()));
        let mut cx = context();
        let edit = |path: &str| json!({"path":path,"old_string":"old","new_string":"new"});
        let first = dir.path().join("one");
        let second = dir.path().join("two");
        for path in [&first, &second] {
            std::fs::write(path, "old").unwrap();
        }
        apply
            .propose(&cx, json!([edit("one"), edit("two")]), &mut String::new())
            .await
            .unwrap();
        let proposal = apply.pending.lock().unwrap().take().unwrap();
        let writes = apply.preflight(&cx, proposal).await.unwrap();
        std::fs::write(&second, "external old").unwrap();
        let outcome = apply.publish(&cx, writes).await.unwrap();
        let data: Value = serde_json::from_str(&outcome.output).unwrap();
        assert_eq!(data["verified"], 1);
        assert_eq!(data["failed"][0]["path"], "two");
        assert_eq!(data["failed"][0]["written"], false);
        assert_eq!(data["changes"][0]["paths"], json!(["one"]));
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "external old");
        cx.call_id = Some(ToolCallId::next());
        let summary = apply
            .propose(&cx, json!([edit("two")]), &mut String::new())
            .await
            .unwrap();
        apply
            .run(&json!({"proposal":summary["proposal"]}), &cx)
            .await
            .unwrap();
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(&second).unwrap(), "external new");
    }

    #[tokio::test]
    async fn reject_invalid_targets_and_replay() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("one");
        std::fs::write(&path, "aa").unwrap();
        let apply = Apply::new(Workspace::new(dir.path()));
        let cx = context();
        let edit = |path: &str, old: &str| json!({"path":path,"old_string":old,"new_string":"b"});
        let valid = edit("one", "aa");
        for bad in [
            json!([edit("../one", "aa")]),
            json!([edit("one", "a")]),
            json!([valid, valid]),
            json!([edit("one", "")]),
        ] {
            assert!(apply.propose(&cx, bad, &mut String::new()).await.is_err());
        }
        let summary = apply
            .propose(&cx, json!([valid]), &mut String::new())
            .await
            .unwrap();
        let args = json!({"proposal":summary["proposal"]});
        assert!(apply.run(&args, &context()).await.is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "aa");
        apply.run(&args, &cx).await.unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "b");
        assert!(apply.run(&args, &cx).await.is_err());
    }
}
