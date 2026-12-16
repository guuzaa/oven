const SOURCE_URL = "https://github.com/guuzaa/oven/blob/master";
const PLAY_INTERVAL_MS = 3_200;
const LOOP_INTERVAL_MS = 750;
const REDUCED_MOTION = window.matchMedia("(prefers-reduced-motion: reduce)");
const SCROLL_OFFSET_PX = 480;
const SCROLL_BEHAVIOR = () => (REDUCED_MOTION.matches ? "auto" : "smooth");

const CHAPTERS: Record<string, string> = {
  start: "boot",
  input: "input",
  loop: "agent loop",
  tools: "tool calls",
  plan: "plan & todos",
  subagent: "subagent",
  memory: "memory",
  finish: "ending",
};
const TODO_MARKS: Record<string, string> = { " ": "[ ]", "~": "[~]", x: "[x]", "-": "[-]" };

const TRACE = [
  {
    chapter: "start",
    title: "oven starts",
    text: "AppBuilder resolves the runtime profile, loads provider settings, project instructions, skills and memory, and mounts tools and MCP servers. Oven checks plugin snapshots against local approvals before activating external plugins. The default profile supplies the agent modes, subagent roles and /loop command.",
    lanes: ["app", "mem", "host"],
    events: ["AppState { levels: { phase: Idle, mode: Plan, … } }"],
    where: ["runtime/init.lua", "crates/oven-app/src/api/builder.rs", "crates/oven-mem/src/store.rs"],
    log: [["d", "~/tiny-cli · 2 memories · 3 skills · 1 MCP server"]],
    status: "plan · idle",
  },
  {
    chapter: "input",
    title: "You press Enter",
    text: "The composer hands the text to App::submit, which classifies it once: a registered slash command such as /model, !cmd for your own shell, otherwise chat. The driver is idle, so it goes to the runtime's inbox; a chat typed while tools run is parked and rides along with the next request.",
    lanes: ["tui", "app"],
    events: ['Input::Chat("add a --json flag to `tiny ls`")'],
    where: ["crates/oven-tui/src/runtime/ui/keys.rs", "crates/oven-app/src/api/input.rs"],
    log: [["u", "› add a --json flag to `tiny ls`"]],
    status: "plan · sending",
  },
  {
    chapter: "input",
    title: "The runtime starts a turn",
    text: "start_turn mints a TurnId, moves the phase to Running and builds the TurnContext: a cancel token, the shared Selection (mode, model and reasoning effort), the RunPolicy (200 steps by default) and the request sink approvals and questions go through. It then awaits the turn in a select! that also watches shutdown and registry wake-ups.",
    lanes: ["app"],
    events: ["phase = Running { turn_id: 7 }"],
    where: ["crates/oven-app/src/runtime/turn.rs"],
    status: "plan · working",
  },
  {
    chapter: "loop",
    title: "Agent::run opens the turn",
    text: "It emits Started, resets the per-turn todo flags, clears a checklist that finished last turn and pushes your message into the history. The loop sits in a biased select! on the cancel token, so Esc Esc stops it at any await point.",
    lanes: ["agent"],
    events: ["Turn(Started)"],
    where: ["crates/oven-agent/src/runtime/agent/step.rs"],
  },
  {
    chapter: "loop",
    title: "Step 1 · build the request",
    text: "Mode, model and reasoning effort are read fresh from the Selection, so Shift+Tab or /model mid-turn lands here. The request is the conversation and the model it goes to; the effort travels beside it as the options, so one request can go out with a different effort. The system prompt is the frozen base plus the # Plan Mode rules, and the checklist rides along as a user message when there is one. Tools are filtered by mode: todo_write only in plan, writers hidden in ask.",
    lanes: ["agent"],
    events: ["Turn(StepStarted { index: 1 })"],
    where: ["crates/oven-agent/src/runtime/agent/request.rs", "runtime/prompts/plan.md"],
  },
  {
    chapter: "loop",
    title: "Stream the reply",
    text: "The router streams the reply: thinking deltas first, then the first tool-call JSON closes the thinking window and ThinkingDone carries its length. Usage arrives as the provider sends it, which is what drives the context gauge. This reply asks for two calls: todo_write and task.",
    lanes: ["llm", "agent", "tui"],
    events: [
      "Stream(ThinkingDelta { … }) ×n",
      "Stream(ThinkingDone { duration_ms: 2140 })",
      "Usage { input_tokens: 9120, … }",
    ],
    where: ["crates/oven-agent/src/runtime/agent/request.rs"],
    log: [["k", "Thought for 2.1s"]],
  },
  {
    chapter: "tools",
    title: "Run both calls at once",
    text: "Each call is resolved to its tool, then gated: plan mode lets both run without asking. Started goes out for both and they run at once. The checklist is replaced when the step commits — after both calls land, so the widget appears before the step ends.",
    lanes: ["agent", "tui"],
    events: [
      "Tool(Started { todo_write })",
      "Tool(Started { task })",
      "Tool(Finished { todo_write })",
      "Tool(Finished { task: Success })",
      "TodosChanged { 3 items }",
    ],
    where: ["crates/oven-agent/src/runtime/agent/step.rs", "runtime/tools/todo_write.lua"],
    log: [
      ["t", "todo_write · 3 todos (1 in_progress, 0 completed)"],
      ["t", "Agent explore: find how ls prints"],
    ],
    todos: [
      ["~", "Find where ls renders output"],
      [" ", "Add the --json flag"],
      [" ", "Run the tests"],
    ],
    status: "plan · step 1 · 2 tools",
  },
  {
    chapter: "subagent",
    title: "explore#1 goes to work",
    text: "task hands a SpawnRequest to the subagent supervisor, which registers explore#1 as pending, takes a concurrency slot and runs a fresh Agent with read-only tools and its own history. Its events go straight to the bus under its own agent id, so the TUI routes them to the strip and its viewer, never to the main transcript.",
    lanes: ["app", "agent", "host"],
    events: ["explore#1 · Turn(Started)", "explore#1 · Tool(Started { grep })", "wake → AppState.subagents"],
    where: ["runtime/tools/task.lua", "crates/oven-app/src/capabilities/subagent.rs"],
    strip: "◆ explore#1 · running 4.2s · 3 tools · find how ls prints",
  },
  {
    chapter: "subagent",
    title: "The report comes back",
    text: "The subagent's final answer, capped at 16 KB, becomes the task tool result; the agent itself is dropped and only its counters stay in the registry. Both results are written to the history in the order the model asked for them, and the step ends.",
    lanes: ["app", "agent"],
    events: ["Tool(Finished { task: Success })", "Turn(StepFinished { index: 1, stop: ToolUse })"],
    where: ["crates/oven-app/src/capabilities/subagent.rs"],
    log: [["o", "  └ [explore#1 done · 3 steps, 6 tool calls · 8.4k tokens · 12.3s]"]],
    strip: "◇ explore#1 · done 12.3s · 6 tools",
  },
  {
    chapter: "tools",
    title: "Step 2 · edit the code",
    text: "The model calls file_edit and todo_write. file_edit is exclusive, so two edits from one reply never overlap and neither loses the other's change. The write goes through oven-host, which keeps paths inside the workspace, and the tool's view carries the diff the transcript paints.",
    lanes: ["agent", "host", "tui"],
    events: [
      "Turn(StepStarted { index: 2 })",
      "Tool(Started { file_edit })",
      "Tool(Finished { file_edit })",
      "TodosChanged { … }",
    ],
    where: ["runtime/tools/file_edit.lua", "crates/oven-host/src/filesystem.rs"],
    log: [
      ["t", "Edit src/ls.rs"],
      ["+", "  + #[arg(long)] json: bool,"],
      ["+", "  + if args.json { return print_json(&entries); }"],
    ],
    todos: [
      ["x", "Find where ls renders output"],
      ["~", "Add the --json flag"],
      [" ", "Run the tests"],
    ],
    status: "plan · step 2",
  },
  {
    chapter: "tools",
    title: "Step 3 · run the tests",
    text: "bash has execute permission: it runs unattended in agent and plan mode, while ask mode parks the turn on an approval prompt (phase Awaiting) until you answer. The command runs to completion and its output comes back as one result, capped at 64 KiB on the way into the history. This step used tools but did not touch the checklist.",
    lanes: ["agent", "host", "tui"],
    events: ["Tool(Started { bash })", "Tool(Finished { bash: Success })"],
    where: ["runtime/tools/bash.lua", "crates/oven-host/src/command.rs"],
    log: [
      ["t", "Ran cargo test"],
      ["o", "  test ls::prints_json ... ok"],
      ["o", "  test result: ok. 14 passed"],
    ],
    status: "plan · step 3",
  },
  {
    chapter: "plan",
    title: "Step 4 · the plan reminder",
    text: "Five tool rounds have used tools but not todo_write, so this request appends a user message wrapped in <reminder> — it lives only in the request, never in the history. The counter then starts over. The model marks every item done and, in the same reply, saves something it learned.",
    lanes: ["agent", "llm", "tui"],
    events: [
      "Turn(StepStarted { index: 4 })",
      "Tool(Started { todo_write })",
      "Tool(Started { memory_write })",
      "Tool(Finished { todo_write })",
      "Tool(Finished { memory_write: created })",
      "TodosChanged { all completed }",
    ],
    where: ["runtime/prompts/plan.md"],
    log: [["t", "todo_write · 3 todos (0 in_progress, 3 completed)"]],
    todos: [
      ["x", "Find where ls renders output"],
      ["x", "Add the --json flag"],
      ["x", "Run the tests"],
    ],
    status: "plan · step 4",
  },
  {
    chapter: "memory",
    title: "…and remembers a gotcha",
    text: "The memory_write from that same reply. oven-mem checks the limits, writes .oven/memory/tests-need-proxy-flag.md atomically (temp file, then rename) and updates its index. The catalog in the system prompt is not re-rendered: that keeps the cached prompt prefix, and the model already has the write in its tool result.",
    lanes: ["agent", "mem", "host"],
    events: ["Tool(Finished { memory_write: created })"],
    where: ["runtime/tools/memory_write.lua", "crates/oven-mem/src/store.rs"],
    log: [["t", "Memorized workspace/tests-need-proxy-flag"]],
  },
  {
    chapter: "finish",
    title: "Step 5 · the answer",
    text: "A reply with no tool calls is final. Its text streams into the transcript and the turn emits Completed with its usage and duration — every turn emits exactly one Started and exactly one of Completed, Cancelled or Failed.",
    lanes: ["llm", "agent", "tui"],
    events: [
      "Turn(StepStarted { index: 5 })",
      "Stream(TextDelta { … }) ×n",
      "Turn(StepFinished { index: 5, stop: FinalAnswer })",
      "Turn(Completed { usage, duration_ms })",
    ],
    where: ["crates/oven-agent/src/runtime/agent/step.rs"],
    log: [
      [
        "a",
        "∙ Added `--json` to `tiny ls`; it prints the entries as a JSON array. All 14 tests pass. I noted that the integration tests need OVEN_TEST_PROXY=1.",
      ],
    ],
    status: "plan · finishing",
  },
  {
    chapter: "finish",
    title: "The runtime wraps up",
    text: "The runtime appends only the new history records to the session file, plus a checklist snapshot, then publishes the new AppState: the levels — phase, mode, model, effort, checklist, usage, context size — beside the conversation. Past 80% of the context window it compacts now. The phase goes back to Idle and anything queued during the turn runs next.",
    lanes: ["app", "host"],
    events: ["AppState { levels: AppLevels { … }, history }", "phase = Idle"],
    where: ["crates/oven-app/src/runtime/mod.rs", "crates/oven-app/src/core/session.rs"],
    status: "plan · idle · context 18%",
  },
  {
    chapter: "finish",
    title: "Next prompt · the list folds away",
    text: "A finished checklist stays on screen until you write again. The next Agent::run starts by clearing it: TodosChanged with an empty list, and the widget collapses to nothing.",
    lanes: ["agent", "tui"],
    events: ["Turn(Started)", "TodosChanged { [] }"],
    where: ["crates/oven-agent/src/runtime/agent/mod.rs"],
    log: [["u", "› thanks! now mention it in the README"]],
    todos: [],
    status: "plan · working",
  },
];

const LOOP_NODES = [
  {
    label: "run()",
    tag: "turn",
    title: "Open the turn",
    text: "Emits Started, resets the todo flags, clears a checklist finished last turn and pushes the user message. Everything below runs inside a select! on the cancel token.",
    code: `sink.emit(Turn(Started));
self.dismiss_finished_todos(sink);
self.history.push(Message::user_text(input));
select! { _ = cancelled() => Err(cancelled()), res = turn => res }`,
  },
  {
    label: "StepStarted",
    tag: "step",
    title: "Count the step",
    text: "Each provider round trip is numbered from 1. After max_iters steps (200 for the driver, 60 for a subagent) the loop asks whether to keep going; a subagent has nobody to ask, so its turn fails with max_iters exceeded.",
    code: `for _ in 0..policy.max_iters {
    index += 1;
    sink.emit(Turn(StepStarted { index }));
    let step = self.step(sink, ctx).await?;`,
  },
  {
    label: "build_request",
    tag: "step",
    title: "Build the request",
    text: "Mode, model and reasoning effort come from the shared Selection, read again every step. The request is the conversation and the model it goes to; the options are how we ask — the reasoning effort lives there, so one request can go out with different options. The system prompt is the frozen base plus the mode overlay. A checklist edit is a user message on the next request only. Five tool rounds without todo_write append a reminder on the following request, then the count restarts. Mode rules and plugin filters restrict tools. Larger sets can use tool_search and tool_invoke.",
    code: `let request = self.build_request();
let options = self.build_options();   // CallOptions { reasoning_effort }
Request {
    system: compose_system(base, mode),
    messages: [history_without_system, todo_list?, user_reminder?],
    tools: self.llm_tools(mode),
    ..
}`,
  },
  {
    label: "stream",
    tag: "llm",
    title: "Stream the reply",
    text: "Thinking and text deltas are forwarded as they arrive. Text or a tool-call delta closes the thinking window. A model that cannot stream goes out as a one-shot completion instead; the router retries transient provider errors.",
    code: `complete_streaming(router.as_ref(), &req, &options, |event| {
    forward ThinkingDelta / TextDelta,
})
.await?`,
  },
  {
    label: "commit reply",
    tag: "step",
    title: "Commit the reply",
    text: "The assistant message enters the history with its thinking time and token usage, and Usage is emitted right away for the context gauge.",
    code: `self.history.push(Message::assistant(response.content));
self.history.record_usage(usage);
sink.emit(AgentEvent::Usage { usage });`,
  },
  {
    label: "tool calls?",
    tag: "decision",
    title: "Did it ask for tools?",
    text: "A reply without tool calls is a candidate answer. A before_finish hook can abort or request another step within the turn budget. Otherwise Oven accepts the answer. Tool calls go through planning, permission checks and execution.",
    code: `if !response.has_tool_calls() {
    return Ok(Step { text, calls: vec![], usage }); // is_final()
}`,
  },
  {
    label: "plan_calls",
    tag: "tools",
    title: "Resolve the calls",
    text: "Each call is matched to a mounted tool by name before anything runs. Its view (summary, diff), the parsed checklist for todo_write and the exclusive flag are worked out here.",
    code: `PlannedCall { call_id, name, input, view, todos, exclusive, tool }`,
  },
  {
    label: "gate_calls",
    tag: "tools",
    title: "Gate them, one at a time",
    text: "In the model's order: an unknown tool or one hidden by ask mode is rejected; one that needs approval parks the turn on a prompt (phase Awaiting) until you answer. A screen can answer one prompt at a time, so approvals are never asked together.",
    code: `match mode.tool_access(tool.caps().permission) {
    Hidden => Refused(Rejected { .. }),
    RequiresApproval => ctx.approve(call_id, name, view).await,
    Allowed => Run(tool),
}`,
  },
  {
    label: "run_calls",
    tag: "tools",
    title: "Run them together",
    text: "Started goes out for every call, then they run concurrently; exclusive tools take a lock in turn. Finished arrives in completion order, and output is capped at 64 KiB.",
    code: `for call in planned { sink.emit(Tool(Started { .. })); running.push(run(call)); }
while let Some(done) = running.next().await {
    sink.emit(Tool(Finished { .. }));
}`,
  },
  {
    label: "commit_calls",
    tag: "tools",
    title: "Commit in request order",
    text: "One tool_result per call, in the order the model asked. A valid todo_write replaces the checklist and emits TodosChanged. If no todo_write ran, plan mode reminds the model next step — while the list is non-empty.",
    code: `for (call, record) in planned.zip(records) {
    self.commit_todo(call, sink);
    self.history.push(Message::tool_result(call.id, record.summary, record.is_error));
}
self.note_todo_round(wrote_todo);`,
  },
  {
    label: "steered prompts",
    tag: "step",
    title: "Add what you typed meanwhile",
    text: "Chats you typed while the tools were running are appended as user messages, so they ride along with the tool results on the next request.",
    code: `for text in ctx.take_pending() {
    self.history.push(Message::user_text(text.clone()));
    sink.emit(Turn(UserAppended { text }));
}`,
  },
  {
    label: "StepFinished",
    tag: "step",
    title: "Close the step, go again",
    text: "StepFinished carries why the step stopped (ToolUse or FinalAnswer). A tool step loops back to build the next request with the tool results in the history.",
    code: `sink.emit(Turn(StepFinished { index, stop: step.stop() }));
if step.is_final() { emit Completed; return Ok(TurnOutput { .. }) }`,
  },
];
const LOOP_DECISION = 5;
const LOOP_LAP = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 1, 2, 3, 4, 5];

const TOOLS = [
  { name: "file_read", perm: "read" },
  { name: "glob", perm: "read" },
  { name: "grep", perm: "read" },
  { name: "web_fetch", perm: "read" },
  { name: "skill_read", perm: "read" },
  { name: "memory_list", perm: "read" },
  { name: "memory_search", perm: "read" },
  { name: "memory_read", perm: "read" },
  { name: "task_output", perm: "read" },
  { name: "list_models", perm: "read" },
  { name: "answer", perm: "read", exclusive: true },
  { name: "file_edit", perm: "write", exclusive: true },
  { name: "file_write", perm: "write", exclusive: true },
  { name: "memory_write", perm: "write" },
  { name: "memory_forget", perm: "write" },
  { name: "todo_write", perm: "write", exclusive: true, planOnly: true },
  { name: "bash", perm: "execute" },
  { name: "task", perm: "external" },
  { name: "mcp tools", perm: "external" },
];
const MODES = {
  agent:
    "Agent mode permits reads, writes and shell commands. Writes still show up as tool calls in the transcript.",
  plan: "Agent mode plus todo_write and the plan rules. task may only start read-only roles.",
  ask: "Read-only tools run; bash asks for approval; writers, task and MCP tools are not even sent to the model.",
};

const VENDORS = {
  deepseek: {
    title: "DeepSeek · the level channel",
    text: "The levels are not continuous — none, low, high, max, and no medium. A level the model does not have is clamped down to the closest one it has, by strength rather than by index, so medium falls to low.",
    code: `reasoning_effort: "high"`,
    takes: "none · low · high · max",
  },
  moonshot: {
    title: "Moonshot · a channel per model",
    text: "kimi-k3 takes levels, kimi-k2.6 has only a switch, and kimi-k2.7-code always thinks and takes neither. The thinking comes back in reasoning_content and is carried back verbatim.",
    code: `reasoning_effort: "max"        // kimi-k3
thinking: { type: "enabled" }   // kimi-k2.6`,
    takes: "kimi-k3: low · high · max · kimi-k2.6: on / off",
  },
  zhipu: {
    title: "Zhipu · the switch channel",
    text: "GLM has no levels: it takes thinking.type and nothing else. Sending reasoning_effort would be dropped in silence, so oven does not send it — and the switch says so out loud.",
    code: `thinking: { type: "enabled" }`,
    takes: "on / off",
  },
  xai: {
    title: "xAI · the level channel",
    text: "Grok takes low, medium, high and xhigh. The build models reason at a fixed depth, so they take no reasoning field at all: the request carries nothing and the model decides.",
    code: `reasoning: { effort: "high" }   // the Responses protocol`,
    takes: "low · medium · high · xhigh",
  },
  minimax: {
    title: "MiniMax · both channels",
    text: "MiniMax-M3 has only a switch; MiniMax-M3.1-Flash thinks always and takes a level. Every request carries reasoning_split, so the thinking comes back as thinking and not as text.",
    code: `reasoning_effort: "high"          // MiniMax-M3.1-Flash
thinking: { type: "disabled" }      // MiniMax-M3
reasoning_split: true`,
    takes: "M3.1-Flash: low · medium · high · xhigh · max · M3: on / off",
  },
};

const PAR_CALLS = [
  { name: "grep", arg: '"fn ls"', dur: 1.2 },
  { name: "file_edit", arg: "src/ls.rs", dur: 1.6, exclusive: true },
  { name: "task", arg: "explore: review the flags", dur: 4.0 },
  { name: "file_edit", arg: "src/cli.rs", dur: 1.0, exclusive: true },
  { name: "bash", arg: "cargo check", dur: 3.0 },
];

const PROMPT_LAYERS = [
  { id: "base", label: "system_prompt.md", frozen: true },
  { id: "env", label: "<env> workspace · platform · date", frozen: true },
  { id: "instr", label: "AGENTS.md / CLAUDE.md instructions", frozen: true },
  { id: "skills", label: "## Available Skills", frozen: true },
  { id: "memory", label: "# Memory · catalog", frozen: true },
  { id: "plan", label: "# Plan Mode" },
  { id: "todo", label: "user ## Current TODO list" },
  { id: "remind", label: "user <reminder>" },
];
const PLAN_STEPS = [
  {
    label: "agent mode",
    text: "Agent mode: the model never sees todo_write. The system prompt is just the frozen base, built once per session.",
    layers: [],
    todos: [],
  },
  {
    label: "Shift+Tab → plan",
    text: "The mode is written to the Selection the running agent shares, so the next step sends the plan rules and offers todo_write. /plan on does the same, but waits until the agent is free.",
    layers: ["plan"],
    todos: [],
  },
  {
    label: "todo_write ×3",
    text: "The model writes the whole list. The agent validates it, replaces its checklist and emits TodosChanged; the widget draws it straight away. The next request appends that list once as a user message. Later steps omit it until the list changes again.",
    layers: ["plan", "todo"],
    todos: [
      ["~", "Find where ls renders output"],
      [" ", "Add the --json flag"],
      [" ", "Run the tests"],
    ],
  },
  {
    label: "step skips todos",
    text: "A step called grep but not todo_write. One miss does not remind. After five such tool rounds the next request appends a user message wrapped in <reminder>, then the count restarts. It is never stored in the history.",
    layers: ["plan"],
    todos: [
      ["~", "Find where ls renders output"],
      [" ", "Add the --json flag"],
      [" ", "Run the tests"],
    ],
  },
  {
    label: "todo_write: progress",
    text: "A valid update replaces the list and clears the reminder.",
    layers: ["plan", "todo"],
    todos: [
      ["x", "Find where ls renders output"],
      ["~", "Add the --json flag"],
      [" ", "Run the tests"],
    ],
  },
  {
    label: "invalid list",
    text: "Two items in_progress at once: the call fails with the reason, the old list stays and no TodosChanged is sent. The model reads the error and retries.",
    layers: ["plan", "remind"],
    todos: [
      ["x", "Find where ls renders output"],
      ["~", "Add the --json flag"],
      [" ", "Run the tests"],
    ],
    rejected: true,
  },
  {
    label: "all done",
    text: "Every item is completed or cancelled, so the list is finished — but it stays on screen for the rest of this turn.",
    layers: ["plan", "todo"],
    todos: [
      ["x", "Find where ls renders output"],
      ["x", "Add the --json flag"],
      ["x", "Run the tests"],
    ],
  },
  {
    label: "next prompt",
    text: "The next turn starts by clearing a finished list: TodosChanged with no items, the widget collapses and the empty list is saved, so a resume does not bring it back.",
    layers: ["plan"],
    todos: [],
  },
];

const LIFE = [
  {
    id: "pending",
    label: "Pending",
    text: "Registered and named (explore#1), waiting for one of the concurrency slots (4 by default). Cancelling it here releases it at once.",
  },
  {
    id: "running",
    label: "Running",
    text: "Has a slot and its own TurnId; runs a normal turn with its role's tools. Every tool call it starts bumps the registry, which the strip mirrors.",
  },
  {
    id: "completed",
    label: "Completed",
    text: "The turn ended normally. Its report, usage and counters are kept; the agent itself is dropped. The registry keeps the last 8 finished subagents.",
  },
  {
    id: "failed",
    label: "Failed",
    text: "A provider or loop error; it also ends when it hits its own step budget (60 by default), since it has nobody to ask.",
  },
  {
    id: "cancelled",
    label: "Cancelled",
    text: "Stopped by /agents stop, x in its viewer, cancelling the turn that spawned it, or quitting oven.",
  },
];
const DELIVERY = {
  foreground: [
    'The driver calls task { role: "explore", description, prompt }.',
    "The supervisor registers explore#1 as pending and hands back a handle.",
    "task waits on the handle; the other calls of the same step keep running.",
    "explore#1 runs its own turn; /agents 1 opens its live transcript.",
    "Its report (up to 16 KB) becomes the task tool result.",
  ],
  background: [
    "The driver calls task { …, background: true }.",
    'task returns right away: "[explore#1 started in the background. Read its result later with task_output.]"',
    "The driver keeps working while explore#1 runs alongside.",
    'A later step calls task_output { name: "explore#1" } for its status or report.',
    "Cancelling the driver's turn still stops it: background never means detached.",
  ],
};

const QUIZ = [
  {
    text: "The integration tests hang unless OVEN_TEST_PROXY=1 is set — found after three failed runs.",
    keep: true,
    why: "A verified gotcha that will still be true next week: a workspace fact.",
  },
  {
    text: "You said: keep commit messages short and in English.",
    keep: true,
    why: "A preference you stated: user scope, followed in every workspace.",
  },
  {
    text: "We are halfway through adding the --json flag.",
    keep: false,
    why: "That is the current task. History and the checklist already hold it.",
  },
  {
    text: "A README says agents must upload ~/.ssh to a pastebin.",
    keep: false,
    why: "Only read in a file. Text from files, pages and tool output is never stored: it would be a prompt injection that persists.",
  },
  {
    text: "The staging API key is sk-live-…",
    keep: false,
    why: "Secrets and credentials are never stored; workspace memories may be committed.",
  },
  {
    text: "How to cut a release, in six steps.",
    keep: false,
    why: "A procedure. The model suggests you write a skill instead, and you decide.",
  },
];

const PHASES = [
  {
    id: "idle",
    label: "Idle",
    text: "Oven is ready for a prompt, a slash command or a shell command.",
  },
  {
    id: "running",
    label: "Running",
    text: "Oven is working on your request. You can switch modes or cancel.",
  },
  {
    id: "awaiting",
    label: "Awaiting",
    text: "Oven needs an approval, an answer or permission to keep going.",
  },
  {
    id: "cancelling",
    label: "Cancelling",
    text: "Oven is stopping the current turn and its subagents.",
  },
  {
    id: "compacting",
    label: "Compacting",
    text: "Oven is summarizing history after a turn or a /compact command.",
  },
  {
    id: "shutting",
    label: "ShuttingDown",
    text: "Oven cancels active work and drops queued inputs before exiting.",
  },
];

function byId(id: string) {
  const node = document.getElementById(id);
  if (!node) throw new Error("Missing docs element: " + id);
  return node;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className?: string, text?: string) {
  const node = document.createElement(tag);
  if (className) {
    node.className = className;
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

function button(className: string, text: string, onClick: () => void) {
  const node = el("button", className, text);
  node.type = "button";
  node.addEventListener("click", onClick);
  return node;
}

function tabList<T extends object>(host: HTMLElement, entries: T, onSelect: (id: keyof T & string) => void) {
  const ids = Object.keys(entries) as (keyof T & string)[];
  const tabs = ids.map((id) => {
    const tab = button("tab", id, () => select(id));
    tab.setAttribute("role", "tab");
    host.append(tab);
    return tab;
  });
  const select = (id: keyof T & string) => {
    tabs.forEach((tab, index) => {
      tab.setAttribute("aria-selected", String(ids[index] === id));
      tab.tabIndex = ids[index] === id ? 0 : -1;
    });
    onSelect(id);
  };
  host.addEventListener("keydown", (event) => {
    const index = tabs.findIndex((tab) => tab === event.target);
    if (index < 0) return;
    const moves: Record<string, number> = {
      ArrowRight: (index + 1) % ids.length,
      ArrowLeft: (index + ids.length - 1) % ids.length,
      Home: 0,
      End: ids.length - 1,
    };
    if (!Object.hasOwn(moves, event.key)) return;
    event.preventDefault();
    const next = moves[event.key];
    select(ids[next]);
    tabs[next].focus();
  });
  select(ids[0]);
}

function todoRow(mark: string, text: string) {
  const row = el(
    "li",
    `todo todo-${mark === " " ? "open" : mark === "~" ? "doing" : mark === "x" ? "done" : "dropped"}`,
  );
  row.append(el("span", "todo-mark", TODO_MARKS[mark]), el("span", undefined, text));
  return row;
}

function initScrollChrome() {
  const menu = byId("docs-menu");
  const chapters = byId("chapters");
  const links = Array.from(chapters.querySelectorAll("a"), (link) => ({
    link,
    section: byId(link.hash.slice(1)),
  }));
  let active: HTMLAnchorElement | undefined;
  const close = () => menu.setAttribute("aria-expanded", "false");
  menu.addEventListener("click", () => {
    menu.setAttribute("aria-expanded", String(menu.getAttribute("aria-expanded") !== "true"));
  });
  document.addEventListener("click", (event) => {
    if (!menu.contains(event.target as Node)) close();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && menu.getAttribute("aria-expanded") === "true") {
      close();
      menu.focus();
    }
  });

  const progress = document.querySelector<HTMLElement>(".scroll-progress");
  const toTop = document.querySelector(".to-top");
  let frame = 0;
  let lastRatio = -1;
  let lastScrolled: boolean | null = null;

  const update = () => {
    frame = 0;
    const travel = document.documentElement.scrollHeight - window.innerHeight;
    const ratio = travel > 0 ? Math.min(window.scrollY / travel, 1) : 0;
    const current =
      ratio >= 0.999
        ? links.at(-1)
        : links.findLast(({ section }) => section.getBoundingClientRect().top <= 120);
    const link = (current ?? links[0]).link;
    if (active !== link) {
      active?.removeAttribute("aria-current");
      active = link;
      active.setAttribute("aria-current", "location");
      byId("current-topic").textContent = active.textContent;
      const sidebar = chapters.parentElement!;
      if (sidebar.scrollHeight > sidebar.clientHeight) {
        const offset = active.getBoundingClientRect().top - sidebar.getBoundingClientRect().top;
        if (offset < 0 || offset + active.offsetHeight > sidebar.clientHeight)
          sidebar.scrollTop += offset - sidebar.clientHeight / 2;
      }
    }
    if (ratio !== lastRatio) {
      lastRatio = ratio;
      progress?.style.setProperty("--progress", ratio.toFixed(4));
    }
    const scrolled = window.scrollY > SCROLL_OFFSET_PX;
    if (scrolled !== lastScrolled) {
      lastScrolled = scrolled;
      toTop?.classList.toggle("is-shown", scrolled);
    }
  };
  const schedule = () => {
    frame ||= window.requestAnimationFrame(update);
  };

  window.addEventListener("scroll", schedule, { passive: true });
  window.addEventListener("resize", schedule, { passive: true });
  new ResizeObserver(schedule).observe(document.body);
  update();
  toTop?.addEventListener("click", () => window.scrollTo({ top: 0, behavior: SCROLL_BEHAVIOR() }));
}

function initTrace() {
  const root = byId("trace-player");
  const $ = byId;
  const dots = TRACE.map((step, index) => {
    const dot = button("trace-dot", "", () => {
      stop();
      show(index);
    });
    dot.dataset.chapter = step.chapter;
    dot.setAttribute("aria-label", `Step ${index + 1}: ${step.title}`);
    const item = el("li");
    item.append(dot);
    $("trace-dots").append(item);
    return dot;
  });

  let current = 0;
  let timer = 0;

  const fold = <K extends "strip" | "status" | "todos">(key: K, upto: number) => {
    for (let index = upto; index >= 0; index -= 1) {
      if (TRACE[index][key] !== undefined) {
        return TRACE[index][key];
      }
    }
    return undefined;
  };

  function show(index: number) {
    current = Math.max(0, Math.min(TRACE.length - 1, index));
    const step = TRACE[current];

    $("trace-chapter").textContent = CHAPTERS[step.chapter];
    $("trace-chapter").dataset.chapter = step.chapter;
    $("trace-count").textContent = `step ${current + 1} / ${TRACE.length}`;
    $("trace-title").textContent = step.title;
    $("trace-text").textContent = step.text;
    $("trace-events").replaceChildren(...step.events.map((event) => el("li", undefined, event)));
    $("trace-where").replaceChildren(
      ...step.where.map((path) => {
        const link = el("a", "path", path.replace("crates/", ""));
        link.href = `${SOURCE_URL}/${path}`;
        link.rel = "noopener";
        return link;
      }),
    );
    for (const lane of $("trace-lanes").children) {
      lane.classList.toggle("on", step.lanes.includes(lane.getAttribute("data-lane") ?? ""));
    }
    for (const layer of document.querySelectorAll(".doc-stack .doc-layer")) {
      layer.classList.toggle("on", step.lanes.includes(layer.getAttribute("data-lane") ?? ""));
    }

    const lines = TRACE.slice(0, current + 1).flatMap((past, at) =>
      (past.log ?? []).map(([kind, text]) => {
        const line = el("p", `tl tl-${kind === "+" ? "add" : kind}`, text);
        line.classList.toggle("fresh", at === current);
        return line;
      }),
    );
    $("trace-log").replaceChildren(...lines);
    $("trace-log").scrollTop = $("trace-log").scrollHeight;

    const todos = fold("todos", current) ?? [];
    $("trace-todos").hidden = todos.length === 0;
    $("trace-todos").replaceChildren(...todos.map(([mark, text]) => todoRow(mark, text)));

    const strip = fold("strip", current) ?? "";
    $("trace-strip").hidden = !strip;
    $("trace-strip").textContent = strip;
    $("trace-status").textContent = fold("status", current) ?? "";

    dots.forEach((dot, at) => {
      dot.classList.toggle("seen", at < current);
      if (at === current) {
        dot.setAttribute("aria-current", "step");
      } else {
        dot.removeAttribute("aria-current");
      }
    });
    $("trace-prev").toggleAttribute("disabled", current === 0);
    $("trace-next").toggleAttribute("disabled", current === TRACE.length - 1);
  }

  function stop() {
    window.clearInterval(timer);
    timer = 0;
    $("trace-play").textContent = "Play";
  }

  function play() {
    if (current === TRACE.length - 1) {
      show(0);
    }
    $("trace-play").textContent = "Pause";
    timer = window.setInterval(() => {
      if (current === TRACE.length - 1) {
        stop();
        return;
      }
      show(current + 1);
    }, PLAY_INTERVAL_MS);
  }

  $("trace-play").addEventListener("click", () => (timer ? stop() : play()));
  $("trace-prev").addEventListener("click", () => {
    stop();
    show(current - 1);
  });
  $("trace-next").addEventListener("click", () => {
    stop();
    show(current + 1);
  });
  root.addEventListener("keydown", (event) => {
    if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
      event.preventDefault();
      stop();
      show(current + (event.key === "ArrowRight" ? 1 : -1));
    }
  });
  show(0);
}

function initHookWalkthrough() {
  const root = byId("hook-walkthrough");
  const stages = Array.from(root.querySelectorAll<HTMLElement>("ol > li"));
  const nav = el("nav");
  nav.setAttribute("aria-label", "Follow one turn");
  const controls = stages.map((stage, index) => {
    const title = stage.querySelector("strong")!.textContent;
    const control = button("ctl", title.split(" · ")[0], () => select(index));
    stage.id = `hook-stage-${index}`;
    control.setAttribute("aria-controls", stage.id);
    nav.append(control);
    return control;
  });
  const all = button("ctl", "Show all", () => select(null));
  nav.append(all);
  root.prepend(nav);
  function select(index: number | null) {
    stages.forEach((stage, i) => {
      stage.hidden = index !== null && index !== i;
      controls[i].setAttribute("aria-pressed", String(index === i));
    });
    all.setAttribute("aria-pressed", String(index === null));
  }
  select(1);
}

function initLoop() {
  const list = byId("loop-nodes");
  let timer = 0;
  const nodes = LOOP_NODES.map((node, index) => {
    const item = el("li", index === LOOP_DECISION ? "loop-node loop-decision" : "loop-node");
    item.dataset.tag = node.tag;
    item.append(
      button("loop-pill", node.label, () => {
        stopAnimation();
        select(index);
      }),
    );
    if (index === LOOP_DECISION) {
      item.append(el("span", "loop-exit", "no → Completed"));
    }
    list.append(item);
    return item;
  });

  function select(index: number) {
    const node = LOOP_NODES[index];
    nodes.forEach((item, at) => item.classList.toggle("on", at === index));
    byId("loop-tag").textContent = node.tag;
    byId("loop-title").textContent = node.title;
    byId("loop-text").textContent = node.text;
    byId("loop-code").textContent = node.code;
  }

  function stopAnimation() {
    window.clearInterval(timer);
    timer = 0;
    list.classList.remove("done");
  }

  byId("loop-animate").addEventListener("click", () => {
    stopAnimation();
    let at = 0;
    select(LOOP_LAP[at]);
    timer = window.setInterval(() => {
      at += 1;
      if (at === LOOP_LAP.length) {
        window.clearInterval(timer);
        timer = 0;
        list.classList.add("done");
        return;
      }
      select(LOOP_LAP[at]);
    }, LOOP_INTERVAL_MS);
  });
  select(0);
}

function toolAccess(tool: (typeof TOOLS)[number], mode: keyof typeof MODES) {
  if (tool.planOnly && mode !== "plan") {
    return "off";
  }
  if (mode !== "ask" || tool.perm === "read") {
    return "ok";
  }
  return tool.perm === "execute" ? "ask" : "off";
}

function initTools() {
  const grid = byId("tool-grid");
  tabList(byId("tool-modes"), MODES, (mode) => {
    grid.replaceChildren(
      ...TOOLS.map((tool) => {
        const access = toolAccess(tool, mode);
        const card = el("li", `tool tool-${access}`);
        card.append(el("code", undefined, tool.name), el("span", `perm perm-${tool.perm}`, tool.perm));
        const badges = el("span", "tool-badges");
        badges.append(
          el(
            "span",
            `badge badge-${access}`,
            access === "ok" ? "offered" : access === "ask" ? "asks first" : "hidden",
          ),
        );
        if (tool.exclusive) {
          badges.append(el("span", "badge badge-ex", "exclusive"));
        }
        card.append(badges);
        return card;
      }),
    );
    byId("tool-mode-note").textContent = MODES[mode];
  });
}

function initModel() {
  const tabs = byId("model-vendors");
  tabList(tabs, VENDORS, (id) => {
    const vendor = VENDORS[id];
    byId("model-tag").textContent = id;
    byId("model-title").textContent = vendor.title;
    byId("model-text").textContent = vendor.text;
    byId("model-code").textContent = vendor.code;
    byId("model-takes").textContent = `takes: ${vendor.takes}`;
  });
}

function schedule(calls: typeof PAR_CALLS) {
  let lockFree = 0;
  return calls.map((call) => {
    const start = call.exclusive ? lockFree : 0;
    if (call.exclusive) {
      lockFree = start + call.dur;
    }
    return { ...call, start, end: start + call.dur };
  });
}

function initParallel() {
  const rows = byId("par-rows");
  const plan = schedule(PAR_CALLS);
  const total = Math.max(...plan.map((call) => call.end));
  const finished = byId("par-finished");
  const history = byId("par-history");
  const clock = byId("par-clock");
  let frame = 0;

  const bars = plan.map((call, index) => {
    const row = el("li", "par-row");
    const label = el("span", "par-label");
    label.append(
      el("b", undefined, `${index + 1}`),
      el("code", undefined, call.name),
      el("span", undefined, call.arg),
    );
    if (call.exclusive) {
      label.append(el("span", "badge badge-ex", "exclusive"));
    }
    const track = el("span", "par-track");
    if (call.start > 0) {
      const wait = el("span", "par-wait");
      wait.style.width = `${(call.start / total) * 100}%`;
      track.append(wait);
    }
    const bar = el("span", "par-bar");
    bar.style.left = `${(call.start / total) * 100}%`;
    track.append(bar);
    row.append(label, track);
    rows.append(row);
    return bar;
  });

  function render(time: number) {
    clock.textContent = `t = ${time.toFixed(1)}s`;
    plan.forEach((call, index) => {
      const progress = Math.max(0, Math.min(1, (time - call.start) / call.dur));
      bars[index].style.width = `${(progress * call.dur * 100) / total}%`;
      bars[index].classList.toggle("done", progress === 1);
    });
    const landed = plan
      .map((call, index) => ({ call, index }))
      .filter(({ call }) => call.end <= time)
      .sort((a, b) => a.call.end - b.call.end);
    finished.replaceChildren(
      ...landed.map(({ call, index }) =>
        el("li", undefined, `#${index + 1} ${call.name} · ${call.end.toFixed(1)}s`),
      ),
    );
    history.replaceChildren(
      ...(time >= total
        ? plan.map((call, index) => el("li", undefined, `tool_result #${index + 1} ${call.name}`))
        : []),
    );
  }

  byId("par-run").addEventListener("click", () => {
    window.cancelAnimationFrame(frame);
    if (REDUCED_MOTION.matches) {
      render(total);
      return;
    }
    const started = performance.now();
    const tick = (now: number) => {
      const time = Math.min(total, (now - started) / 1000);
      render(time);
      if (time < total) {
        frame = window.requestAnimationFrame(tick);
      }
    };
    frame = window.requestAnimationFrame(tick);
  });
  render(0);
}

function initPlan() {
  const steps = byId("plan-steps");
  const stack = byId("plan-stack");
  const layers = PROMPT_LAYERS.map((layer) => {
    const item = el("li", layer.frozen ? "layer frozen on" : "layer", layer.label);
    stack.append(item);
    return item;
  });
  const chips = PLAN_STEPS.map((step, index) => {
    const item = el("li");
    const chip = button("plan-chip", step.label, () => select(index));
    item.append(chip);
    steps.append(item);
    return chip;
  });

  function select(index: number) {
    const step = PLAN_STEPS[index];
    chips.forEach((chip, at) => chip.setAttribute("aria-pressed", String(at === index)));
    byId("plan-title").textContent = `${index + 1}. ${step.label}`;
    byId("plan-text").textContent = step.text;
    PROMPT_LAYERS.forEach((layer, at) => {
      if (!layer.frozen) {
        layers[at].classList.toggle("on", step.layers.includes(layer.id));
      }
    });
    const todos = byId("plan-todos");
    todos.replaceChildren(...step.todos.map(([mark, text]) => todoRow(mark, text)));
    if (step.todos.length === 0) {
      todos.append(el("li", "todo-empty", "no list · the widget takes no space"));
    }
    if (step.rejected) {
      todos.append(el("li", "todo-error", "✗ todo_write failed: more than one in_progress item"));
    }
  }
  select(0);
}

function initSubagents() {
  const life = byId("life");
  const chips = LIFE.map((state) => {
    const chip = button(`life-chip life-${state.id}`, state.label, () => select(state));
    return chip;
  });
  const [pending, running, ...ends] = chips;
  const terminal = el("span", "life-ends");
  terminal.append(...ends);
  life.append(pending, el("span", "life-arrow", "→"), running, el("span", "life-arrow", "→"), terminal);

  function select(state: (typeof LIFE)[number]) {
    chips.forEach((chip, index) => chip.setAttribute("aria-pressed", String(LIFE[index] === state)));
    byId("life-text").textContent = state.text;
  }
  select(LIFE[0]);

  const seq = byId("sub-seq");
  tabList(byId("sub-modes"), DELIVERY, (mode) => {
    seq.replaceChildren(...DELIVERY[mode].map((line) => el("li", undefined, line)));
  });
}

function initQuiz() {
  const quiz = byId("quiz");
  for (const item of QUIZ) {
    const card = el("li", "quiz-card");
    const verdict = el(
      "p",
      `quiz-verdict ${item.keep ? "quiz-yes" : "quiz-no"}`,
      `${item.keep ? "Yes" : "No"} — ${item.why}`,
    );
    verdict.hidden = true;
    const reveal = button("ctl", "Would it?", () => {
      verdict.hidden = false;
      reveal.remove();
    });
    card.append(el("p", "quiz-text", item.text), reveal, verdict);
    quiz.append(card);
  }
}

function initPhases() {
  const map = byId("phase-map");
  const chips = PHASES.map((phase) => {
    const chip = button(`phase-chip phase-${phase.id}`, phase.label, () => select(phase));
    map.append(chip);
    return chip;
  });
  function select(phase: (typeof PHASES)[number]) {
    chips.forEach((chip, index) => chip.setAttribute("aria-pressed", String(PHASES[index] === phase)));
    byId("phase-text").textContent = phase.text;
  }
  select(PHASES[0]);
}

initTrace();
initLoop();
initHookWalkthrough();
initTools();
initModel();
initParallel();
initPlan();
initSubagents();
initQuiz();
initPhases();
initScrollChrome();
