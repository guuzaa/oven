import type en from "../i18n/en";
import { typesafeI18nObject } from "typesafe-i18n";
const messages: typeof en.demo = JSON.parse(document.getElementById("trace-player")!.dataset.messages!);
const m = typesafeI18nObject(document.documentElement.lang, messages);
const SOURCE_URL = "https://github.com/guuzaa/oven/blob/master";
const PLAY_INTERVAL_MS = 3_200;
const LOOP_INTERVAL_MS = 750;
const REDUCED_MOTION = window.matchMedia("(prefers-reduced-motion: reduce)");
const SCROLL_OFFSET_PX = 480;
const SCROLL_BEHAVIOR = () => (REDUCED_MOTION.matches ? "auto" : "smooth");

const CHAPTERS: Record<string, string> = {
  start: m.boot(),
  input: m.input(),
  loop: m.loop(),
  tools: m.tools(),
  plan: m.plan(),
  subagent: m.subagent(),
  memory: m.memory(),
  finish: m.ending(),
};
const TODO_MARKS: Record<string, string> = { " ": "[ ]", "~": "[~]", x: "[x]", "-": "[-]" };

const TRACE = [
  {
    chapter: "start",
    title: m.start(),
    text: m.startBody(),
    lanes: ["app", "mem", "host"],
    events: ["AppState { levels: { phase: Idle, mode: Plan, … } }"],
    where: ["runtime/init.lua", "crates/oven-app/src/api/builder.rs", "crates/oven-mem/src/store.rs"],
    log: [["d", m.introLog()]],
    status: m.planIdle(),
  },
  {
    chapter: "input",
    title: m.enter(),
    text: m.enterBody(),
    lanes: ["tui", "app"],
    events: ['Input::Chat("add a --json flag to `tiny ls`")'],
    where: ["crates/oven-tui/src/runtime/ui/keys.rs", "crates/oven-app/src/api/input.rs"],
    log: [["u", m.inputLog()]],
    status: m.sending(),
  },
  {
    chapter: "input",
    title: m.begin(),
    text: m.beginBody(),
    lanes: ["app"],
    events: ["phase = Running { turn_id: 7 }"],
    where: ["crates/oven-app/src/runtime/turn.rs"],
    status: m.working(),
  },
  {
    chapter: "loop",
    title: m.run(),
    text: m.runBody(),
    lanes: ["agent"],
    events: ["Turn(Started)"],
    where: ["crates/oven-agent/src/runtime/agent/step.rs"],
  },
  {
    chapter: "loop",
    title: m.build(),
    text: m.buildBody(),
    lanes: ["agent"],
    events: ["Turn(StepStarted { index: 1 })"],
    where: ["crates/oven-agent/src/runtime/agent/request.rs", "runtime/prompts/plan.md"],
  },
  {
    chapter: "loop",
    title: m.stream(),
    text: m.streamBody(),
    lanes: ["llm", "agent", "tui"],
    events: [
      "Stream(ThinkingDelta { … }) ×n",
      "Stream(ThinkingDone { duration_ms: 2140 })",
      "Usage { input_tokens: 9120, … }",
    ],
    where: ["crates/oven-agent/src/runtime/agent/request.rs"],
    log: [["k", m.thoughtLog()]],
  },
  {
    chapter: "tools",
    title: m.both(),
    text: m.bothBody(),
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
      ["t", m.planLog()],
      ["t", m.exploreLog()],
    ],
    todos: [
      ["~", m.find()],
      [" ", m.flag()],
      [" ", m.test()],
    ],
    status: m.first(),
  },
  {
    chapter: "subagent",
    title: m.explore(),
    text: m.exploreBody(),
    lanes: ["app", "agent", "host"],
    events: ["explore#1 · Turn(Started)", "explore#1 · Tool(Started { grep })", "wake → AppState.subagents"],
    where: ["runtime/tools/task.lua", "crates/oven-app/src/capabilities/subagent.rs"],
    strip: m.strip(),
  },
  {
    chapter: "subagent",
    title: m.report(),
    text: m.reportBody(),
    lanes: ["app", "agent"],
    events: ["Tool(Finished { task: Success })", "Turn(StepFinished { index: 1, stop: ToolUse })"],
    where: ["crates/oven-app/src/capabilities/subagent.rs"],
    log: [["o", m.reportLog()]],
    strip: m.doneStrip(),
  },
  {
    chapter: "tools",
    title: m.edit(),
    text: m.editBody(),
    lanes: ["agent", "host", "tui"],
    events: [
      "Turn(StepStarted { index: 2 })",
      "Tool(Started { file_edit })",
      "Tool(Finished { file_edit })",
      "TodosChanged { … }",
    ],
    where: ["runtime/tools/file_edit.lua", "crates/oven-host/src/filesystem.rs"],
    log: [
      ["t", m.editLog()],
      ["+", "  + #[arg(long)] json: bool,"],
      ["+", "  + if args.json { return print_json(&entries); }"],
    ],
    todos: [
      ["x", m.find()],
      ["~", m.flag()],
      [" ", m.test()],
    ],
    status: m.second(),
  },
  {
    chapter: "tools",
    title: m.tests(),
    text: m.testsBody(),
    lanes: ["agent", "host", "tui"],
    events: ["Tool(Started { bash })", "Tool(Finished { bash: Success })"],
    where: ["runtime/tools/bash.lua", "crates/oven-host/src/command.rs"],
    log: [
      ["t", m.testLog()],
      ["o", "  test ls::prints_json ... ok"],
      ["o", "  test result: ok. 14 passed"],
    ],
    status: m.third(),
  },
  {
    chapter: "plan",
    title: m.reminder(),
    text: m.reminderBody(),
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
    log: [["t", m.completedLog()]],
    todos: [
      ["x", m.find()],
      ["x", m.flag()],
      ["x", m.test()],
    ],
    status: m.fourth(),
  },
  {
    chapter: "memory",
    title: m.remember(),
    text: m.rememberBody(),
    lanes: ["agent", "mem", "host"],
    events: ["Tool(Finished { memory_write: created })"],
    where: ["runtime/tools/memory_write.lua", "crates/oven-mem/src/store.rs"],
    log: [["t", m.memoryLog()]],
  },
  {
    chapter: "finish",
    title: m.answer(),
    text: m.answerBody(),
    lanes: ["llm", "agent", "tui"],
    events: [
      "Turn(StepStarted { index: 5 })",
      "Stream(TextDelta { … }) ×n",
      "Turn(StepFinished { index: 5, stop: FinalAnswer })",
      "Turn(Completed { usage, duration_ms })",
    ],
    where: ["crates/oven-agent/src/runtime/agent/step.rs"],
    log: [["a", m.answerLog()]],
    status: m.finishing(),
  },
  {
    chapter: "finish",
    title: m.wrap(),
    text: m.wrapBody(),
    lanes: ["app", "host"],
    events: ["AppState { levels: AppLevels { … }, history }", "phase = Idle"],
    where: ["crates/oven-app/src/runtime/mod.rs", "crates/oven-app/src/core/session.rs"],
    status: m.context(),
  },
  {
    chapter: "finish",
    title: m.fold(),
    text: m.foldBody(),
    lanes: ["agent", "tui"],
    events: ["Turn(Started)", "TodosChanged { [] }"],
    where: ["crates/oven-agent/src/runtime/agent/mod.rs"],
    log: [["u", m.nextLog()]],
    todos: [],
    status: m.working(),
  },
];

const LOOP_NODES = [
  {
    label: "run()",
    tag: "turn",
    title: m.open(),
    text: m.openBody(),
    code: `sink.emit(Turn(Started));
self.dismiss_finished_todos(sink);
self.history.push(Message::user_text(input));
select! { _ = cancelled() => Err(cancelled()), res = turn => res }`,
  },
  {
    label: "StepStarted",
    tag: "step",
    title: m.count(),
    text: m.countBody(),
    code: `for _ in 0..policy.max_iters {
    index += 1;
    sink.emit(Turn(StepStarted { index }));
    let step = self.step(sink, ctx).await?;`,
  },
  {
    label: "build_request",
    tag: "step",
    title: m.request(),
    text: m.requestBody(),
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
    title: m.stream(),
    text: m.streamDetails(),
    code: `complete_streaming(router.as_ref(), &req, &options, |event| {
    forward ThinkingDelta / TextDelta,
})
.await?`,
  },
  {
    label: m.commitLabel(),
    tag: "step",
    title: m.commit(),
    text: m.commitBody(),
    code: `self.history.push(Message::assistant(response.content));
self.history.record_usage(usage);
sink.emit(AgentEvent::Usage { usage });`,
  },
  {
    label: m.toolQuestion(),
    tag: "decision",
    title: m.decision(),
    text: m.decisionBody(),
    code: `if !response.has_tool_calls() {
    return Ok(Step { text, calls: vec![], usage }); // is_final()
}`,
  },
  {
    label: "plan_calls",
    tag: "tools",
    title: m.resolve(),
    text: m.resolveBody(),
    code: `PlannedCall { call_id, name, input, view, todos, exclusive, tool }`,
  },
  {
    label: "gate_calls",
    tag: "tools",
    title: m.gate(),
    text: m.gateBody(),
    code: `match mode.tool_access(tool.caps().permission) {
    Hidden => Refused(Rejected { .. }),
    RequiresApproval => ctx.approve(call_id, name, view).await,
    Allowed => Run(tool),
}`,
  },
  {
    label: "run_calls",
    tag: "tools",
    title: m.parallel(),
    text: m.parallelBody(),
    code: `for call in planned { sink.emit(Tool(Started { .. })); running.push(run(call)); }
while let Some(done) = running.next().await {
    sink.emit(Tool(Finished { .. }));
}`,
  },
  {
    label: "commit_calls",
    tag: "tools",
    title: m.order(),
    text: m.orderBody(),
    code: `for (call, record) in planned.zip(records) {
    self.commit_todo(call, sink);
    self.history.push(Message::tool_result(call.id, record.summary, record.is_error));
}
self.note_todo_round(wrote_todo);`,
  },
  {
    label: m.steer(),
    tag: "step",
    title: m.followup(),
    text: m.followupBody(),
    code: `for text in ctx.take_pending() {
    self.history.push(Message::user_text(text.clone()));
    sink.emit(Turn(UserAppended { text }));
}`,
  },
  {
    label: "StepFinished",
    tag: "step",
    title: m.finish(),
    text: m.finishBody(),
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
  agent: m.agentMode(),
  plan: m.planMode(),
  ask: m.askMode(),
};

const VENDORS = {
  deepseek: {
    title: m.deepseek(),
    text: m.deepseekBody(),
    code: `reasoning_effort: "high"`,
    takes: "none · low · high · max",
  },
  moonshot: {
    title: m.moonshot(),
    text: m.moonshotBody(),
    code: `reasoning_effort: "max"        // kimi-k3
thinking: { type: "enabled" }   // kimi-k2.6`,
    takes: "kimi-k3: low · high · max · kimi-k2.6: on / off",
  },
  zhipu: {
    title: m.zhipu(),
    text: m.zhipuBody(),
    code: `thinking: { type: "enabled" }`,
    takes: "on / off",
  },
  xai: {
    title: m.xai(),
    text: m.xaiBody(),
    code: `reasoning: { effort: "high" }   // the Responses protocol`,
    takes: "low · medium · high · xhigh",
  },
  minimax: {
    title: m.minimax(),
    text: m.minimaxBody(),
    code: `reasoning_effort: "high"          // MiniMax-M3.1-Flash
thinking: { type: "disabled" }      // MiniMax-M3
reasoning_split: true`,
    takes: "M3.1-Flash: low · medium · high · xhigh · max · M3: on / off",
  },
};

const PAR_CALLS = [
  { name: "grep", arg: '"fn ls"', dur: 1.2 },
  { name: "file_edit", arg: "src/ls.rs", dur: 1.6, exclusive: true },
  { name: "task", arg: m.reviewFlags(), dur: 4.0 },
  { name: "file_edit", arg: "src/cli.rs", dur: 1.0, exclusive: true },
  { name: "bash", arg: "cargo check", dur: 3.0 },
];

const PROMPT_LAYERS = [
  { id: "base", label: "system_prompt.md", frozen: true },
  { id: "env", label: m.envLabel(), frozen: true },
  { id: "instr", label: m.instructionsLabel(), frozen: true },
  { id: "skills", label: "## Available Skills", frozen: true },
  { id: "memory", label: m.catalogLabel(), frozen: true },
  { id: "plan", label: "# Plan Mode" },
  { id: "todo", label: "user ## Current TODO list" },
  { id: "remind", label: "user <reminder>" },
];
const PLAN_STEPS = [
  {
    label: m.agent(),
    text: m.agentBody(),
    layers: [],
    todos: [],
  },
  {
    label: "Shift+Tab → plan",
    text: m.selectBody(),
    layers: ["plan"],
    todos: [],
  },
  {
    label: "todo_write ×3",
    text: m.writeBody(),
    layers: ["plan", "todo"],
    todos: [
      ["~", m.find()],
      [" ", m.flag()],
      [" ", m.test()],
    ],
  },
  {
    label: m.skip(),
    text: m.skipBody(),
    layers: ["plan"],
    todos: [
      ["~", m.find()],
      [" ", m.flag()],
      [" ", m.test()],
    ],
  },
  {
    label: m.progress(),
    text: m.progressBody(),
    layers: ["plan", "todo"],
    todos: [
      ["x", m.find()],
      ["~", m.flag()],
      [" ", m.test()],
    ],
  },
  {
    label: m.invalid(),
    text: m.invalidBody(),
    layers: ["plan", "remind"],
    todos: [
      ["x", m.find()],
      ["~", m.flag()],
      [" ", m.test()],
    ],
    rejected: true,
  },
  {
    label: m.done(),
    text: m.doneBody(),
    layers: ["plan", "todo"],
    todos: [
      ["x", m.find()],
      ["x", m.flag()],
      ["x", m.test()],
    ],
  },
  {
    label: m.next(),
    text: m.nextBody(),
    layers: ["plan"],
    todos: [],
  },
];

const LIFE = [
  {
    id: "pending",
    label: m.pending(),
    text: m.pendingBody(),
  },
  {
    id: "running",
    label: m.running(),
    text: m.runningBody(),
  },
  {
    id: "completed",
    label: m.completed(),
    text: m.completedBody(),
  },
  {
    id: "failed",
    label: m.failed(),
    text: m.failedBody(),
  },
  {
    id: "cancelled",
    label: m.cancelled(),
    text: m.cancelledBody(),
  },
];
const DELIVERY = {
  foreground: [
    m.foregroundTask({ call: 'task { role: "explore", description, prompt }' }),
    m.handle(),
    m.waiting(),
    m.transcript(),
    m.result(),
  ],
  background: [
    m.backgroundTask({ call: "task { …, background: true }" }),
    m.immediate(),
    m.alongside(),
    m.later({ call: 'task_output { name: "explore#1" }' }),
    m.linked(),
  ],
};

const QUIZ = [
  {
    text: m.fact(),
    keep: true,
    why: m.factWhy(),
  },
  {
    text: m.preference(),
    keep: true,
    why: m.preferenceWhy(),
  },
  {
    text: m.temporary(),
    keep: false,
    why: m.temporaryWhy(),
  },
  {
    text: m.file(),
    keep: false,
    why: m.fileWhy(),
  },
  {
    text: m.secret(),
    keep: false,
    why: m.secretWhy(),
  },
  {
    text: m.procedure(),
    keep: false,
    why: m.procedureWhy(),
  },
];

const PHASES = [
  {
    id: "idle",
    label: m.idle(),
    text: m.idleBody(),
  },
  {
    id: "running",
    label: m.running(),
    text: m.busyBody(),
  },
  {
    id: "awaiting",
    label: m.awaiting(),
    text: m.awaitingBody(),
  },
  {
    id: "cancelling",
    label: m.cancelling(),
    text: m.cancellingBody(),
  },
  {
    id: "compacting",
    label: m.compacting(),
    text: m.compactingBody(),
  },
  {
    id: "shutting",
    label: m.shutting(),
    text: m.shuttingBody(),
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
    const tab = button(
      "tab",
      id === "foreground" ? m.foreground() : id === "background" ? m.background() : id,
      () => select(id),
    );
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
    dot.setAttribute("aria-label", `${m.step()} ${index + 1}: ${step.title}`);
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
    $("trace-count").textContent = `${m.step()} ${current + 1} / ${TRACE.length}`;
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
    $("trace-play").textContent = m.play();
  }

  function play() {
    if (current === TRACE.length - 1) {
      show(0);
    }
    $("trace-play").textContent = m.pause();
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
  nav.setAttribute("aria-label", m.follow());
  const controls = stages.map((stage, index) => {
    const title = stage.querySelector("strong")!.textContent;
    const control = button("ctl", title.split(" · ")[0], () => select(index));
    stage.id = `hook-stage-${index}`;
    control.setAttribute("aria-controls", stage.id);
    nav.append(control);
    return control;
  });
  const all = button("ctl", m.all(), () => select(null));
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
      item.append(el("span", "loop-exit", m.exit()));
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
            access === "ok" ? m.offered() : access === "ask" ? m.asks() : m.hidden(),
          ),
        );
        if (tool.exclusive) {
          badges.append(el("span", "badge badge-ex", m.exclusive()));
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
    byId("model-takes").textContent = `${m.takes()}: ${vendor.takes}`;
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
      label.append(el("span", "badge badge-ex", m.exclusive()));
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
      todos.append(el("li", "todo-empty", m.empty()));
    }
    if (step.rejected) {
      todos.append(el("li", "todo-error", m.error()));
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
      `${item.keep ? m.yes() : m.no()} — ${item.why}`,
    );
    verdict.hidden = true;
    const reveal = button("ctl", m.reveal(), () => {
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
