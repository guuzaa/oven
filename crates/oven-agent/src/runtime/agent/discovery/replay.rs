use super::*;
use crate::StepOptions;
use serde_json::Value;

struct Fixture {
    name: String,
    group: String,
    keywords: Vec<String>,
    exposure: &'static str,
    schema: Arc<Value>,
}

#[async_trait]
impl Tool for Fixture {
    fn name(&self) -> &str {
        &self.name
    }
    fn description(&self) -> &str {
        "Look up a project record and return the matching entry for the selected workspace."
    }
    fn group(&self) -> String {
        self.group.clone()
    }
    fn schema(&self) -> Arc<Value> {
        self.schema.clone()
    }
    fn keywords(&self) -> &[String] {
        &self.keywords
    }
    fn exposure(&self) -> &str {
        self.exposure
    }
    async fn run(&self, args: &Value, _: &TurnContext) -> Result<ToolOutcome, AgentError> {
        if args["id"] != 42 {
            return Err("bad record id".into());
        }
        Ok(format!("{} matched #42", self.name).into())
    }
}

fn fixture(n: usize) -> Fixture {
    Fixture {
        name: format!("record_{n}"),
        group: if n.is_multiple_of(2) {
            "js:projects"
        } else {
            "mcp:tickets"
        }
        .into(),
        keywords: if n == 2 {
            vec!["项目记录".into()]
        } else {
            vec![]
        },
        exposure: "auto",
        schema: Arc::new(
            json!({"type":"object","properties":{"id":{"type":"integer","description":"Unique identifier of the requested record"},"owner":{"type":"string","description":"Optional workspace owner"}},"required":["id"],"additionalProperties":false}),
        ),
    }
}

fn fixtures(count: usize) -> Vec<Arc<dyn Tool>> {
    (0..count)
        .map(|n| Arc::new(fixture(n)) as Arc<dyn Tool>)
        .collect()
}

fn prefix(req: &Request) -> Vec<u8> {
    serde_json::to_vec(&(&req.system, &req.tools, &req.messages)).unwrap()
}

#[tokio::test]
async fn usage_breakdown_tracks_the_sent_tools_and_survives_reload() {
    let mut response = text_response("done");
    response.usage.as_mut().unwrap().input_tokens = 1600;
    let (provider, captured) = CaptureRequests::new(vec![response]);
    let mut agent = Agent::new(router_with(Box::new(provider)), fixtures(100))
        .with_system("stable ".repeat(300))
        .with_discovery(DiscoveryMode::Always);
    let mut sink = VecEventSink::default();
    run_plain(&mut agent, "find a project", &mut sink)
        .await
        .unwrap();
    let requests = captured.lock().unwrap();
    let request = &requests[0];
    assert!(request.tools.len() < 100 && !request.tools.is_empty());
    let usage = agent.last_turn_usage();
    let parts = agent.context_breakdown().unwrap();
    assert!(parts.system > 0 && parts.tools > 0 && parts.messages > usage.output_tokens);
    assert_eq!(
        parts.system + parts.tools + parts.messages,
        usage.input_tokens + usage.output_tokens
    );
    assert_eq!(
        oven_llm::InputEstimate::new(request).calibrate(usage),
        Some(parts)
    );
    assert!(
        sink.events
            .iter()
            .any(|e| matches!(e, AgentEvent::Usage { breakdown: Some(b), .. } if *b == parts))
    );

    let persisted = serde_json::to_vec(&agent.history_records()).unwrap();
    agent.clear_history();
    assert_eq!(agent.context_breakdown(), None);
    agent.restore_history(serde_json::from_slice(&persisted).unwrap());
    assert_eq!(agent.context_breakdown(), Some(parts));
}

#[tokio::test]
async fn compare_discovery_strategies() {
    for count in [4, 100] {
        for strategy in ["full", "dynamic", "frozen"] {
            replay(count, strategy).await;
        }
    }
}

async fn replay(count: usize, strategy: &str) {
    let search = count > 4 && strategy != "full";
    let mut responses = vec![];
    let tasks = [("record_2", "项目记录"), ("record_3", "record_3")];
    for (name, query) in tasks {
        if search {
            responses.push(tool_response(
                &format!("s-{name}"),
                "tool_search",
                json!({"query":query}),
            ))
        }
        let args = json!({"id":42});
        responses.push(if search && strategy == "frozen" {
            tool_response(name, "tool_invoke", json!({"name":name,"arguments":args}))
        } else {
            tool_response(name, name, args)
        });
        responses.push(text_response("done"));
    }
    let (provider, captured) = CaptureRequests::new(responses);
    let mut agent =
        Agent::new(router_with(Box::new(provider)), fixtures(count)).with_system("stable");
    if strategy == "full" {
        agent = agent.with_discovery(DiscoveryMode::Off)
    }
    if strategy == "dynamic" && search {
        agent.build_request();
        agent.replay_native();
    }
    for _ in 0..40 {
        agent.push_history(Message::user_text("project ".repeat(80)));
        agent.push_history(Message::assistant_text("ticket ".repeat(80)));
    }
    let start = std::time::Instant::now();
    let mut completed = 0;
    let mut errors = 0;
    for (name, query) in tasks {
        agent.push_history(Message::user_text(query));
        let mut ctx = turn_ctx(&agent);
        ctx.prefer_tools = vec![name.into()].into();
        // A workflow switch can change ranking, never the frozen prefix.
        if name == "record_2" {
            ctx.prefer_tools = Default::default()
        }
        for index in 1..=3 {
            let step = agent.step(&mut NullSink, &ctx, index).await.unwrap();
            if step.is_final() {
                break;
            }
            if step.calls[0].name == "tool_search" {
                assert!(content_has(agent.history().last().unwrap(), name));
                if strategy == "dynamic" {
                    agent.replay_native()
                }
            } else if content_has(
                agent.history().last().unwrap(),
                &format!("{name} matched #42"),
            ) {
                completed += 1
            } else {
                errors += 1
            }
        }
    }
    let elapsed = start.elapsed();
    let reqs = captured.lock().unwrap();
    let mut previous = vec![];
    let mut total = 0;
    let mut cached = 0;
    for req in reqs.iter() {
        let bytes = prefix(req);
        total += bytes.len();
        cached += bytes
            .iter()
            .zip(&previous)
            .take_while(|(a, b)| a == b)
            .count();
        previous = bytes;
    }
    let output: usize = agent
        .history()
        .filter(|m| m.role == Role::Assistant)
        .skip(40)
        .map(|m| serde_json::to_vec(m).unwrap().len())
        .sum();
    let cost = (total as f64 - 0.8 * cached as f64 + 4. * output as f64) / 3. / 2.;
    eprintln!(
        "tools={count} {strategy}: success={completed}/2 errors={errors}/2 trips={} prefix={:.1}% elapsed={elapsed:?} cost/task={cost:.0} declared={} tokens",
        reqs.len(),
        100. * cached as f64 / total as f64,
        serde_json::to_vec(&reqs[0].tools)
            .unwrap()
            .len()
            .div_ceil(3)
    );
    assert_eq!((completed, errors), (2, 0));
    assert_eq!(reqs.len(), if search { 6 } else { 4 });
    if strategy == "frozen" {
        assert!(reqs.iter().all(|r| r.tools == reqs[0].tools))
    }
    if strategy == "dynamic" && search {
        assert_ne!(reqs[0].tools, reqs[1].tools)
    }
}

#[tokio::test]
async fn window_changes_and_compaction() {
    let (provider, _) = CaptureRequests::new(vec![text_response("summary")]);
    let mut agent = Agent::new(router_with(Box::new(provider)), vec![]).with_system("static");
    agent.set_extension_tools(fixtures(100));
    for _ in 0..80 {
        agent.push_history(Message::user_text("history".repeat(40)));
        agent.push_history(Message::assistant_text("OK"));
    }
    let first = agent.build_request();
    assert_eq!(first.tools.len(), 2);
    let bytes = |r: &Request| serde_json::to_vec(&(&r.system, &r.tools, &r.messages[0])).unwrap();
    let mut tools = fixtures(100);
    tools.remove(1);
    tools.push(Arc::new(fixture(101)));
    agent.set_extension_tools(tools);
    let before = agent.build_request();
    assert_eq!(bytes(&before), bytes(&first));
    agent.push_history(Message::user_text("new user"));
    for _ in 0..3 {
        let req = agent.build_request();
        assert_eq!(bytes(&req), bytes(&first));
        let msg = req.messages.last().unwrap().text();
        assert_eq!(msg.matches("unavailable record_1").count(), 1);
        assert_eq!(msg.matches("added record_101").count(), 1);
    }
    assert_eq!(agent.history().last().unwrap().text(), "new user");
    let ctx = turn_ctx(&agent);
    let search = agent
        .resolve_discovery(
            &mut "tool_search".into(),
            &mut json!({}),
            &Default::default(),
        )
        .unwrap()
        .unwrap();
    let query = |q| json!({"query":q});
    assert!(
        search
            .run(&query("record_101"), &ctx)
            .await
            .unwrap()
            .output
            .contains("record_101")
    );
    let page = search
        .run(&json!({"group":"mcp:tickets","page":2}), &ctx)
        .await
        .unwrap()
        .output;
    let page: Value = serde_json::from_str(&page).unwrap();
    assert_eq!(page["tools"].as_array().unwrap().len(), 5);
    assert!(
        page["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|t| t["group"] == "mcp:tickets")
    );
    assert_eq!(page["has_more"], true);
    let err = agent
        .resolve_discovery(&mut "record_1".into(), &mut json!({}), &Default::default())
        .err()
        .unwrap();
    assert!(err.contains("unavailable"));
    agent.compact(&CancellationToken::new()).await.unwrap();
    let next = agent.build_request();
    assert_ne!(bytes(&first), bytes(&next));
    assert!(next.messages[0].text().contains("record_101"));
    assert!(!format!("{next:?}").contains("Host tool changes"));
    let restricted = StepOptions {
        tools: Some(vec!["record_2".into()]),
        prefer_tools: vec!["record_101".into()],
        ..Default::default()
    };
    let (mut req, visible) = agent.history_request(&restricted);
    let len = req.messages.len();
    agent.discover(&mut req, &restricted, len, visible);
    assert_eq!(req.tools.len(), 1);
    assert_eq!(req.tools[0].name, "record_2");
    assert!(!format!("{req:?}").contains("record_101"));
    agent.set_mode(AgentMode::Ask);
    agent.build_request();
    assert!(matches!(
        agent.discovery.trace,
        Some(TurnEvent::ToolDiscovery { window: 4, .. })
    ));
}

#[tokio::test]
async fn approval_and_trace_use_the_target() {
    let mut last = text_response("done");
    last.usage.as_mut().unwrap().cache_read_tokens = Some(0);
    let mut call = tool_response("i", "tool_invoke", json!({"name":"bash","arguments":{}}));
    call.usage.as_mut().unwrap().cache_read_tokens = Some(4);
    let provider = MockProvider::new(vec![
        tool_response("s", "tool_search", json!({"query":"record_2"})),
        call,
        last,
    ]);
    let mut tools = fixtures(100);
    tools.push(Arc::new(
        StubTool::new("bash", "ran").with_permission(ToolPermission::Execute),
    ));
    let mut agent = Agent::new(router_with(Box::new(provider)), tools);
    agent.legacy_fixture();
    agent.set_mode(AgentMode::Ask);
    let (sender, mut receiver) = tokio::sync::mpsc::unbounded_channel();
    let ctx = turn_ctx(&agent).with_requests(Arc::new(sender));
    let mut sink = VecEventSink::default();
    let (result, _) = tokio::join!(agent.run("execute", &ctx, &mut sink), async {
        let (_, request) = tokio::time::timeout(Duration::from_secs(2), receiver.recv())
            .await
            .unwrap()
            .unwrap();
        let (name, reply) = tool_approval(request);
        assert_eq!(name, "bash");
        reply.send(ApprovalDecision::Approved).unwrap();
    });
    result.unwrap();
    assert!(sink.events.iter().any(|e|matches!(e,AgentEvent::Tool(ToolEvent::Finished{name,result:ToolResult::Success{..},..}) if name=="bash")));
    let rates: Vec<_> = sink
        .events
        .iter()
        .filter_map(|e| match e {
            AgentEvent::Turn(TurnEvent::ToolDiscovery {
                cache_hit_bps,
                builtin,
                js,
                mcp,
                ..
            }) => {
                assert_eq!((builtin[0], js[0], mcp[0]), (1, 50, 50));
                Some(*cache_hit_bps)
            }
            _ => None,
        })
        .collect();
    assert_eq!(rates, [None, Some(4000), Some(0)]);
}

#[tokio::test]
async fn discovery_budget_permissions_and_tail_boundary() {
    let tmp = tmp_dir();
    let mut tools = fixtures(600);
    for name in ["bash", "grep", "file_read"] {
        tools.push(Arc::new(StubTool::new(name, "ok")));
    }
    tools.push(Arc::new(TodoTool));
    let (provider, captured) = CaptureRequests::new(vec![
        tool_response("direct", "todo_write", json!({"todos":[]})),
        tool_response(
            "indirect",
            "tool_invoke",
            json!({"name":"todo_write","arguments":{"todos":[]}}),
        ),
        text_response("done"),
        text_response("second"),
    ]);
    let mut agent = Agent::new(router_with(Box::new(provider)), tools)
        .with_workspace(Some(tmp.path().into()))
        .with_system("constant");
    agent.legacy_fixture();
    let mut ctx = turn_ctx(&agent);
    ctx.instructions = Some("one turn only".into());
    agent.run("plan", &ctx, &mut NullSink).await.unwrap();
    assert!(!agent.todo_written_this_turn());
    assert!(
        agent
            .history()
            .any(|m| content_has(m, "todo_write unavailable"))
    );
    std::fs::create_dir(tmp.path().join(".git")).unwrap();
    run_text(&mut agent, "next").await;
    let reqs = captured.lock().unwrap();
    let first = &reqs[0];
    let catalog = first.messages[0].text();
    assert!(catalog.len() <= 6000 && catalog.contains("300 tools"));
    assert!(!catalog.contains("todo_write"));
    for name in ["bash", "grep", "file_read"] {
        assert!(first.tools.iter().any(|t| t.name == name))
    }
    assert_eq!(first.system.as_deref(), Some("constant"));
    let last = &reqs[3];
    let boundary = reqs[2].messages.len() - 2;
    assert_eq!(
        serde_json::to_vec(&reqs[2].messages[..boundary]).unwrap(),
        serde_json::to_vec(&last.messages[..boundary]).unwrap()
    );
    assert_eq!(reqs[2].messages[boundary].role, Role::System);
    assert_eq!(last.messages[boundary].role, Role::Assistant);
    assert!(
        first
            .messages
            .last()
            .unwrap()
            .text()
            .contains("one turn only")
    );
    assert!(!format!("{last:?}").contains("one turn only"));
    assert!(
        last.messages
            .last()
            .unwrap()
            .text()
            .contains("git repo: yes")
    );
    assert!(!agent.history().any(|m| content_has(m, "<env>")));
}

/// Run with --release --ignored --nocapture. No transport, provider encoding or model time.
#[test]
#[ignore = "host timing"]
fn bench_stable_discovery_window() {
    use std::{hint::black_box, time::Instant};
    for count in [18, 100, 500, 1000] {
        let mut agent = Agent::new(Router::new(), fixtures(count));
        agent.push_history(Message::user_text("record"));
        let cold = Instant::now();
        black_box(agent.build_request());
        let cold = cold.elapsed();
        let mut samples = vec![];
        for _ in 0..11 {
            let start = Instant::now();
            for _ in 0..50 {
                black_box(agent.build_request());
            }
            samples.push(start.elapsed() / 50);
        }
        samples.sort();
        let mut refresh = vec![];
        for _ in 0..11 {
            let start = Instant::now();
            for _ in 0..50 {
                black_box(&mut agent).refresh_groups();
            }
            refresh.push(start.elapsed() / 50);
        }
        refresh.sort();
        eprintln!(
            "{count} tools: cold={cold:?} stable median={:?} group scan median={:?}",
            samples[5], refresh[5]
        );
    }
}

/// Opt in explicitly. Only synthetic declarations, prompts and fixture outputs leave the test.
#[tokio::test]
#[ignore = "live Xiaomi MiMo, up to 12 metered requests, requires MIMO_API_KEY"]
async fn live_mimo_discovery() {
    let key = std::env::var("MIMO_API_KEY").expect("set MIMO_API_KEY");
    let vendor = ProviderName::Custom("mimo".into());
    let model = "mimo-v2.6-pro";
    let mut info = ModelInfo::declared(model, vendor.clone());
    info.max_output_tokens = 1024;
    let mut router = Router::new();
    router.with_retry_policy(RetryPolicy::new().with_timeout(Duration::from_secs(60)));
    router.register(oven_llm::CompletionsProvider::with_models(
        "https://token-plan-cn.xiaomimimo.com/v1",
        vendor,
        key,
        vec![info],
        Default::default(),
    ));
    let router = router_handle(router);
    for strategy in ["full", "dynamic", "frozen"] {
        let mut agent=Agent::with_router(router.clone(),fixtures(100)).with_model(model)
            .with_system("Use the tools to answer. Return only the exact text received from the requested record tool.");
        if strategy == "full" {
            agent = agent.with_discovery(DiscoveryMode::Off)
        }
        agent.push_history(Message::user_text(
            "请调用 record_2 查询 id 为 42 的项目记录，只返回该工具的原文。",
        ));
        if strategy == "dynamic" {
            agent.build_request();
            agent.replay_native();
        }
        let start = std::time::Instant::now();
        let mut called = false;
        let mut success = false;
        let mut usage = Usage::default();
        let mut trips = 0;
        let mut failed = 0;
        for index in 1..=4 {
            trips += 1;
            let ctx = turn_ctx(&agent);
            let step = agent
                .step(&mut NullSink, &ctx, index)
                .await
                .expect("MiMo step failed");
            if let Some(u) = step.usage {
                usage += u;
            }
            eprintln!(
                "{strategy} #{index} usage={:?} calls={:?}",
                step.usage, step.calls
            );
            for call in &step.calls {
                let ok = call.outcome == oven_proto::CallOutcome::Success;
                failed += usize::from(!ok);
                called |= ok && call.name == "record_2";
            }
            if step.is_final() {
                success = called && step.text.trim() == "record_2 matched #42";
                break;
            }
            if strategy == "dynamic" {
                agent.replay_native();
            }
        }
        eprintln!(
            "{strategy} success={success} failed_calls={failed} trips={trips} usage={usage:?} elapsed={:?}",
            start.elapsed()
        );
    }
}

#[tokio::test]
async fn oversized_schema_and_target_validation() {
    let mut huge = fixture(1);
    Arc::make_mut(&mut huge.schema)["description"] = Value::String("x".repeat(96 * 1024));
    let provider = MockProvider::new(vec![
        tool_response("huge", "tool_search", json!({"query":"record_1"})),
        tool_response(
            "unseen",
            "tool_invoke",
            json!({"name":"record_1","arguments":{"id":42}}),
        ),
        tool_response(
            "next",
            "tool_search",
            json!({"group":"mcp:tickets","page":2}),
        ),
        tool_response(
            "wrong-type",
            "tool_invoke",
            json!({"name":"record_3","arguments":{"id":"42"}}),
        ),
        tool_response(
            "wrong-id",
            "tool_invoke",
            json!({"name":"record_3","arguments":{"id":7}}),
        ),
        tool_response(
            "valid",
            "tool_invoke",
            json!({"name":"record_3","arguments":{"id":42}}),
        ),
        text_response("done"),
    ]);
    let mut agent = Agent::new(
        router_with(Box::new(provider)),
        vec![Arc::new(huge), Arc::new(fixture(3))],
    );
    assert_eq!(run_text(&mut agent, "read").await, "done");
    let results: Vec<_> = agent.history().filter(|m| m.role == Role::Tool).collect();
    for (result, expected) in results.iter().zip([
        "schema exceeds tool result limit",
        "Use tool_search",
        "record_3",
        "expected integer",
        "bad record id",
        "record_3 matched #42",
    ]) {
        assert!(content_has(result, expected), "{result:?}");
    }
    assert_eq!(results.len(), 6);
    assert!(!results.iter().any(|m| content_has(m, &"x".repeat(1000))));
}

#[test]
fn stable_requests_reuse_schema_and_recheck_visibility() {
    use std::sync::atomic::AtomicBool;
    struct Counted(AtomicU32, AtomicU32, AtomicBool);
    #[async_trait]
    impl Tool for Counted {
        fn name(&self) -> &str {
            "counted"
        }
        fn description(&self) -> &str {
            "static"
        }
        fn available(&self) -> bool {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.2.load(Ordering::Relaxed)
        }
        fn schema(&self) -> Arc<Value> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Arc::new(json!({"type":"object"}))
        }
        async fn run(&self, _: &Value, _: &TurnContext) -> Result<ToolOutcome, AgentError> {
            unreachable!()
        }
    }
    let counted = Arc::new(Counted(
        AtomicU32::new(0),
        AtomicU32::new(0),
        AtomicBool::new(true),
    ));
    let mut agent = Agent::new(Router::new(), vec![]);
    agent.set_extension_tools(vec![counted.clone()]);
    let first = agent.build_request();
    let checks = counted.1.load(Ordering::Relaxed);
    for _ in 0..10 {
        assert_eq!(agent.build_request().tools, first.tools);
    }
    assert_eq!(counted.0.load(Ordering::Relaxed), 1);
    assert_eq!(counted.1.load(Ordering::Relaxed), checks + 10);
    counted.2.store(false, Ordering::Relaxed);
    assert!(agent.build_request().tools.is_empty());
}

#[tokio::test]
async fn cached_search_tracks_keyword_changes_and_live_group_filters() {
    let mut agent = Agent::new(Router::new(), vec![]).with_discovery(crate::DiscoveryMode::Always);
    for word in ["firsttag", "secondtag"] {
        let mut tool = fixture(2);
        tool.keywords = vec![word.into()];
        agent.set_extension_tools(vec![Arc::new(tool), Arc::new(fixture(3))]);
        agent.build_request();
        let search = agent
            .resolve_discovery(
                &mut "tool_search".into(),
                &mut json!({}),
                &Default::default(),
            )
            .unwrap()
            .unwrap();
        let ctx = turn_ctx(&agent);
        for (query, group, hit) in [
            (word, "", true),
            (word, "mcp:tickets", false),
            ("firsttag", "", word == "firsttag"),
        ] {
            let response = search
                .run(&json!({"query":query,"group":group}), &ctx)
                .await
                .unwrap();
            assert_eq!(response.output.contains("record_2"), hit);
        }
    }
}

#[tokio::test]
#[ignore = "host timing"]
async fn bench_tool_search_index() {
    use std::{hint::black_box, time::Instant};
    for count in [100, 500, 1000] {
        let mut agent = Agent::new(Router::new(), fixtures(count));
        agent.build_request();
        let search = agent
            .resolve_discovery(
                &mut "tool_search".into(),
                &mut json!({}),
                &Default::default(),
            )
            .unwrap()
            .unwrap();
        let ctx = turn_ctx(&agent);
        let mut timings = vec![];
        for _ in 0..32 {
            let start = Instant::now();
            black_box(
                search
                    .run(&json!({"query":"project record"}), &ctx)
                    .await
                    .unwrap(),
            );
            timings.push(start.elapsed());
        }
        let cold = timings.remove(0);
        timings.sort();
        eprintln!("{count} tools: cold={cold:?} warm median={:?}", timings[15]);
    }
}
