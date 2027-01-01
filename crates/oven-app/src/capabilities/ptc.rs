mod edits;
use async_trait::async_trait;
use edits::Apply;
use oven_agent::{Tool, ToolCaps, ToolOutcome, TurnContext};
use oven_host::{Operation, Services, Workspace};
use oven_js::{bundled::gate, ptc};
use oven_proto::{APPLY_EDITS, AgentError, PTC_TOOL, ToolView, TurnId};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    path::Path,
    sync::{Arc, Mutex},
};

const FUNCTIONS: &[(&str, Operation, &str)] = &[
    (
        "glob",
        Operation::Glob,
        "glob(pattern,{path:'.',limit:100}) -> {matches:string[],truncated}",
    ),
    (
        "read",
        Operation::Read,
        "read(path,options) -> {path,offset,lines:string[],truncated} (1-based, endings kept, 64 KiB). Omit options to read from line 1 to EOF. Optional offset and limit are positive integers.\nreadMany(paths:string[],options) -> ordered array of read results or {path,error}, one call per file",
    ),
    (
        "stat",
        Operation::Stat,
        "stat(path) -> {bytes,is_file,is_dir}",
    ),
    (
        "list",
        Operation::List,
        "list(path,{limit:100}) -> {entries:[{name,path,is_file,is_dir,is_symlink}],truncated}",
    ),
    (
        "grep",
        Operation::Grep,
        "grep(regexString,{path:'.',include:'*',case_insensitive:false,limit:200}) -> {matches:[{path,line,text}],truncated} (Rust regex without look-around or backreferences, filename glob, 512 bytes/line)",
    ),
];

pub(crate) struct Program {
    workspace: Workspace,
    apply: Option<Apply>,
    shell: Option<Arc<dyn Tool>>,
    create: Option<Arc<dyn Tool>>,
    seen: Mutex<Option<(TurnId, HashSet<String>)>>,
    functions: Vec<(&'static str, Operation)>,
    description: String,
    without_commands: usize,
    schema: Arc<Value>,
}
impl Program {
    async fn effect(
        &self,
        cx: &TurnContext,
        name: &str,
        args: &Value,
        record: &Mutex<Record>,
    ) -> Result<Value, String> {
        let (tool, input) = if name == "bash" {
            let command = args["command"]
                .as_str()
                .filter(|s| !s.trim().is_empty() && s.len() <= 8192)
                .ok_or("expected command up to 8192 bytes")?;
            let seconds = args
                .get("timeout_secs")
                .map_or(Some(60), Value::as_u64)
                .filter(|s| (1..=300).contains(s))
                .ok_or("timeout_secs must be 1..300")?;
            (
                self.shell.as_ref(),
                json!({"command":command,"timeout_secs":seconds}),
            )
        } else {
            let path = args["path"]
                .as_str()
                .filter(|s| {
                    s.len() <= 512 && crate::session::changes::valid_path(s) && s.trim() == *s
                })
                .ok_or("invalid relative path")?;
            let content = args["content"]
                .as_str()
                .filter(|s| s.len() <= 65536 && !s.contains('\0'))
                .ok_or("expected UTF-8 content up to 64 KiB")?;
            (self.create.as_ref(), json!({"path":path,"content":content}))
        };
        let tool = tool.ok_or("operation unavailable")?;
        let (output, _, ms) = cx.dispatch_ptc(tool.clone(), &input).await?;
        let (result, effect) = if name == "bash" {
            let data: Value = serde_json::from_str(&output).map_err(|e| e.to_string())?;
            let effect = json!({"tool":"bash","exitCode":data["exitCode"],"ms":ms});
            (data, effect)
        } else {
            let created = json!({"tool":"file_write","path":input["path"],"bytes":input["content"].as_str().unwrap_or_default().len(),"ms":ms});
            (created.clone(), created)
        };
        record.lock().unwrap().effects.push(effect);
        Ok(result)
    }

    pub(crate) fn new(root: &Path, tools: &[Arc<dyn Tool>], allow_edits: bool) -> Option<Self> {
        let mut description = String::from(
            "Run async JS. Return compact JSON. No imports or direct filesystem or network access. Use only listed functions. 32 calls, 4 concurrent, 32 KiB output. Workspace-relative paths. Omit optional settings for defaults. Positive list/grep/glob limits clamp to defaults. Check truncated.",
        );
        let mut functions = Vec::new();
        for &(name, op, signature) in FUNCTIONS {
            if tools.iter().any(|t| {
                t.name() == gate(op.name())
                    && t.group() == "builtin"
                    && t.allow_plugin_read()
                    && t.available()
            }) {
                functions.push((name, op));
                description.push('\n');
                description.push_str(signature);
            }
        }
        if functions.is_empty() || !ptc::available() {
            return None;
        }
        if functions.iter().any(|(n, _)| *n == "read")
            && functions.iter().any(|(n, _)| *n == "glob")
        {
            description.push_str(
                "\nfindRead(glob) -> {files:[{path,text}|{path,error}],truncated}. Up to 8 files.",
            );
            if functions.iter().any(|(n, _)| *n == "grep") {
                description
                    .push_str(" Optional second argument: regex string to select matching files.");
            }
        }
        let schema = super::view::activity_schema(Arc::new(
            json!({"type":"object","properties":{"code":{"type":"string"}},"required":["code"],"additionalProperties":false}),
        ));
        let workspace = Workspace::new(root);
        let can_edit = allow_edits
            && functions.iter().any(|(name, _)| *name == "read")
            && tools
                .iter()
                .any(|t| t.name() == "file_edit" && t.group() == "builtin" && t.available());
        let mounted = |name: &str| {
            tools
                .iter()
                .find(|t| t.name() == name && t.group() == "builtin" && t.available())
                .cloned()
        };
        let shell = mounted("bash");
        let create = mounted("file_write");
        if create.is_some() {
            description.push_str(
                "\nawait createFile(path,content) creates a new UTF-8 file, never overwrites.",
            );
        }
        let apply = can_edit.then(|| {
            if functions.iter().any(|(name, _)| *name == "glob") {
                description.push_str("\nFor a uniform literal change in a specified scope, FIRST return await replaceInFiles({glob,old,new}). No prior calls. Discovers, reads, checks one unique match per file, commits and verifies up to 100 files. Failed preflight writes nothing. scopeComplete confirms full verification.");
            }
            description.push_str("\neditFile(path,old,new) or editFiles([{path,old,new}]) -> {requested,verified,failed}. One commit per program, 1-100 distinct files, one unique literal each.");
            Apply::new(workspace.clone())
        });
        let without_commands = description.len();
        if shell.is_some() {
            description.push_str("\nawait bash(command,{timeout_secs:60}) -> {exitCode,stdout,stderr,truncated}. Nonzero exits are returned. Await commands separately.");
            if apply.is_some() {
                description.push_str("\nAppend a test command string as the last argument to either edit helper to run it after full verification -> {verified,test}.");
            }
        }
        Some(Self {
            workspace,
            apply,
            shell,
            create,
            seen: Mutex::new(None),
            functions,
            description,
            without_commands,
            schema,
        })
    }
}

struct Host<'a>(&'a TurnContext);

#[async_trait]
impl Services for Host<'_> {
    async fn authorize(&self, op: Operation, args: &Value) -> Result<oven_host::Execution, String> {
        if !FUNCTIONS.iter().any(|(_, permitted, _)| *permitted == op) {
            return Err("unavailable PTC operation".into());
        }
        self.0.authorize_ptc(gate(op.name()), args).await?;
        Ok(if self.0.permissions().restricted() {
            oven_host::Execution::Restricted
        } else {
            oven_host::Execution::Direct
        })
    }
    async fn session(&self, _: Operation, _: &Value) -> Result<Value, String> {
        Err("session operation unavailable".into())
    }
}

#[derive(Default)]
struct Record {
    scope: Option<(String, Vec<Value>)>,
    trace: Vec<String>,
    truncated: bool,
    errors: usize,
    reads: usize,
    repeated_reads: usize,
    receipt: Option<Value>,
    effects: Vec<Value>,
    edit_detail: String,
}

fn normalize(name: &str, args: &mut Value) -> Result<(Operation, bool), String> {
    let (_, op, _) = FUNCTIONS
        .iter()
        .find(|(n, _, _)| *n == name)
        .ok_or("unknown PTC operation")?;
    let limit = match op {
        Operation::Read => {
            for key in ["offset", "limit"] {
                if args.get(key).is_some_and(|v| v.as_u64().unwrap_or(0) == 0) {
                    return Err(format!("{key} must be a positive integer"));
                }
            }
            args["allow_partial"] = json!(true);
            return Ok((*op, false));
        }
        Operation::Stat => return Ok((*op, false)),
        Operation::Grep => {
            args["line_bytes"] = json!(512);
            200
        }
        Operation::List => {
            args["with_types"] = json!(true);
            100
        }
        Operation::Glob => 100,
        _ => return Err("unavailable PTC operation".into()),
    };
    let n = args
        .get("limit")
        .map_or(Some(limit), Value::as_u64)
        .filter(|&n| n > 0)
        .ok_or("limit must be a positive integer")?;
    args["limit"] = json!(n.min(limit));
    Ok((*op, n > limit))
}

impl Record {
    fn scoped_glob(&mut self, args: &Value, result: &Result<Value, String>) {
        self.scope = None;
        let Ok(found) = result else { return };
        if args.get("path").is_some()
            || found["truncated"] != false
            || found["omitted"].as_u64().is_some_and(|n| n > 0)
        {
            return;
        }
        if let (Some(pattern), Some(paths)) =
            (args["pattern"].as_str(), found["matches"].as_array())
            && !paths.is_empty()
            && pattern.len() <= 512
        {
            self.scope = Some((pattern.to_owned(), paths.clone()));
        }
    }

    fn confirm_scope(&mut self, data: &mut Value) {
        let Some((pattern, paths)) = self.scope.take() else {
            return;
        };
        let Some(changes) = data["changes"].as_array() else {
            return;
        };
        let modified: usize = changes
            .iter()
            .filter_map(|c| c["paths"].as_array())
            .map(Vec::len)
            .sum();
        let complete = changes.len() == 1
            && changes[0]["paths"].as_array() == Some(&paths)
            && data["requested"] == paths.len()
            && data["verified"] == paths.len()
            && data["failed"].as_array().is_some_and(Vec::is_empty);
        data["glob"] = json!(pattern);
        data["matched"] = json!(paths.len());
        data["modified"] = json!(modified);
        data["scopeComplete"] = json!(complete);
    }

    fn output(self, value: Value, truncated: bool, program_error: Option<String>) -> String {
        let mut output = json!({
            "result":value,
            "execution":{
                "calls":self.trace.len(),
                "reads":self.reads,
                "repeated_reads":self.repeated_reads,
                "truncated":self.truncated || truncated,
                "errors":self.errors
            }
        });
        if !self.effects.is_empty() {
            output["execution"]["effects"] = Value::Array(self.effects);
        }
        if let Some(mut receipt) = self.receipt {
            // Only host-confirmed writes can supply replay evidence.
            if let Some(changes) = receipt.as_object_mut().and_then(|r| r.remove("changes")) {
                output["changes"] = changes;
            }
            output["execution"]["apply"] = receipt;
        }
        if let Some(error) = program_error {
            output["execution"]["program_error"] = json!(&error[..error.floor_char_boundary(512)]);
        }
        let encoded = output.to_string();
        if encoded.len() <= ToolOutcome::MAX_OUTPUT_BYTES {
            return encoded;
        }
        // The script return value and host evidence have independent budgets.
        // Prefer the receipt if their combined result exceeds the history cap.
        output["result"] = Value::Null;
        output["execution"]["truncated"] = json!(true);
        output.to_string()
    }

    fn finish(&mut self, name: &str, args: &Value, result: &Result<Value, String>) {
        let path = args["path"].as_str().unwrap_or(".");
        let offset = args["offset"]
            .as_u64()
            .map(|n| format!(":{n}"))
            .unwrap_or_default();
        let status = match result {
            Ok(v) => {
                self.reads += usize::from(name == "read");
                if v["truncated"] == true {
                    self.truncated = true;
                    "limit"
                } else {
                    "ok"
                }
            }
            Err(_) => {
                self.errors += 1;
                "failed"
            }
        };
        self.trace.push(format!("{name} {path}{offset} · {status}"));
    }
}

#[async_trait]
impl Tool for Program {
    fn available(&self) -> bool {
        ptc::available()
    }

    fn name(&self) -> &str {
        PTC_TOOL
    }
    fn exposure(&self) -> &str {
        "inline"
    }
    fn description(&self) -> &str {
        &self.description
    }
    fn description_in(&self, settings: oven_proto::PermissionSettings, ask: bool) -> &str {
        if settings.commands_available(crate::sandbox_status(), ask) {
            &self.description
        } else {
            &self.description[..self.without_commands]
        }
    }
    fn schema(&self) -> Arc<Value> {
        self.schema.clone()
    }
    fn caps(&self) -> ToolCaps {
        ToolCaps {
            exclusive: true,
            ..Default::default()
        }
    }
    fn view(&self, input: &Value) -> ToolView {
        super::view::present_tool(self.name(), input)
    }
    async fn run(&self, args: &Value, cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let code = args["code"].as_str().ok_or("expected code string")?;
        #[cfg(windows)]
        let cx = {
            let consent = ptc::ProcessConsent::read()
                .map_err(|_| "PTC authorization is no longer available")?;
            cx.for_ptc(move || consent.valid())
        };
        #[cfg(windows)]
        let cx = &cx;
        let mut allowed: Vec<_> = self
            .functions
            .iter()
            .filter_map(|&(name, op)| cx.ptc_allows(gate(op.name())).then_some(name))
            .collect();
        if allowed.is_empty() {
            return Err("PTC reads unavailable for this step".into());
        }
        let apply = self.apply.as_ref().filter(|_| {
            ["file_read", "file_edit", APPLY_EDITS]
                .iter()
                .all(|name| cx.ptc_allows(name))
        });
        if apply.is_some() {
            allowed.push("proposeEdits");
        }
        let local = apply.map(Apply::isolated);
        if local.is_some() {
            allowed.push("applyEdits");
        }
        if self.create.is_some() && cx.ptc_allows("file_write") {
            allowed.push("createFile");
        }
        if self.shell.is_some() && cx.ptc_allows("bash") {
            allowed.push("bash");
        }
        let record = Mutex::new(Record::default());
        let cancel = cx.cancellation.child_token();
        let _guard = cancel.clone().drop_guard();
        let ws = self.workspace.clone().with_scan_budget(64 * 1024 * 1024);
        let host = Host(cx);
        let request = async |name: String, mut args: Value| {
            if matches!(name.as_str(), "createFile" | "bash") {
                record.lock().unwrap().scope = None;
                let result = self.effect(cx, &name, &args, &record).await;
                record.lock().unwrap().finish(&name, &args, &result);
                return result;
            }
            if matches!(name.as_str(), "proposeEdits" | "applyEdits") {
                let handler = local.as_ref().ok_or("edit operation unavailable")?;
                let result = handler.dispatch(cx, &name, &mut args, &record).await;
                record.lock().unwrap().finish(&name, &args, &result);
                return result;
            }
            let scoped = name == "glob"
                && args
                    .as_object_mut()
                    .and_then(|v| v.remove("replacement_scope"))
                    == Some(Value::Bool(true));
            let result = match normalize(&name, &mut args) {
                Ok((op, clamped)) => ws.invoke(&host, op, &args, &cancel).await.map(|mut v| {
                    if clamped {
                        v["clamped"] = json!(true);
                    }
                    if op == Operation::Read && v.get("truncated").is_none() {
                        v["truncated"] = json!(false);
                    }
                    v
                }),
                Err(e) => Err(e),
            }
            .map_err(|error| {
                let params = args.to_string();
                let preview = &params[..params.floor_char_boundary(256)];
                format!("{name}({preview}): {error}")
            });
            let mut log = record.lock().unwrap();
            if scoped {
                log.scoped_glob(&args, &result);
            }
            if name == "read"
                && result.is_ok()
                && let Some(path) = args["path"].as_str()
            {
                let mut seen = self.seen.lock().unwrap();
                if seen.as_ref().is_none_or(|(id, _)| *id != cx.turn_id) {
                    *seen = Some((cx.turn_id, HashSet::new()));
                }
                let paths = &mut seen.as_mut().unwrap().1;
                log.repeated_reads += usize::from(!paths.insert(path.to_owned()));
            }
            log.finish(&name, &args, &result);
            result
        };
        let outcome = tokio::select! {
            biased;
            _ = cx.ptc_cancelled() => return Err(AgentError::cancelled()),
            value = ptc::run(code, &allowed, request) => value
        };
        let r = record.into_inner().unwrap();
        let (value, truncated, program_error) = match outcome {
            Ok(result) => (result.value, result.truncated, None),
            Err(e) if r.receipt.is_some() || !r.effects.is_empty() => (Value::Null, false, Some(e)),
            Err(e) => {
                return Err(AgentError::new(format!(
                    "{e} ({} calls, {} errors)",
                    r.trace.len(),
                    r.errors
                )));
            }
        };
        let detail = format!("{code}\n\n{}{}", r.trace.join("\n"), r.edit_detail);
        Ok(ToolOutcome {
            output: r.output(value, truncated, program_error),
            detail: Some(detail),
            ..Default::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{Record, ToolOutcome};
    use serde_json::{Value, json};

    #[test]
    fn scope_confirmation_requires_the_entire_discovered_set() {
        let args = json!({"pattern":"*.rs"});
        let complete = json!({"matches":["a.rs","b.rs"], "truncated":false});
        let mut record = Record::default();
        let mut data = json!({"requested":2,"verified":2,"failed":[],
            "changes":[{"paths":["a.rs","other.rs"]}]});
        record.scoped_glob(&args, &Ok(complete.clone()));
        record.confirm_scope(&mut data);
        assert_eq!(data["scopeComplete"], false);
        data["changes"][0]["paths"] = json!(["a.rs"]);
        data["verified"] = json!(1);
        data["failed"] = json!([{"path":"b.rs","written":false}]);
        record.scoped_glob(&args, &Ok(complete));
        record.confirm_scope(&mut data);
        assert_eq!(data["matched"], 2);
        assert_eq!(data["modified"], 1);
        assert_eq!(data["scopeComplete"], false);
        let mut untrusted = json!({"changes":[]});
        record.scoped_glob(&args, &Ok(json!({"matches":["a.rs"],"truncated":true})));
        record.confirm_scope(&mut untrusted);
        assert!(untrusted.get("scopeComplete").is_none());
    }

    #[test]
    fn preserve_receipt_when_combined_result_exceeds_history_cap() {
        let record = Record {
            receipt: Some(
                json!({"verified":1,"changes":[{"paths":["one"],"old_string":"before","new_string":"b".repeat(32700)}]}),
            ),
            ..Record::default()
        };
        let output = record.output(json!("x".repeat(32760)), false, None);
        assert!(output.len() <= ToolOutcome::MAX_OUTPUT_BYTES);
        let data: Value = serde_json::from_str(&output).unwrap();
        assert!(data["result"].is_null());
        assert_eq!(data["execution"]["truncated"], true);
        assert_eq!(data["execution"]["apply"]["verified"], 1);
        assert_eq!(data["changes"][0]["paths"][0], "one");
    }
}
