//! Exercise the actual model protocol and subprocess in the same executable.
use oven_app::{
    AgentEvent, AgentMode, App, AppBuilder, AppEventKind, PtcIsolation, ToolEvent,
    config::AppConfig,
    init_plugin_processes,
    ptc::{self, Isolation},
};
use serde_json::{Value, json};
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
};
use wiremock::{Mock, MockServer, ResponseTemplate, matchers::path};

#[path = "../../../tests/ptc_home.rs"]
mod ptc_home;

fn main() {
    init_plugin_processes();
    if (oven_js::ptc::SUPPORTED || cfg!(windows)) && ptc_home::enter() {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                session().await;
                tokio::time::timeout(std::time::Duration::from_secs(20), limited())
                    .await
                    .expect("limited command review did not settle");
                if oven_js::ptc::SUPPORTED {
                    if oven_host::probe_mxc().await.is_ok() {
                        batch().await;
                        println!("MXC_PTC_BATCH_VERIFIED");
                    }
                    single().await;
                }
            });
    }
}

fn call(name: &str, arguments: Value) -> Value {
    json!({"tool_calls":[{"function":{"name":name,"arguments":arguments}}]})
}

fn declares(request: &Value, name: &str) -> bool {
    request["tools"]
        .as_array()
        .unwrap()
        .iter()
        .any(|t| t["function"]["name"] == name)
}

async fn switch_while_running(app: &App) {
    app.set_mode(AgentMode::Ptc).await.unwrap();
    let mut events = app.subscribe();
    let monitor = async {
        while let Some(event) = events.recv().await {
            let AppEventKind::Agent(env) = &event.kind else {
                continue;
            };
            if let AgentEvent::Tool(ToolEvent::Started { name, .. }) = &env.event
                && name == "run_code"
            {
                app.set_mode(AgentMode::Agent).await.unwrap();
                return;
            }
        }
        panic!("worker not observed");
    };
    let (reply, ()) = tokio::time::timeout(std::time::Duration::from_secs(8), async {
        tokio::join!(app.prompt("switch"), monitor)
    })
    .await
    .unwrap();
    assert!(reply.is_err() || reply.unwrap().is_empty());
    assert_eq!(app.state().levels.mode, AgentMode::Agent);
    // A restricted mode switch cancels the entire old turn.
    assert_eq!(app.prompt("continue").await.unwrap(), "switched");
}

fn last_tool(request: &Value) -> &str {
    request["messages"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|m| m["role"] == "tool")
        .unwrap()["content"]
        .as_str()
        .unwrap()
}

async fn session() {
    let server = MockServer::start().await;
    let tmp = tempfile::tempdir().unwrap();
    let project = tmp.path().join("project");
    fs::create_dir(&project).unwrap();
    let root = project.as_path();
    fs::write(tmp.path().join("outside"), "private").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink("../outside", root.join("link")).unwrap();
    fs::create_dir(root.join("nested")).unwrap();
    for i in 0..201 {
        fs::write(root.join(format!("nested/{i}.log")), "match").unwrap();
    }
    fs::write(root.join("a.txt"), "internal marker\nE42\n").unwrap();
    fs::write(root.join("b.txt"), "internal marker\npass\n").unwrap();
    let index = AtomicUsize::new(0);
    let replies = [
        call(
            "run_code",
            json!({"code":r#"
            const hits=await grep("^internal",{include:"*.txt"});
            const records=await Promise.all(hits.matches.map(m=>read(m.path,{offset:m.line+1,limit:1})));
            return records.filter(r=>r.lines[0].startsWith("E")).map(r=>[r.path,r.offset,r.lines[0].trim()]);
        "#}),
        ),
        call(
            "run_code",
            json!({"code":"return await editFile('a.txt','E42','fixed')"}),
        ),
        json!({"content":"fixed"}),
        call("file_write", json!({"path":"forbidden","content":"no"})),
        call(
            "run_code",
            json!({"code":r#"
            const [dir, info, g, hits] = await Promise.all([
              list(".",{limit:200}), stat("a.txt"), glob("*.txt",{limit:500}),
              grep("fixed",{include:"*.txt",limit:500})]);
            const [entries, paths, rows] = await Promise.all([
              list("nested",{limit:500}),glob("nested/*.log",{limit:500}),
              grep("match",{path:"nested",limit:500})]);
            if (!entries.truncated || !paths.truncated || !rows.truncated) throw Error("missing truncation");
            if (!dir.clamped || !g.clamped || !hits.clamped) throw Error("missing clamp");
            const files = dir.entries.filter(e=>e.is_file).map(e=>e.path);
            await readMany(files);
            const [a,b,c,d] = await readMany(["../outside","link","nested",...files],{offset:2,limit:1});
            return [typeof write, typeof fetch, typeof oven, info.is_file,
                    dir.entries.some(e=>e.is_dir && e.name==="nested"),
                    dir.truncated, g.truncated, hits.truncated, hits.matches.length,
                    entries.entries.length, paths.matches.length, rows.matches.length,
                    !!a.error, !!b.error, c.error.includes("read("), d.lines[0].trim()];
        "#}),
        ),
        json!({"content":"restricted"}),
        call("run_code", json!({"code":"return 'not allowed'"})),
        json!({"content":"agent"}),
        call("run_code", json!({"code":"while(true){}"})),
        json!({"content":"switched"}),
        call(
            "run_code",
            json!({"code":"const n = 0;\nreturn await grep('mark',{limit:n})"}),
        ),
        call("run_code", json!({"code":"return 'x'.repeat(40000)"})),
        json!({"content":"diagnosed"}),
    ];
    Mock::given(path("/api/chat"))
        .respond_with(move |_: &wiremock::Request| {
            let message = &replies[index.fetch_add(1, Ordering::Relaxed)];
            ResponseTemplate::new(200).set_body_json(
                json!({"model":"local","message":message,"done":true,"done_reason":"stop"}),
            )
        })
        .mount(&server)
        .await;
    let cfg: AppConfig = toml::from_str(&format!(
        r#"
active="ollama"
[providers.ollama]
model="local"
base_url="{}/api"
protocol="ollama"
"#,
        server.uri()
    ))
    .unwrap();
    assert_eq!(ptc::configured().unwrap(), Isolation::Auto);
    if cfg!(windows) {
        for isolation in [None, Some(Isolation::Process)] {
            let mut supplied = cfg.clone();
            supplied.ptc = isolation.map(|isolation| ptc::Settings { isolation });
            let app = AppBuilder::new(root)
                .with_config(supplied)
                .await
                .open()
                .await
                .unwrap();
            assert_eq!(app.state().levels.ptc_isolation, None);
            assert!(!app.state().modes.contains(&AgentMode::Ptc));
            assert!(app.set_mode(AgentMode::Ptc).await.is_err());
            app.shutdown().await;
        }
        println!("PTC_PROCESS_DEFAULT_DENIAL_VERIFIED");
    }
    ptc::set_isolation(Isolation::Process).unwrap();
    let consent = oven_js::ptc::ProcessConsent::read().unwrap();
    ptc::set_isolation(Isolation::Required).unwrap();
    ptc::set_isolation(Isolation::Process).unwrap();
    assert!(!consent.valid());
    assert!(oven_js::ptc::ProcessConsent::read().unwrap().valid());
    let builder = AppBuilder::new(root).with_config(cfg.clone()).await;
    let app = builder.open().await.unwrap();
    let actual = if oven_js::ptc::SUPPORTED {
        PtcIsolation::System
    } else {
        PtcIsolation::Process
    };
    assert_eq!(app.state().levels.ptc_isolation, Some(actual));
    assert_eq!(app.state().levels.mode, AgentMode::Agent);
    app.set_mode(AgentMode::Ptc).await.unwrap();
    app.submit(app.classify("/plan on")).await.unwrap();
    app.watch_state()
        .wait_for(|s| s.levels.planning && s.levels.phase.is_idle())
        .await
        .unwrap();
    assert_eq!(app.prompt("fix").await.unwrap(), "fixed");
    assert_eq!(
        fs::read_to_string(root.join("a.txt")).unwrap(),
        "internal marker\nfixed\n"
    );
    app.set_mode(AgentMode::Ask).await.unwrap();
    assert!(app.state().levels.ask_restricted);
    assert_eq!(app.state().levels.mode, AgentMode::Ptc);
    assert_eq!(app.prompt("check").await.unwrap(), "restricted");
    assert!(!root.join("forbidden").exists());
    app.set_mode(AgentMode::Agent).await.unwrap();
    assert!(app.state().levels.ask_restricted);
    assert!(app.state().levels.planning);
    app.submit(app.classify("/ask off")).await.unwrap();
    app.watch_state()
        .wait_for(|s| !s.levels.ask_restricted && s.levels.phase.is_idle())
        .await
        .unwrap();
    app.submit(app.classify("/plan off")).await.unwrap();
    app.watch_state()
        .wait_for(|s| !s.levels.planning && s.levels.phase.is_idle())
        .await
        .unwrap();
    assert_eq!(app.prompt("again").await.unwrap(), "agent");
    switch_while_running(&app).await;
    app.set_mode(AgentMode::Ptc).await.unwrap();
    assert_eq!(app.prompt("diagnose").await.unwrap(), "diagnosed");
    if cfg!(windows) {
        ptc::set_isolation(Isolation::Required).unwrap();
        app.submit(app.classify("/mode")).await.unwrap();
        app.watch_state()
            .wait_for(|state| state.levels.ptc_isolation.is_none())
            .await
            .unwrap();
        assert_eq!(app.state().levels.mode, AgentMode::Agent);
        assert!(app.set_mode(AgentMode::Ptc).await.is_err());
        assert_eq!(app.state().levels.ptc_isolation, None);
        assert!(!app.state().modes.contains(&AgentMode::Ptc));
        ptc::set_isolation(Isolation::Process).unwrap();
        assert!(app.set_mode(AgentMode::Ptc).await.is_err());
        println!("PTC_PROCESS_REVOCATION_VERIFIED");
    }
    app.shutdown().await;
    let requests: Vec<Value> = server
        .received_requests()
        .await
        .unwrap()
        .iter()
        .filter(|r| r.url.path() == "/api/chat")
        .map(|r| r.body_json().unwrap())
        .collect();
    assert_eq!(requests.len(), 13);
    let error = last_tool(&requests[11]);
    for fragment in [
        "JS line 2",
        "grep(",
        "mark",
        "limit must be a positive integer",
    ] {
        assert!(error.contains(fragment), "{error}");
    }
    let preview: Value = serde_json::from_str(last_tool(&requests[12])).unwrap();
    assert_eq!(preview["execution"]["truncated"], true);
    assert_eq!(preview["result"]["bytes"], 40002);
    assert_eq!(preview["execution"]["errors"], 0);
    let declaration = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["function"]["name"] == "run_code")
        .unwrap();
    let description = declaration["function"]["description"].as_str().unwrap();
    assert!(description.contains("readMany") && description.contains("Omit options"));
    assert!(!description.contains("limit=all"));
    assert!(declares(&requests[8], "run_code"));
    assert!(!declares(&requests[9], "run_code"));
    assert_eq!(requests[0]["tools"].as_array().unwrap().len(), 1);
    assert!(declares(&requests[0], "run_code"));
    let messages = requests[1]["messages"].to_string();
    assert!(!messages.contains("internal marker"));
    assert!(messages.contains("E42"));
    assert!(!declares(&requests[0], "apply_edits"));
    assert!(!declares(&requests[3], "apply_edits"));
    assert!(!declares(&requests[6], "apply_edits"));
    assert!(!declares(&requests[3], "file_write"));
    assert!(declares(&requests[3], "run_code"));
    let data: Value = serde_json::from_str(last_tool(&requests[5])).unwrap();
    assert_eq!(
        data["execution"],
        json!({"calls":14,"reads":4,"repeated_reads":2,"errors":3,"truncated":true})
    );
    assert_eq!(
        data["result"],
        json!([
            "undefined",
            "undefined",
            "undefined",
            true,
            true,
            false,
            false,
            false,
            1,
            100,
            100,
            200,
            true,
            true,
            true,
            "fixed"
        ])
    );
    assert!(!declares(&requests[6], "run_code"));
    assert!(!declares(&requests[6], "todo_write"));
    assert!(declares(&requests[6], "file_read"));
    assert!(declares(&requests[6], "file_write"));
    for disabled in [
        vec!["file_read".into(), "grep".into(), "glob".into()],
        vec!["run_code".into()],
    ] {
        let mut cfg = cfg.clone();
        cfg.runtime.disable_tools = disabled;
        let app = AppBuilder::new(root)
            .with_config(cfg)
            .await
            .open()
            .await
            .unwrap();
        assert_eq!(app.state().levels.ptc_isolation, None);
        assert!(app.set_mode(AgentMode::Ptc).await.is_err());
        app.shutdown().await;
    }
    if cfg!(windows) {
        println!("PTC_PROCESS_APP_VERIFIED");
    }
}

async fn limited() {
    use oven_app::{
        ApprovalDecision, ApprovalScope, UserResponse,
        trust::{Environment, Project},
    };
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("a.txt"), "before").unwrap();
    Project::open(root)
        .unwrap()
        .remember(Environment::Limited)
        .unwrap();
    let server = MockServer::start().await;
    let index = AtomicUsize::new(0);
    Mock::given(path("/api/chat"))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = request.body_json().unwrap();
            let message = match index.fetch_add(1, Ordering::Relaxed) {
                0 => call(
                    "run_code",
                    json!({"code":r#"
                    await editFile("a.txt","before","after","echo ok > approved.txt");
                    return await bash("echo no > denied.txt");
                "#}),
                ),
                1 => json!({"content":"done"}),
                2 => {
                    assert!(declares(&body, "run_code"));
                    let description = body["tools"][0]["function"]["description"]
                        .as_str()
                        .unwrap();
                    assert!(
                        !description.contains("await bash")
                            && !description.contains("test command")
                    );
                    call("run_code", json!({"code":"return typeof bash;"}))
                }
                3 => {
                    assert!(last_tool(&body).contains("undefined"));
                    json!({"content":"files only"})
                }
                _ => panic!("extra call"),
            };
            ResponseTemplate::new(200).set_body_json(
                json!({"model":"local","message":message,"done":true,"done_reason":"stop"}),
            )
        })
        .mount(&server)
        .await;
    let cfg = toml::from_str(&format!(
        "active='ollama'\n[providers.ollama]\nmodel='local'\nbase_url='{}/api'\nprotocol='ollama'",
        server.uri()
    ))
    .unwrap();
    let app = AppBuilder::interactive(root, Environment::Limited)
        .with_config(cfg)
        .await
        .open()
        .await
        .unwrap();
    app.set_mode(AgentMode::Ptc).await.unwrap();
    app.submit(app.classify("edit and test")).await.unwrap();
    let mut states = app.watch_state();
    for (command, answer) in [
        ("echo ok > approved.txt", ApprovalDecision::ConfirmHostOnce),
        ("echo no > denied.txt", ApprovalDecision::Rejected),
    ] {
        let pending = states
            .wait_for(|s| s.pending_request.is_some())
            .await
            .unwrap()
            .pending_request
            .clone();
        let Some((
            _,
            AgentEvent::Tool(ToolEvent::ApprovalRequested {
                request_id,
                spec: Some(spec),
                view,
                ..
            }),
        )) = pending
        else {
            panic!("expected a command review")
        };
        assert_eq!(spec.scope, ApprovalScope::HostOnce);
        assert_eq!(view.summary, format!("run {command}"));
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "after");
        assert_eq!(
            root.join("approved.txt").exists(),
            answer == ApprovalDecision::Rejected
        );
        assert!(!root.join("denied.txt").exists());
        assert!(
            app.respond(request_id, UserResponse::Approval(answer))
                .await
        );
    }
    states.wait_for(|s| s.levels.phase.is_idle()).await.unwrap();
    assert!(!root.join("denied.txt").exists());
    assert_eq!(app.prompt("unattended").await.unwrap(), "files only");
    app.shutdown().await;
}

async fn batch() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_owned();
    for i in 0..100 {
        fs::write(root.join(format!("{i}.rs")), "fn old() {}\n").unwrap();
    }
    let server = MockServer::start().await;
    let index = AtomicUsize::new(0);
    Mock::given(path("/api/chat"))
        .respond_with(move |request: &wiremock::Request| {
            let body: Value = request.body_json().unwrap();
            let message = match index.fetch_add(1, Ordering::Relaxed) {
                0 => call("run_code",json!({"code":r#"
                    const {matches} = await glob('*.rs');
                    const p = await proposeEdits(matches.map(path=>({path,old_string:'old()',new_string:'new()'})));
                    await bash("echo external > 99.rs");
                    return await applyEdits(p);
                "#})),
                1 => {
                    let data: Value = serde_json::from_str(last_tool(&body)).unwrap();
                    assert!(data["execution"]["program_error"].as_str().unwrap().contains("stale proposal"), "{data}");
                    assert!(data["execution"].get("apply").is_none());
                    json!({"content":"conflict"})
                }
                2 => call("run_code",json!({"code":r#"
                    const {matches} = await glob('*.rs');
                    return await editFiles(matches.map(path=>({path,old:'old()',new:'new()'})), "echo tested");
                "#})),
                3 => {
                    let data: Value = serde_json::from_str(last_tool(&body)).unwrap();
                    assert_eq!(data["execution"]["apply"]["verified"],100);
                    assert_eq!(data["result"]["test"]["exitCode"],0);
                    assert!(data.get("changes").is_none());
                    json!({"content":"verified"})
                }
                _ => panic!("extra call"),
            };
            ResponseTemplate::new(200).set_body_json(json!({"model":"local","message":message,"done":true,"done_reason":"stop"}))
        })
        .mount(&server).await;
    let cfg: AppConfig = toml::from_str(&format!(
        r#"
active="ollama"
[providers.ollama]
model="local"
base_url="{}/api"
protocol="ollama"
"#,
        server.uri()
    ))
    .unwrap();
    let app = AppBuilder::new(&root)
        .with_config(cfg)
        .await
        .open()
        .await
        .unwrap();
    app.set_mode(AgentMode::Ptc).await.unwrap();
    {
        assert_eq!(
            app.state().levels.permissions.settings.profile,
            oven_app::PermissionProfile::Workspace
        );
    }
    assert_eq!(app.prompt("batch conflict").await.unwrap(), "conflict");
    for i in 0..99 {
        assert_eq!(
            fs::read_to_string(root.join(format!("{i}.rs"))).unwrap(),
            "fn old() {}\n"
        );
    }
    assert_eq!(
        fs::read_to_string(root.join("99.rs")).unwrap(),
        "external\n"
    );
    fs::write(root.join("99.rs"), "fn old() {}\n").unwrap();
    let mut events = app.subscribe();
    assert_eq!(app.prompt("batch").await.unwrap(), "verified");
    let mut full_receipt = false;
    while let Ok(event) = events.try_recv() {
        if let AppEventKind::Agent(env) = &event.kind
            && let AgentEvent::Tool(ToolEvent::Finished { name, result, .. }) = &env.event
            && name == "run_code"
        {
            let data: Value = serde_json::from_str(result.output()).unwrap();
            assert_eq!(data["changes"][0]["paths"].as_array().unwrap().len(), 100);
            full_receipt = true;
        }
    }
    assert!(full_receipt);
    for i in 0..100 {
        assert_eq!(
            fs::read_to_string(root.join(format!("{i}.rs"))).unwrap(),
            "fn new() {}\n"
        );
    }
    app.shutdown().await;
}

fn single_reply(i: usize, body: &Value) -> Value {
    let code = |source: &str| call("run_code", json!({"code":source}));
    if i < 20 {
        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
        assert!(declares(body, "run_code"));
    }
    match i {
        0 => code("return await replaceInFiles({glob:'*.rs',old:'old()',new:'new()'});"),
        1 => {
            let result: Value = serde_json::from_str(last_tool(body)).unwrap();
            let receipt = &result["execution"]["apply"];
            assert_eq!(receipt["verified"], 100);
            assert_eq!(receipt["matched"], 100);
            assert_eq!(receipt["modified"], 100);
            assert_eq!(receipt["glob"], "*.rs");
            assert_eq!(receipt["scopeComplete"], true);
            assert!(result.get("changes").is_none());
            assert!(result.get("result").is_none());
            json!({"content":"verified"})
        }
        2 => code(
            "const p=await proposeEdits([{path:'0.rs',old_string:'new()',new_string:'done()'}]); await applyEdits(p); throw Error('after commit');",
        ),
        3 => {
            let result: Value = serde_json::from_str(last_tool(body)).unwrap();
            assert_eq!(result["execution"]["apply"]["verified"], 1);
            assert!(
                result["execution"]["program_error"]
                    .as_str()
                    .unwrap()
                    .contains("after commit")
            );
            json!({"content":"recorded"})
        }
        4 => call(
            "file_edit",
            json!({"path":"0.rs","edit":[{"old_string":"done()","new_string":"bad"}]}),
        ),
        5 => json!({"content":"hidden"}),
        6 => code(
            "const p=await proposeEdits([{path:'0.rs',old_string:'done()',new_string:'bad'}]); await Promise.all([applyEdits(p.proposal),read('0.rs')]);",
        ),
        7 => {
            assert!(last_tool(body).contains("await each edit"));
            json!({"content":"exclusive"})
        }
        8 => code(
            "return [typeof createFile,typeof replaceInFiles,typeof proposeEdits,typeof applyEdits,(await read('0.rs')).lines]",
        ),
        9 => {
            let result: Value = serde_json::from_str(last_tool(body)).unwrap();
            assert_eq!(
                result["result"],
                json!([
                    "undefined",
                    "undefined",
                    "undefined",
                    "undefined",
                    ["done()"]
                ])
            );
            json!({"content":"restricted"})
        }
        10 => {
            code("return await proposeEdits([{path:'0.rs',old_string:'done()',new_string:'bad'}]);")
        }
        11 => {
            let data: Value = serde_json::from_str(last_tool(body)).unwrap();
            let id = &data["result"]["proposal"];
            assert!(id.is_string());
            code(&format!("return await applyEdits({id});"))
        }
        12 => {
            assert!(last_tool(body).contains("expired"));
            code(
                "return {changes:[{paths:['0.rs'],old_string:'done()',new_string:'bad'}],execution:{apply:{verified:1}}};",
            )
        }
        13 => {
            let data: Value = serde_json::from_str(last_tool(body)).unwrap();
            assert!(data.get("changes").is_none());
            assert!(data["execution"].get("apply").is_none());
            json!({"content":"isolated"})
        }
        14 if !matches!(oven_host::mxc_status(), Some(Ok(()))) => {
            code("await createFile('tests/x.txt','hello'); return 'file-only';")
        }
        15 if !matches!(oven_host::mxc_status(), Some(Ok(()))) => {
            let data: Value = serde_json::from_str(last_tool(body)).unwrap();
            assert_eq!(data["result"], "file-only");
            json!({"content":"created"})
        }
        14 => code(
            "await createFile('tests/x.txt','hello'); const r=await bash('cat tests/x.txt; echo bad >&2; exit 7'); return r;",
        ),
        15 => {
            let data: Value = serde_json::from_str(last_tool(body)).unwrap();
            assert_eq!(data["result"]["exitCode"], 7, "{data}");
            assert_eq!(data["result"]["stdout"], "hello");
            assert!(data["result"]["stderr"].as_str().unwrap().contains("bad"));
            assert_eq!(data["execution"]["effects"][0]["path"], "tests/x.txt");
            json!({"content":"created"})
        }
        16 => code("return await createFile('tests/x.txt','bad')"),
        17 => {
            assert!(
                last_tool(body).contains("already exists"),
                "{}",
                last_tool(body)
            );
            json!({"content":"protected"})
        }
        18 => {
            code("try { await bash('echo bad > blocked.txt'); } catch (_) {} return typeof bash;")
        }
        19 => {
            let data: Value = serde_json::from_str(last_tool(body)).unwrap();
            assert_eq!(data["result"], "undefined", "{data}");
            assert!(
                data["execution"]["effects"]
                    .as_array()
                    .is_none_or(Vec::is_empty)
            );
            json!({"content":"blocked"})
        }
        20 => {
            assert!(!declares(body, "run_code"));
            assert!(declares(body, "file_edit"));
            json!({"content":"agent"})
        }
        _ => panic!("extra call"),
    }
}

async fn single() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for i in 0..100 {
        fs::write(root.join(format!("{i}.rs")), "old()").unwrap();
    }
    let server = MockServer::start().await;
    let index = AtomicUsize::new(0);
    Mock::given(path("/api/chat"))
        .respond_with(move |request: &wiremock::Request| {
            let message = single_reply(
                index.fetch_add(1, Ordering::Relaxed),
                &request.body_json().unwrap(),
            );
            ResponseTemplate::new(200).set_body_json(
                json!({"model":"local","message":message,"done":true,"done_reason":"stop"}),
            )
        })
        .mount(&server)
        .await;
    let cfg: AppConfig = toml::from_str(&format!(
        r#"
active="ollama"
[runtime]
discovery="always"
[providers.ollama]
model="local"
base_url="{}/api"
protocol="ollama"
"#,
        server.uri()
    ))
    .unwrap();
    let app = AppBuilder::new(root)
        .with_config(cfg)
        .await
        .open()
        .await
        .unwrap();
    app.set_mode(AgentMode::Ptc).await.unwrap();
    assert_eq!(app.prompt("batch").await.unwrap(), "verified");
    for i in 0..100 {
        assert_eq!(
            fs::read_to_string(root.join(format!("{i}.rs"))).unwrap(),
            "new()"
        );
    }
    for expected in ["recorded", "hidden", "exclusive"] {
        assert_eq!(app.prompt(expected).await.unwrap(), expected);
    }
    app.submit(app.classify("/ask on")).await.unwrap();
    app.watch_state()
        .wait_for(|s| s.levels.ask_restricted && s.levels.phase.is_idle())
        .await
        .unwrap();
    assert_eq!(app.prompt("check").await.unwrap(), "restricted");
    app.submit(app.classify("/ask off")).await.unwrap();
    app.watch_state()
        .wait_for(|s| !s.levels.ask_restricted && s.levels.phase.is_idle())
        .await
        .unwrap();
    assert_eq!(app.prompt("isolate").await.unwrap(), "isolated");
    assert_eq!(app.prompt("create").await.unwrap(), "created");
    assert_eq!(app.prompt("overwrite").await.unwrap(), "protected");
    assert_eq!(
        fs::read_to_string(root.join("tests/x.txt")).unwrap(),
        "hello"
    );
    app.submit(app.classify("/ask on")).await.unwrap();
    app.watch_state()
        .wait_for(|s| s.levels.ask_restricted && s.levels.phase.is_idle())
        .await
        .unwrap();
    assert_eq!(app.prompt("two commands").await.unwrap(), "blocked");
    assert!(app.state().pending_request.is_none());
    assert!(!root.join("blocked.txt").exists());
    app.submit(app.classify("/ask off")).await.unwrap();
    app.watch_state()
        .wait_for(|s| !s.levels.ask_restricted && s.levels.phase.is_idle())
        .await
        .unwrap();
    app.set_mode(AgentMode::Agent).await.unwrap();
    assert_eq!(app.prompt("agent").await.unwrap(), "agent");
    assert_eq!(fs::read_to_string(root.join("0.rs")).unwrap(), "done()");
    app.shutdown().await;
}
