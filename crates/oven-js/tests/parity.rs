use oven_js::tools::{Profile, Tool};
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn builtins_match_defaults() {
    let profile = Profile {
        defaults: true,
        source: "".into(),
    };
    let p: oven_js::profile::Profile =
        serde_json::from_value(profile.declarations().unwrap()).unwrap();
    let golden: Value = serde_json::from_str(include_str!("tools.json")).unwrap();
    let cases = [
        (
            "file_read",
            json!({"path":"x"}),
            json!({"path":"x","lines":["one\n","中"],"offset":1}),
        ),
        (
            "file_write",
            json!({"path":"x","content":"一"}),
            json!({"path":"x","bytes":3}),
        ),
        (
            "file_edit",
            json!({"path":"x","edit":[{"old_string":"一","new_string":"😀"}]}),
            json!({"path":"x","content":"a\n一","version":"v1"}),
        ),
        (
            "glob",
            json!({"pattern":"*"}),
            json!({"matches":["b","a"],"limit":2}),
        ),
        (
            "grep",
            json!({"pattern":"x"}),
            json!({"matches":[{"line":1,"path":"x","text":"foo"}],"limit":3}),
        ),
        (
            "bash",
            json!({"command":"test"}),
            json!({"stdout":"ok","stderr":"warn","code":1}),
        ),
        (
            "web_fetch",
            json!({"url":"https://example.org"}),
            json!({"body":"<h1>test</h1><p>A &amp; B</p>","content_type":"text/html"}),
        ),
        (
            "answer",
            json!({"question":" Q "}),
            json!({"kind":"answered","answer":"ok"}),
        ),
        (
            "todo_write",
            json!({"todos":[]}),
            json!([{"status":"completed"}]),
        ),
        ("skill_read", json!({"skill_id":"x"}), json!("test")),
        (
            "memory_list",
            json!({"scope":"user"}),
            json!({"entries":[{"path":"x","count":2}]}),
        ),
        ("memory_search", json!({"query":"x"}), json!([])),
        (
            "memory_read",
            json!({"scope":"user","id":"x"}),
            json!({"kind":"fact","body":"x","related":[],"tags":["one"]}),
        ),
        (
            "memory_write",
            json!({"scope":"user","id":"x","kind":"fact","description":"x","body":"y"}),
            json!({"similar":[]}),
        ),
        (
            "memory_forget",
            json!({"scope":"user","id":"x"}),
            Value::Null,
        ),
        (
            "task",
            json!({"description":"test","prompt":"review"}),
            json!({"name":"t","progress":"done","report":"ok"}),
        ),
        (
            "task_output",
            json!({}),
            json!([{"name":"t","progress":"done","report":"ok"}]),
        ),
        (
            "watch",
            json!({"event":"change","path":"report.txt"}),
            json!("Watch #1 started"),
        ),
        (
            "list_models",
            json!({}),
            json!([{"slug":"m","context":100,"output":0}]),
        ),
    ];
    assert_eq!(cases.len(), p.tools.len());
    assert_eq!(cases.len(), oven_js::bundled::DEFINITIONS.len());
    for (name, args, reply) in cases {
        let view: Value = oven_js::bundled::inspect(name, "view", &args, true, &json!({})).unwrap();
        assert!(view["summary"].is_string(), "{name}");
        assert!(view["collapse"].is_boolean(), "{name}");
        let ctx = json!({"mode":"agent","roles":[{"name":"general"}]});
        let cancel = CancellationToken::new();
        let mut actual = vec![];
        let b = Tool {
            profile: &profile,
            name,
            source: name,
            render: false,
        }
        .execute(&args, &ctx, &cancel, |op, data| {
            actual.push((op, data));
            std::future::ready(Ok(reply.clone()))
        })
        .await
        .unwrap_or_else(|e| panic!("{name} js: {e}"));
        assert_eq!(golden[name], json!([b, actual]), "{name}");
    }
}

#[tokio::test]
async fn profile_limit_and_cancellation() {
    let p = Profile {
        defaults: false,
        source:
            r#"oven.registerTool({name:"probe",operations:["fs.stat"],parameters:{type:"object"},
 async execute(){for(let i=0;i<33;i++) await oven.fs.stat(".");return "bad"}})"#
                .into(),
    };
    let tool = Tool {
        profile: &p,
        name: "probe",
        source: "script",
        render: false,
    };
    for limit in [0, 1, 32] {
        let token = CancellationToken::new();
        if limit == 0 {
            token.cancel()
        }
        let mut calls = 0;
        let error = tool
            .execute(&json!({}), &json!({}), &token, |_, _| {
                calls += 1;
                if limit == 1 {
                    token.cancel()
                }
                std::future::ready(Ok(Value::Null))
            })
            .await
            .unwrap_err();
        assert_eq!(calls, limit);
        assert_eq!(
            error,
            if limit == 32 {
                "host request limit exceeded"
            } else {
                "cancelled"
            }
        );
    }
}

#[test]
fn checklist_matches_defaults() {
    use oven_plugin::checklist::{Checklist, Phase, Policy};
    let defaults = oven_js::profile::load(true, "")
        .unwrap()
        .checklist
        .clone()
        .unwrap();
    for phase in [Phase::Begin, Phase::Request, Phase::Accepted, Phase::Round] {
        for misses in [0, 4, 5, 255] {
            for changed in [false, true] {
                let state = || Checklist {
                    phase,
                    mode: "plan",
                    misses,
                    nonempty: true,
                    finished: true,
                    changed,
                };
                let a = defaults.evaluate(state());
                let count = match (phase, changed) {
                    (Phase::Round, true) => 0,
                    (Phase::Round, false) => misses.saturating_add(1),
                    _ => misses,
                };
                let due = count >= 5;
                assert_eq!(
                    a.misses,
                    if due && matches!(phase, Phase::Accepted) {
                        0
                    } else {
                        count
                    }
                );
                assert_eq!(
                    (a.reminder.is_some(), a.show, a.dismiss),
                    (due, changed, true)
                );
            }
        }
    }
}
