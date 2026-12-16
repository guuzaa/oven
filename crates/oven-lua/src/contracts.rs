//! Contract tests exercise the actual Lua adapters without a network or provider.
use crate::{
    PluginHandle,
    bundled::{DEFINITIONS, Execution, Step},
    host, profile,
};
use oven_plugin::{Host, Instance, Request, Result};
use serde_json::{Value, json};
use std::collections::BTreeSet;

#[test]
fn declarations_cover_the_installed_operations_and_their_fields() {
    let lf = include_str!("../../../runtime/types/oven.lua").replace("\r\n", "\n");
    check_declarations(&lf);
    check_declarations(&lf.replace('\n', "\r\n"));
}

fn check_declarations(declarations: &str) {
    let lua = mlua::Lua::new();
    lua.load(declarations).into_function().unwrap();
    let (api, _) = host::executor_api(&lua, "bundled").unwrap();
    let ids = declarations
        .lines()
        .filter_map(|l| l.strip_prefix("---| \"")?.strip_suffix('"'))
        .collect::<BTreeSet<_>>();
    let mut installed = BTreeSet::new();
    for item in api.pairs::<String, mlua::Value>() {
        let (group, value) = item.unwrap();
        let mlua::Value::Table(methods) = value else {
            continue;
        };
        let prefix = format!("---@field {group} Oven");
        let class = declarations
            .lines()
            .find_map(|line| line.strip_prefix(&prefix))
            .unwrap_or_else(|| panic!("missing declaration for oven.{group}"));
        let header = format!("---@class Oven{class}");
        let mut lines = declarations.lines();
        assert!(lines.any(|line| line == header), "missing {header}");
        let fields = lines
            .take_while(|line| !line.is_empty())
            .filter_map(|line| line.strip_prefix("---@field ")?.split_once(" fun("))
            .map(|(name, _)| name)
            .collect::<BTreeSet<_>>();
        for method in methods.pairs::<String, mlua::Function>() {
            let (name, _) = method.unwrap();
            assert!(fields.contains(name.as_str()), "{group}.{name}");
            installed.insert(format!("{group}.{name}"));
        }
    }
    let runtime = installed
        .iter()
        .map(String::as_str)
        .collect::<BTreeSet<_>>();
    assert_eq!(ids, runtime);
    for d in DEFINITIONS.values() {
        for op in &d.operations {
            assert!(runtime.contains(op.as_str()), "{op}")
        }
    }
}

struct Echo;
#[async_trait::async_trait]
impl Host for Echo {
    async fn request(&self, req: Request) -> Result<Value> {
        match req {
            Request::Read(name, args) if name == "grep" => Ok(args),
            _ => Err("unsupported read".into()),
        }
    }
}

#[tokio::test]
async fn the_same_search_function_works_in_all_three_environments() {
    let script = r#"
        oven.register_tool({name="probe", parameters={type="object"}, operations={"search.grep"},
            execute=function(args)
                local opts={path="dir"}
                local r=oven.search.grep(args.pattern,opts)
                assert(opts.pattern==nil and opts.line_bytes==nil and opts.limit==nil)
                assert(oven.is_array(oven.array()) and not oven.is_array({}) and oven.null~=nil)
                assert(r.limit==200 and r.line_bytes==200 and r.pattern==args.pattern and r.path=="dir")
                return "ok"
            end})
    "#;
    let args = json!({"pattern":"needle"});
    let expected = json!({"path":"dir","pattern":"needle","limit":200,"line_bytes":200});
    let (_, step) = Execution::start(
        "grep",
        &json!({"pattern":"needle","path":"dir"}),
        &json!({}),
        false,
    )
    .unwrap();
    assert!(matches!(step,Step::Request(op,data) if op=="search.grep" && data==expected));
    let p = profile::load(false, script).unwrap();
    let (call, step) = p.bindings[0]
        .script
        .as_ref()
        .unwrap()
        .start("probe", &args, &json!({}), Default::default())
        .unwrap();
    assert!(matches!(step,Step::Request(op,data) if op=="search.grep" && data==expected));
    assert!(
        matches!(call.resume(&expected,false).unwrap(),Step::Finished(text,None) if text=="ok")
    );
    let source = format!(
        "-- @plugin test\n-- @api 1\n-- @capabilities tool, search\nassert(oven.fs==nil and oven.process==nil and oven.memory==nil)\n{script}"
    );
    let plugin = PluginHandle::load(source, |_| {}).await.unwrap();
    assert_eq!(
        plugin
            .invoke("tool:probe", json!({}), args, &Echo)
            .await
            .unwrap(),
        "ok"
    );
}

#[tokio::test]
async fn plugin_caps_and_profile_session_writes_are_separate() {
    let plugin=PluginHandle::load(r#"-- @plugin test
-- @api 1
-- @capabilities tool, fs
assert(oven.fs.read and oven.fs.stat and oven.fs.list)
assert(not oven.fs.snapshot and not oven.fs.write and not oven.search and not oven.http and not oven.models)
oven.register_tool({name="probe",parameters={type="object"},execute=function() return oven.fs.read("a") end})
"#.into(), |_|{}).await.unwrap();
    let err = plugin
        .invoke("tool:probe", json!({}), json!({}), &Echo)
        .await
        .unwrap_err();
    assert!(err.contains("unsupported read"), "{err}");
    profile::load(false,r#"
        assert(oven.memory.search and oven.agent.reports)
        assert(not oven.agent.spawn and not oven.memory.put and not oven.memory.forget and not oven.ui and not oven.todo)
    "#).unwrap();
}

#[tokio::test]
async fn cancellation_wins_over_a_host_reply_and_stops_the_next_request() {
    use tokio_util::sync::CancellationToken;
    let profile=profile::load(false,r#"
        oven.register_tool({name="probe",parameters={type="object"},operations={"fs.stat","fs.write"},
            execute=function()
                oven.fs.stat("note")
                oven.fs.write("note","unexpected")
                return "unexpected"
            end})
    "#).unwrap();
    for already_cancelled in [false, true] {
        let cancel = CancellationToken::new();
        if already_cancelled {
            cancel.cancel()
        }
        let mut calls = 0;
        let result = crate::execute(
            "probe",
            Some(&profile.bindings[0]),
            &json!({}),
            &json!({}),
            &cancel,
            |op, _| {
                assert_eq!(op, "fs.stat");
                calls += 1;
                cancel.cancel();
                std::future::ready(Ok(json!({})))
            },
        )
        .await;
        assert_eq!(result.unwrap_err(), "cancelled");
        assert_eq!(calls, usize::from(!already_cancelled));
    }
}

#[tokio::test]
async fn errors_are_not_reinterpreted_as_replies_or_retried() {
    for (script, expected) in [
        (
            "local f=oven.fs.read('a') return f.path",
            "host unavailable",
        ),
        ("error('explicit failure')", "explicit failure"),
        (
            "oven.fs.write('a','changed') return 'bad'",
            "undeclared operation fs.write",
        ),
    ] {
        let source = format!(
            r#"oven.register_tool({{name='test',parameters={{type='object'}},operations={{'fs.read'}},execute=function() {script} end}})"#
        );
        let p = profile::load(false, &source).unwrap();
        let mut count = 0;
        let error = crate::execute(
            "test",
            Some(&p.bindings[0]),
            &json!({}),
            &json!({}),
            &Default::default(),
            |op, _| {
                assert_eq!(op, "fs.read");
                count += 1;
                std::future::ready(Err("host unavailable".into()))
            },
        )
        .await
        .unwrap_err();
        assert!(error.contains(expected), "{error}");
        assert_eq!(count, usize::from(expected == "host unavailable"));
    }
}
