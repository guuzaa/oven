# Oven protocol

Oven is a task console for coordinating coding agents. The desktop client has a workspace sidebar on the left, a session in the center and a workbench on the right. A workspace groups sessions by root directory. Each open session keeps its own workbench tabs.

The [desktop model](../crates/desktop/app/src/model/page.rs) reads the ordered blocks of a session as input and response pages. A page can span saved history and the live stream. [Render slices](../crates/desktop/app/src/desktop/session/activity/slices.rs) let the UI display long blocks incrementally. The protocol still carries messages and events, and the desktop derives page boundaries locally. See [Desktop Markdown](desktop-markdown.md).

Record the expected impact on startup time, resident memory, artifact size and user steps before choosing an implementation. Compare against the same release build on the same platform. See the [local session startup measurements](startup.md) and [session wire format](session-wire.md).

The [JavaScript plugin runtime](plugins.md) illustrates this boundary. The App owns approvals and registrations, the agent controls the loop and the clients render shared state. External plugin callbacks run on a worker after approval. The [runtime profile](runtime.md) also uses embedded JavaScript for built-in tools and commands. See the [QuickJS measurements](plugin-decisions.md).

The [oven-plugin contract](../crates/oven-plugin/src/lib.rs) separates source discovery and loading (`Runtime`), callback execution and lifecycle (`Instance`), and services scoped to one invocation (`Host`). The app selects one backend per builder with `AppBuilder::with_plugin_runtime`. The default is `oven_js::JsRuntime`. Embedders can implement `oven_app::plugin::Runtime` with a distinct stable ID. Its snapshot must include every executable resource. Discovery runs before consent and must only read metadata and source. The app validates registrations and dispatches requests using the same grant and turn lifecycle across backends.

The JavaScript worker sends owned requests through a bounded channel. The waiting app future handles I/O and reads on the app runtime. The agent supplies explicitly opted-in read tools after step filters have been applied. The callback can only use that step's tools while the app is awaiting it.

Oven splits four concepts:

```text
Command  ──→  Runtime  ──→  Event Stream
                         └─→  State

Message  ←──────────────→  History / Session
```

| Concept | Meaning |
| --- | --- |
| **Command** | A request to do something (`oven_proto::Command`) |
| **Message** | What is in the LLM conversation |
| **Event** | What happened while running (`oven_proto::AppEvent`) |
| **State** | What the system is now (`oven_proto::AppState`) |

Commands never contain events. Events never contain commands. Turn streaming is not the same as session history.

The vocabulary behind all four is named in one crate, `oven-proto`, so a
frontend can depend on the protocol without the runtime behind it. It is
documented in [`oven-proto.md`](./oven-proto.md).

```text
                        ┌──────────────┐
                        │   oven-tui   │
                        └──────┬───────┘
                               │ App::apply(Command) · App::classify
                               ▼
                     ┌──────────────────┐
                     │   App Runtime    │
                     │                  │
                     │   AppState  ◄────┤ watch
                     │       ▲          │
                     │       │          │
                     │     Agent        │
                     └───────┼──────────┘
                             │ AgentEventEnvelope
             ┌───────────────┼──────────────┐
             ▼               ▼              ▼
         Lifecycle         Stream          Tool
```

## Crate ownership

| Crate | Owns |
| --- | --- |
| `oven-llm` | `Message`, `Usage`, provider I/O, the retry policy and the report of what a call cost |
| `oven-errors` | Shared error codes, recovery guidance, localized messages and diagnostic filtering |
| `oven-proto` | Protocol vocabulary, including `Command`, `AppEvent`, `AppState` and `AgentEvent`, and local session update codecs |
| `oven-agent` | `Agent`, `RouterHandle`, `TurnContext`, `RunPolicy`, turn execution, tool protocol, `Selection` (the mode and model the next step runs with), the `RequestSink` a turn asks the user on, the history buffer and its projection rules, the `SubagentSpawner` protocol |
| `oven-host` | Workspace filesystem access, path confinement, process execution, command-output decoding, directory walking, size-based log rotation, line diffs |
| `oven-mem` | Durable memory: `Memory`, limits, id validation, file format, `MemoryStore`, catalog rendering |
| `oven-plugin` | Plugin runtime, instance and host contracts |
| `oven-js` | Embedded QuickJS, source snapshots, profiles and callback execution |
| [`oven-desktop`](../crates/desktop/app/) | Workspace navigation, sessions, workbench tools, plugin reviews and packaging |
| [`oven-ui`](../crates/desktop/ui/) | Shared GPUI components, theme and translations |
| [`oven-icons`](../crates/desktop/icons/) | Embedded desktop icons and provider logos |
| `oven-app` | Plugin approvals, registration and host services, `App`, `AppBuilder`, the app runtime actor, session persistence, local-shell orchestration, subagent supervision, memory tools, `/memory`, tracing subscriber install, the tracing projection of the agent event stream |
| [`oven-cli`](oven-cli.md) | Build the `oven` executable, select the run mode, open sessions and handle `oven model`, `oven mem` and `oven trace` |
| `oven-tui` | Render events and state, handle terminal input and send commands |

`oven-proto` defines the vocabulary a frontend and the app runtime share.
It uses `oven-llm` for messages and tokens, `oven-errors` for error reports,
serde for JSON and rkyv for stream deltas and history snapshots. A frontend that speaks it can be written without the agent runtime in its
dependency tree. It is documented in [`oven-proto.md`](./oven-proto.md).

`oven-host` is infrastructure, not the app actor. The app runtime owns application state and command dispatch; `oven-host` only provides reusable capabilities with no dependency on Agent or App domain types.

### `oven-agent` layers

`oven-agent` is layered; a layer reaches only into the ones below it.

```text
runtime        the Agent driver: one provider round trip and the tools it asked for
core           nouns and their pure rules: identity, events, history and its
               records, the turn context, the user-request protocol, tool views,
               the tool protocol
```

| Layer | Path | Owns |
| --- | --- | --- |
| `runtime` | `runtime/agent/mod.rs` | the `Agent` handle: tools, history, router, the mode and model the next step runs with |
| | `runtime/agent/request.rs` | one provider request and its reply: streamed when the provider streams, one shot otherwise |
| | `runtime/agent/step.rs` | one round trip and the tools it asked for: gating, approvals, calls in flight, result order |
| | `runtime/agent/notify.rs` | the thinking window, the duration of a call, the tool-output cap |
| | `runtime/compact.rs` | compaction: replace the history with an LLM-written summary |
| `core` | `core/history/` | the message buffer, and the rules that project it into records |
| | `core/turn.rs` | `TurnContext`, `RunPolicy`, `Step`, `TurnOutput` |
| | `core/interaction.rs` | the user-request protocol: one request out, one reply back |
| | `core/tool.rs` | the `Tool` protocol: what a call is, what it may do, what it leaves behind |
| | `core/subagent.rs` | the spawner protocol |

A noun a lower layer needs lives in the lower layer: `ToolCaps` is core
vocabulary that a tool declares, so it sits in `core` rather than beside the
tools that produce it. The nouns a **frontend** needs live one layer lower
still, in `oven-proto`: `AgentEvent`, `ToolView`, `ToolPermission`,
`AgentMode`, `TodoList` and `NodeInfo` are all part of the protocol, so the
crate that speaks it owns them. The
public surface is pinned by `crates/oven-agent/tests/public_api.rs` and
`crates/oven-proto/tests/public_api.rs`, so moving a module behind a layer
cannot move a path.

### `oven-tui` layers

`oven-tui` is layered; a layer reaches only into the ones below it.

```text
runtime     the Ui actor: the event loop, the projection of app events onto
            the screen, and the keys that reach the widgets
widgets     one component per screen region
core        the vocabulary the widgets share and the pure rules between them
platform    the OS the screens draw on
```

| Layer | Path | Owns |
| --- | --- | --- |
| `runtime` | `runtime/ui/mod.rs` | the `Ui` handle: the event loop, the queue flush, quitting |
| | `runtime/ui/event.rs` | app events onto the screen |
| | `runtime/ui/keys.rs` | terminal input, the key router, the `Esc` decision |
| | `runtime/ui/prompt.rs` | the overlay prompts and the answers they take |
| | `runtime/ui/views.rs` | one transcript per subagent, the strip's selection and hold, the viewer |
| | `runtime/ui/draw.rs` | the frame and the composer hint |
| `widgets` | `widgets/transcript/`, `widgets/input.rs`, the bands and modals | one component per screen region |
| `core` | `core/component.rs`, `theme.rs`, `layout.rs` | the component contract, the styles, the screen geometry |
| | `core/esc.rs`, `core/hint.rs`, `core/keys.rs`, `core/paste.rs`, `core/shell.rs` | the rules the widgets would otherwise apply twice |
| `platform` | `platform/terminal.rs`, `platform/clipboard.rs` | raw-mode lifecycle; `arboard`, then OSC52 |

TUI internals are documented in [`oven-tui.md`](./oven-tui.md), the app layer in
[`oven-app.md`](./oven-app.md), and subagents — with the seams they leave for
loop and graph engineering — in [`subagents.md`](./subagents.md).

The dependency direction is:

```text
oven-cli ───────┐
   │            │
   ▼            ▼
oven-tui ──► oven-app ──► oven-agent ──► oven-llm
                │             │                ▲
                │             └──► oven-proto ┘
                ├─────────────┴──► oven-host
                └──► oven-mem ──► oven-host
```

`oven-proto` sits below `oven-agent` and below `oven-app`: the agent reports
its events through it, and the app publishes its state and its commands
through it. Nothing above it re-implements the vocabulary, and nothing above
it re-exports it either: `oven-agent` and `oven-app` name the protocol where
they use it, so a crate that needs an event depends on `oven-proto` for it.

`oven-host` may depend on operating-system and third-party implementation crates such as Tokio and `ignore`, but those types do not appear in its public API. Consumers use host-owned types such as `WalkEntry`, `PathError`, and `CommandError`. Pattern matching remains an Agent concern.

## Infrastructure boundary

`oven-host` isolates external side effects from Agent orchestration:

| Capability | Host API | Agent/App responsibility |
| --- | --- | --- |
| Workspace paths | `resolve_within` | Parse tool arguments and map errors to domain errors |
| File access | `write` | Choose paths and content; read files and map errors to domain errors |
| Process execution | `run_shell_command` | Choose command, timeout, cancellation, and event formatting |
| Output decoding | `decode_command_output` | Render decoded stdout/stderr and exit status |
| File discovery | `walk_dir` (files only), `walk_all` (+ directories), `WalkEntry` | Apply glob/grep semantics and result limits |
| Log files | `RotatingFile` | Install the tracing subscriber at process start (`oven-app::log`); emit spans from agent/app |

The host facade deliberately does not know about `AgentError`, `Tool`, `AgentEvent`, `AppEvent`, or `AppState`. This keeps the infrastructure reusable and prevents a dependency cycle.

`oven-agent` retains the `Tool` trait because it describes the Agent protocol.
The capabilities themselves live in `oven-app`, so the driver never names a tool
it was not handed. Concrete tools adapt that protocol to host capabilities:

```text
oven-agent::Tool
  ├── FileReadTool / FileEditTool / SkillReadTool ──► tokio::fs
  ├── FileWriteTool / FileEditTool                ──► oven-host write
  ├── BashTool                                    ──► oven-host process
  ├── GlobTool / GrepTool                         ──► globset + regex + oven-host walk
  ├── WebFetchTool                                ──► reqwest
  ├── TaskTool / TaskOutputTool                   ──► oven-agent SubagentSpawner (oven-app implements it)
  └── memory_read / memory_write / memory_forget  ──► oven-mem MemoryStore
```

`Tool::run(&self, args, cx: &TurnContext)` receives the whole run context rather
than a bag of options, so a tool that starts work of its own — a subagent, a
nested loop — inherits the run it was called from instead of guessing. Tools
mount as `Arc<dyn Tool>`: the driver and every subagent it spawns share one
instance each, so spawning never reconnects an MCP server.

A call to a tool that is not mounted is refused, and the refusal names the tool
it most likely meant: `unknown tool: file_reads. Did you mean file_read?`. The
nearest mounted tool is offered — a name in another case, the same words in
another order, a word the tool carries, a misspelled word, a name that lost its
separator — so the next round can call the right one. A name that resembles
nothing mounted is left alone, which is better than naming a tool the model
did not mean.

## App facade

`App` is the only public app-runtime handle. `AppHandle` is gone. `AppBuilder` loads config, skills, tools, and MCP, then `open()` / `open_session()` spawns the actor. This app runtime is distinct from the `oven-host` infrastructure crate: the former coordinates commands and state, while the latter performs isolated filesystem and process operations.

```text
AppBuilder ──open──► App ──apply(Command)──► mailbox ──► Runtime
                     │
                     ├── cancel() · set_mode() · respond() · stop_subagent(s)()  → same mailbox
                     ├── subscribe()    → Arc<AppEvent>
                     └── watch_state()  → AppState
```

`App::apply` is the one entry a transport needs: it takes a protocol
`Command` and reports what it did. The methods beside it are the same
commands spelled out, for callers that stay in Rust. A frontend that wants to
submit something asks `App::classify` for the classification first: the app
owns the slash registry, so it is the one that reads the text.

## IDs

```text
AppId
 └── AgentId            the conversation driver, or a subagent it spawned
       └── TurnId          created by whoever runs the turn
             └── ToolCallId  created by the agent
```

IDs start at 1. There is no `Default` sentinel of `0`.

The runtime assigns each turn a `TurnId` and passes it to `Agent::run` through `TurnContext`. The context carries a run policy and channels for selection snapshots and user requests. Standalone agents use their local selection.

`AgentId` is ordered, which is what lets a frontend keep one view per subagent in a `BTreeMap` with a stable order.

---

# Inputs

TUI / CLI → runtime, through a `Command`. Every request a frontend makes is
one, and `App::apply` is the single entry that applies it:

```rust
pub enum Command {
    Submit { input: Input },
    Schedule { input: Input, delivery: Delivery },
    DeliverNow { id: InputId, turn_id: TurnId },
    Withdraw { id: InputId },
    Rewind,
    Cancel { turn_id: TurnId },
    CancelCompaction { id: TurnId },
    SetMode { mode: AgentMode },
    Respond { request_id: UserRequestId, response: UserResponse },
    StopSubagent { id: AgentId },
    StopSubagents,
}
```

A command carries an `Input`, not raw text:

```rust
pub enum Input {
    Chat(String),
    Shell(String),
    Slash { name: String, args: String },
    Rewind,
}
```

The app owns the slash registry, so it is the one that classifies: a frontend
asks `App::classify` for the classification and sends the result. No text is
read twice — a message that was parked and taken back goes out as it was
classified — and callers never sniff strings. A trimmed body starting with `/`
and naming a registered command is `Slash`; an unknown `/x` stays `Chat`.

There is no `SetModel` / `SetProvider` / `ClearSession` input. Those mutations are slash commands (`/model`, `/setup`, `/clear`). The runtime accepts `Cancel`, `SetMode`, `Respond`, `StopSubagent` and `StopSubagents` through the same mailbox while the agent runs.

A `Shell` input is a **local shell request**, not a slash command and not an LLM turn. The app runtime invokes `oven-host::run_shell_command` in the workspace root (bash on Unix, falling back to sh; PowerShell on Windows). `oven-host` owns process management and output decoding; the app retains timeout/cancellation choices, shell events, exit-code mapping, and persistence. It commits one user message describing the command and its result.

## Mid-turn dispatch

A running turn holds `&mut Agent` exclusively. `App` splits what it is given on whether that borrow is needed:

| What | While a turn is running |
| --- | --- |
| `Cancel { turn_id }` | cancel immediately, only if `turn_id` is the running turn |
| `SetMode` | publish the new mode and acknowledge it |
| `Respond { request_id, response }` | answers the turn's pending request; phase returns to `Running` |
| `Schedule { input, delivery }` | accept a deferred input and return its ID |
| `DeliverNow { id, turn_id }` | steer the matching turn during model generation or after in-flight tools finish |
| `Slash /model …` | validate and publish the next model and effort |
| `Slash /agents …`, `Slash /exit` | apply immediately: neither asks for the agent, which is what `CommandContext::agent()` reports |
| `Rewind` | queue; emit `Notification` |
| other `Input` (chat, other slash, bang-shell) | queue; slash commands get a `Notification` |
| `shutdown` | cancel the turn and exit |

`Submit` returns `Submitted(QueuedInput)` for immediate display.
`Schedule` returns `Accepted(InputId)`. With `Delivery::CurrentTurn` a chat
may join the current turn at the next tool result. The scheduler retains
unconsumed inputs in arrival order for subsequent turns. Deferred prompts
appear through `UserAppended` or `InputStarted`. Each ID can be claimed once.
`Withdraw { id }` returns `Withdrawn(Input)` while that input is still waiting
and `Refused` once claimed.

The runtime owns mode, model and effort. Each provider request receives an owned snapshot. The agent requests another snapshot before gating tools and checks permissions again when each tool gets its execution slot. The runtime publishes selection changes through a watch channel. Router replacement through `/setup` waits for the turn to finish.

## User requests

A turn asks the user for three things — approve a tool call, keep going past the
iteration cap, answer a tool's question — and they are the same exchange: one
request out, exactly one reply back. They share one id type, one sink and one
response enum:

```rust
pub enum UserRequest {
    ApproveTool { call_id: ToolCallId, name: String, view: ToolView,
                  responder: oneshot::Sender<ApprovalDecision> },
    LoopLimit { max_iters: usize, responder: oneshot::Sender<LoopLimitDecision> },
    Question { question: Question, responder: oneshot::Sender<AnswerResponse> },
}

pub enum UserResponse {
    Approval(ApprovalDecision),
    LoopLimit(LoopLimitDecision),
    Answer(AnswerResponse),
}

pub trait RequestSink: Debug + Send + Sync {
    fn submit(&self, turn_id: TurnId, request: PendingRequest) -> bool;
}
```

`TurnContext::approve` / `ask` / `request_loop_continue` each mint a
`UserRequestId`, hand a `PendingRequest` to the sink and await the reply on one
private `wait`, which returns `None` when the turn is cancelled. Without a
sink — a subagent, a headless run — a tool call is refused, a question is an
error and the iteration cap stands, so nothing parks on a reply that will never
come.

A per-turn channel implements `RequestSink`. The runtime keeps the pending
responder, publishes the prompt snapshot, enters `Awaiting` and emits the
corresponding agent event. A request
already parked is resolved first, so the prompt for the id it replaced closes.
`App::respond` answers it by id: a reply whose id does not match, or whose
`UserResponse` kind does not match the request, is dropped and the request
stays open. A reply that matches publishes `RequestResolved`. So does ending
the turn while it still holds the request.

A command that never asks for the agent — `/agents`, `/exit` — is applied mid-turn
instead of queued: `CommandContext::agent()` returns `AgentBusy` for the ones that
do need it, and `App::submit` reads that as "wait". Queued inputs drain after the
turn ends, in arrival order. Keyboard mode toggle is `Command::SetMode` and applies live; `/plan` is a slash command and therefore waits until the agent is free.

---

# Events

## Agent events

Emitted during one LLM turn. History and model stay on the committed `Message` / `AppState`. Todo and usage updates are the exception: the agent emits `TodosChanged` / `Usage` as soon as a provider response reports them, and a frontend consumes them where they land — the checklist widget from `AgentEvent::TodosChanged`, the context gauge's input plus output tokens from `AgentEvent::Usage`.

```rust
pub struct AgentEventEnvelope {
    pub agent_id: AgentId,
    pub turn_id: TurnId,
    pub at: u64,
    pub elapsed_ms: u64,
    pub event: AgentEvent,
}

pub enum AgentEvent {
    Turn(TurnEvent),
    Stream(StreamEvent),
    Tool(ToolEvent),
    TodosChanged { todos: TodoList },
    Usage { usage: Usage },
}
```

Events are not numbered: arrival order on the subscriber channel is the
order things happened in, and a `ToolCallId` is the key a frontend pairs
`Started` / `OutputDelta` / `Finished` with. Each envelope carries the
moment it happened twice: `at` is the wall-clock time in Unix milliseconds,
and `elapsed_ms` is the monotonic distance from the start of the run.
The wall clock says when the event happened against the rest of the world;
the monotonic one says how far into the run it happened, and it keeps
saying so when a clock correction moves the wall clock underneath the run.
A trace reads as a timeline and not only as an order: `oven trace show` draws
it as a tree of agents, turns and steps, and every step says when it started.

```text
TurnEvent     Context { session_id, model, parent } (trace only)
              Started | Completed { usage, duration_ms }
              Prompt { text }
              StepStarted { index } | StepFinished { index, stop, provider_ms, sources }
              StepRejected { index, error, stop_reason, blocks, usage, provider_ms }
              ProviderRetried { retry, waited_ms, status }
              Cancelled { duration_ms } | Failed { error, duration_ms }
              LoopLimitReached { request_id, max_iters }
StreamEvent   TextDelta { text } | ThinkingDelta { text }
              ThinkingDone { duration_ms }
ToolEvent     ApprovalRequested { request_id, call_id, name, view }
              QuestionAsked { request_id, question }
              Started { call_id, name, view }
              OutputDelta { call_id, stream, text }
              Finished { call_id, name, result, detail, duration_ms }
```

`Finished` names the tool it ran and how long it ran, so the event stands
on its own: a reader pairs it with `Started` by `call_id` to follow one
call, and reads it alone to see what happened. `duration_ms` is zero when
the call never ran — a call the gate refused, or one the user declined.

`StepStarted` / `StepFinished` bound one provider round trip, `index` counting
from 1. `provider_ms` is how long the provider took to answer that step,
retries included; the step's own wall time is the gap between the two
events' timestamps, and the tools inside it carry their own durations. The
calls inside one step run at the same time — `Started` is reported
for all of them, then `Finished` as each lands — so a response that asks for
three subagents gets three working at once. Approvals are still asked one at a
time, tools that declare `ToolCaps::exclusive` (the ones that rewrite a file
from what they read, and the one that asks the user something) run on their
own — they wait for the calls that share the step, and those wait for them —
and the tool results enter the history in the order the model asked for
them, which is the order a provider expects them back in. They are what lets a driver — or a strip on screen — report loop
progress and a stop reason without reading the agent.

A plugin may ask the Rust driver to keep a candidate as an intermediate reply. A `ContinuationRequested` step closes its own stream. The next step still counts against the normal budget. A `CandidateDiscarded` step tells clients to remove that provisional answer before the terminal failure or cancellation. `sources` lists the contributing plugin IDs and optional reasons. The default trace omits reasons. The model's usage event remains in the trace even when the committed history rolls back.

`ProviderRetried` says what one wait cost: which retry it was, how long
the call waited, and the status the attempt that failed reported. There is
one event per wait, and it lands where the wait happened rather than where
the call ended, so the gap it explains is the gap on the timeline. The
retry itself belongs to the router: the policy is the router's, and the
report is what the call hands back — every wait, with the moment it ended
— so the agent learns what the retries cost without the provider knowing
which turn it is serving.

`StepRejected` says the provider answered, but the reply cannot end the
turn: it carries no answer, or it was cut off. It names the step it
belongs to, the reason, what the provider stopped for, how many content
blocks it sent, what it used, and how long it took — so a reader can tell
a model that stopped on its own from one that was cut off, and a reader of
a trace or of the log can see the facts without the raw reply. The turn
fails after it, and the failure says what the step rejected.

`ThinkingDone` closes the thinking window the agent timed: it fires the moment
the reasoning phase ends, ahead of the answer text or the tool call that ended
it, so the transcript never has to guess a duration. `LoopLimitReached`,
`ApprovalRequested` and `QuestionAsked` park the turn until the matching
`App::respond` arrives. All three are projected by `Control` from the one
`RequestSink`: the turn submits a `UserRequest` and waits, and `Control`
republishes the request as the event a frontend draws and parks the phase on
`Awaiting`. `QuestionAsked` is the one that originates inside a tool call,
where no event sink is reachable — which is why the request sink, not the
event sink, is what a frontend hears about it on. `RequestResolved` follows
when that request is answered, when the turn ends still holding it, or when a
later request replaces it, and a frontend closes the prompt it opened for that
id.

`ToolResult` is `Success`, `Failed { error, output }`, `Rejected { reason }`, or
`Cancelled` — not `ok: bool`.

Tool input is not on `ToolEvent::Started`. The UI uses `ToolView`. `view.diff` paints `+/-` lines as a file diff. Full arguments live on the committed `Message`.

Final assistant text is the concatenation of `TextDelta`s (or `TurnOutput` / history), not a duplicated `Done { text }`.

## The log is a view of the events

The agent says what it did on the event stream. The log is a projection of
that stream: `oven-app`'s `platform::trace` turns every agent event into a
tracing record on the `oven.agent` target, and nothing else logs what the
agent did. A fact that is not on the stream never reaches the log, so
looking for it afterwards means reading the events, not adding a log line
and running the turn again.

What happened is logged at `info`; what was said — the text a turn
streams, what a tool writes — is logged at `trace`, so the default filter
keeps the shape of a run and `RUST_LOG=oven.agent=trace` keeps every word
of it.

Everything about a run is logged under that one target: the agent's own
facts, the turn the runtime opens, the shell it runs, the subagents it
starts. `oven.agent` is the target of the protocol crate
(`oven_proto::AGENT_TARGET`), so the layer that knows a fact and the layer
that reads it agree on where the fact lives, and one filter keeps the whole
run.

The engine's own anomalies — the ones the protocol has no vocabulary for,
such as a tool call whose arguments are not JSON, or an MCP server that
will not connect — are logged where they happen, under the target of the
crate that saw them.

## The trace file

Oven appends execution history to `~/.oven/traces/<session-id>.jsonl`.
Resuming a session adds a run to the same file. Deleting the session removes
its history. Session history has no automatic count or size limit. The first
read in the desktop timeline or a new turn imports matching records from
the project's legacy `.oven/trace/` directory if present. Original files
stay in place because one run may contain turns from several sessions.

New records contain identifiers, model and tool names, usage, timings and
outcomes. They omit prompts, reasoning, responses and tool output. Older
full traces may contain sensitive text.

Temporary runs without a session use `~/.oven/traces/runs/`. Only these
runs are subject to `trace_keep` (20 by default), `trace_max_mb` (128 MiB)
and `oven trace prune`. The newest temporary run survives the size limit.

Each appended block starts with a version 2 run header. Readers group
blocks by run ID within the session. Each turn records its
session, starting model and any parent agent and tool call IDs in a
`context` event. This lets a single run span `/clear` or compaction.
Session queries select matching turns before applying `--tail`. Older
formats use the session in the header. An ambiguous short ID requires
a longer ID.

The writer receives agent events from the bus. Frontend subscribers skip
trace context records. Each bus uses an independent origin on a shared
monotonic clock. The writer flushes at turn boundaries and on shutdown.
The reader counts malformed byte lines and keeps intact events.

`oven trace ls --session <id>` lists the runs of one session and
`oven trace show --session <id>` reads them all, oldest first. The session may
be named by its whole id, by a prefix of it, or by the short form the listing
shows.

Reading it needs nothing but `jq`:

```sh
jq -r 'select(.event.kind == "turn") | [.at, .event.data.kind] | @tsv' ~/.oven/traces/<session-id>.jsonl
```

## App events

```rust
pub struct AppEvent {
    pub kind: AppEventKind,
}

pub enum AppEventKind {
    Agent(AgentEventEnvelope),
    RequestResolved { request_id: UserRequestId },
    Subagent(SubagentEvent),
    HistoryChanged { reason: HistoryChangeReason },
    Shell(ShellEvent),
    Compaction(CompactionEvent),
    Notification { text: String },
    Error { message: String },
    Exited,
}

pub enum SubagentEvent {
    /// Open a view on one subagent. A command asks for it; the frontend
    /// decides what a view is.
    Focus { id: AgentId },
}

pub enum CompactionEvent {
    Started,
    Completed { before_tokens: u32, after_tokens: u32 },
    Failed { error: String },
}

pub enum ShellEvent {
    Started { command: String },
    Finished { command: String, output: String, exit_code: i32 },
    Failed { command: String, error: String, output: String },
}
```

There is no `Idle` event. Turn completion is `TurnEvent::Completed | Cancelled | Failed`. App idleness is `AppState.levels.phase`.

`SubagentEvent` is what a frontend should *do*; `AppState.levels.subagents` is what is
*true*. Subagent turns report as ordinary `AgentEventEnvelope`s carrying the
subagent's `agent_id`, so a view can render one with the same code as the
driver's transcript.

Subscribers get a lossless unbounded channel, and the event is shared rather
than copied: a subscriber reads the same `Arc<AppEvent>` the bus published, so
a stream of text deltas and a tool result cost one reference count rather than
a copy each. `App::state()` / `watch_state()` is the current snapshot.

Publishing is one hop: every turn's `EventSink` is a `BusSink` over the shared
`EventBus`, so a subagent's events reach the frontend while the runtime is busy
driving a turn of its own, or idle between turns, without the runtime
forwarding them. The runtime subscribes to nothing; it is only a publisher.

## Agent API

```rust
agent.run(input, &TurnContext::new(turn_id, cancellation, agent.selection()), &mut sink)
    -> Result<TurnOutput, AgentError>

agent.step(&mut sink, &cx) -> Result<Step, AgentError>
```

`run` is one loop policy over `step`, and `step` is public so a strategy of its
own can drive it: ask, commit the reply, run the tools it asked for, and hand
back a `Step { text, calls, usage }`. `Step::is_final` — a step that asked for
no tools — is what ends the default loop. Tool output is not repeated on the
step; it is the tool-result message the step already pushed into the history,
so a step carrying a huge `file_read` stays cheap. `RunPolicy::max_iters` rides
`TurnContext` because it bounds one run, not the conversation driver: a
subagent gets its own.

`Agent::selection()` returns an owned copy. Use `Agent::set_selection` between turns or pass a watch receiver to `TurnContext::with_selection_updates` for live updates. `App::set_mode(mode).await` waits for the change to be applied. `App::respond(id, response).await` returns whether the driver accepted the response.

The Agent calls host capabilities through concrete tools, but `oven-host` never emits Agent events directly. Tool implementations translate host results into `AgentError`, `ToolEvent`, and `ToolResult`. A tool receives the `TurnContext` of the run it belongs to, which is where it finds cancellation and, when a frontend is attached, the sink it asks the user through.

`Agent::with_router(RouterHandle, tools)` joins a router someone else owns, and `Agent::replace_router` swaps the snapshot rather than mutating it in place: a reader that captured the old router finishes its request on it, which is what makes a mid-flight `/setup` safe while a subagent is still running.

`EventSink::emit` is synchronous. Production uses `BusSink` (publishing onto the shared `EventBus`); tests use `VecEventSink`.

```text
Event       = streaming / lifecycle
TurnOutput  = function return value
```

---

# State

```rust
pub struct AppState {
    pub revision: u64,
    pub pending_request: Option<(TurnId, AgentEvent)>,
    pub queued_inputs: Arc<Vec<QueuedInputView>>,
    pub levels: AppLevels,
    pub history: Arc<[HistoryEntry]>,
}

pub enum AppPhase {
    Idle,
    Running { turn_id: TurnId },
    /// The turn is blocked on the user: a tool approval, the loop limit or a
    /// question. What it is waiting for reaches a frontend as the agent event
    /// that announced it.
    Awaiting { turn_id: TurnId },
    Cancelling { turn_id: TurnId },
    Finishing,
    Compacting { id: TurnId },
    ShuttingDown,
}
```

`watch` is *what is true now*, and it is the only place a level lives: phase, mode, model and effort, todos, `last_turn_usage`, context tokens and window, providers (`configured_providers` holds the canonical slugs saved under `[providers.<slug>]`), models and subagents. No event repeats them. A frontend subscribes to the `watch` and reads them as they stand; the composer is busy exactly while `phase.is_active()`.

Events say *that something happened*. The one thing a snapshot cannot say is that the history was replaced wholesale, so it goes out as `HistoryChanged { reason }` with a `HistoryChangeReason` (`Rewound`, `Cleared`, `Compacted`, `External`); the view rebuilds from the state.

`last_turn_usage` is tokens for the most recent agent turn, not a session total. Prompt-side tokens for the context gauge travel with the turn's own `AgentEvent::Usage`, and the checklist with `AgentEvent::TodosChanged`, because a running turn reports them before the snapshot catches up; the frontend takes the snapshot for both once the phase is `Idle`.

UI rule: consume state as truth, events as “something happened”.

| Old event | Now |
| --- | --- |
| `AgentEvent::Done { text, usage }` | `TurnCompleted` + `TextDelta*` |
| `AgentEvent::HistoryCleared` | `AppEventKind::HistoryChanged` |
| `AgentEvent::ModelChanged` | `AppState.levels.model` |
| `AgentEvent::TodoUpdated` | `AgentEvent::TodosChanged`, then `AppState.levels.todos` |
| `AppEvent::Idle` | `AppPhase::Idle` |
| `AppEvent::Rewound { messages, … }` | `HistoryChanged` + the new `AppState` |
| `AppEvent::Notify` | `Notification` |
| `AppEvent::Exit` | `Exited` |

---

# App phase machine

Phase is runtime state. Turn events are facts about one turn. Do not mix them.

```mermaid
stateDiagram-v2
    [*] --> Idle

    Idle --> Running: Prompt (passthrough or bang-shell)
    Idle --> Awaiting: an approval prompt, the iteration cap, or a question
    Idle --> Idle: slash / empty bang / Rewind / set_mode
    Idle --> ShuttingDown: Shutdown

    Running --> Cancelling: Cancel { matching turn_id }
    Running --> Idle: TurnCompleted / TurnFailed
    Running --> ShuttingDown: Shutdown

    Awaiting --> Running: respond
    Awaiting --> Cancelling: Cancel
    Awaiting --> Idle: TurnFailed / TurnCancelled
    Awaiting --> ShuttingDown: Shutdown

    Cancelling --> Idle: TurnCancelled
    Cancelling --> ShuttingDown: Shutdown

    ShuttingDown --> [*]
```

Idle slash commands do not enter `Running`. They update the state and/or emit a `Notification` and stay `Idle`.

A bang-shell `Input::Shell` enters `Running` like an agent turn (so Cancel and queuing work) but emits `AppEventKind::Shell` instead of `AgentEvent`. The agent is not called. On finish the runtime appends a `<local-shell>` user message and persists; it does not emit `HistoryChanged` on the live path.

While `Running`, `set_mode` and `/model` apply immediately and the phase stays `Running`. Other inputs and `Rewind` wait in the inbox. `cancel` while idle is a no-op, and `cancel(turn_id)` only applies if it matches the active turn.

A step that needs a tool approval, that hits the iteration cap, or whose tool asked a question parks the phase on `Awaiting`. What the turn is waiting for is not in the phase — it is the agent event that announced the request — so the phase stays one variant while the prompt on screen changes. The matching `App::respond` returns it to `Running`, and a reject / exit reply, or a cancel, ends the turn.

---

# Turn event machine

Each turn: exactly one `Started`, exactly one terminal event.

```mermaid
stateDiagram-v2
    [*] --> Started

    Started --> Streaming: TextDelta / ThinkingDelta
    Started --> ThinkingDone: ThinkingDone
    Started --> Tool: ToolStarted
    Started --> Completed: an answer, no tool calls
    Started --> Cancelled: cancel
    Started --> Failed: provider / loop error / no answer

    Streaming --> Streaming: TextDelta / ThinkingDelta
    Streaming --> ThinkingDone: ThinkingDone
    Streaming --> Tool: ToolStarted
    Streaming --> Completed: end of assistant text
    Streaming --> Cancelled: cancel
    Streaming --> Failed: error / no answer

    ThinkingDone --> Streaming: follow-up text
    ThinkingDone --> Tool: ToolStarted

    Tool --> Tool: OutputDelta / ToolFinished / ToolStarted
    Tool --> Waiting: ApprovalRequested / LoopLimitReached / QuestionAsked
    Tool --> Streaming: follow-up text
    Tool --> Completed: final assistant message
    Tool --> Cancelled: cancel
    Tool --> Failed: error

    Waiting --> Tool: Respond
    Waiting --> Failed: cancel, or an exit reply to the loop limit

    Completed --> [*]
    Cancelled --> [*]
    Failed --> [*]
```

`ThinkingDone` is not a terminal state: it closes the reasoning window the agent timed, before the answer or the tool call that ended it. Approval, loop-limit and question parks are one state, turn-scoped; the reply arrives as `App::respond` and the turn resumes.

A turn ends when a step asks for no tool and the reply carries an answer. A reply that carries none — the provider stopped early, or the reply was cut off by the output token limit — fails the turn instead, so a turn that ended with nothing to show says so rather than reporting a completed answer that never came.

Typical successful sequence:

```text
TurnStarted
  ThinkingDelta*
  ThinkingDone
  ToolStarted → ToolOutputDelta* → ToolFinished
  TextDelta*
TurnCompleted { usage, duration_ms }
```

Then runtime sets `phase = Idle`. `TurnCompleted` is the fact; `Idle` is the phase.

---

# Subagents

A subagent is another `Agent` running its own turn in its own task, over the
driver's router and the same tool instances. `oven-agent` owns the vocabulary —
`SubagentSpawner`, `SpawnRequest`, `NodeHandle`, `NodeInfo`, `NodeStatus`,
`RoleSpec` — and `oven-app::SubagentParts`/`Subagents` owns the machinery. That
split is what lets a tool delegate without knowing how a subagent is built.

```text
task / task_output ──► Arc<dyn SubagentSpawner> ──► Subagents
                                                      ├── registry (the truth)
                                                      ├── Semaphore(max_concurrent)
                                                      └── tokio task per subagent
```

| Concern | How |
| --- | --- |
| Roles | `explore` mounts the read-only tools, `general` mounts everything except the tools that speak to the user, manage the driver's plan, or would nest delegation. Partitioning is by `ToolCaps::permission`, so a new read-only tool reaches `explore` on its own. |
| Addressing | `role#n`, unique for the app run; `1` also means "the first in the listing". |
| Concurrency | A `Semaphore`; a spawn without a permit waits in `Pending` rather than being refused. |
| Cancellation | One token per subagent, cancelled by name, by the turn that spawned it, or by app shutdown. |
| Prompts | A subagent's `TurnContext` carries no request sink, so it can never park waiting on a user. It runs in `AgentMode::Agent`; what it may do comes from its role. |
| Status | The registry is the single source of truth; `AppState.levels.subagents` mirrors it, `/agents` reads it, and `task_output` reads it, so the three cannot disagree. |
| Results | A foreground `task` returns the report as its tool result; a background one returns a name and, when it ends, pushes a notice into the driver's turn — the same inbox a chat typed mid-turn uses. A foreground `task` the user interrupted moves to the background and reports that way too, and a notice left with an idle driver starts a turn of its own (`Agent::resume`). |
| Persistence | None. Subagents live for the app run; only the tool call and its result are in the driver's history, so `/agents` after a resume shows nothing. |

Subagents are deliberately one-shot: a finished subagent's `Agent` is dropped
and only its report and counters are kept. Revisiting a node — a graph loop —
therefore produces a fresh `AgentId` and `TurnId` by construction, with no
"visit" concept to invent.

---

# Flows

## Normal turn

```mermaid
sequenceDiagram
    participant TUI
    participant Runtime
    participant Agent

    TUI->>Runtime: apply(Submit { input: Chat }) 
    Runtime->>Runtime: TurnId::next()
    Runtime->>Runtime: phase = Running(id)
    Runtime->>Agent: run(input, ctx, sink)
    Agent-->>TUI: TurnStarted
    Agent-->>TUI: ThinkingDelta / TextDelta / Tool*
    Agent-->>Runtime: TurnOutput
    Runtime->>Runtime: persist, snapshot, phase = Idle
    Agent-->>TUI: TurnCompleted
```

## Cancel

```mermaid
sequenceDiagram
    participant TUI
    participant Runtime
    participant Agent

    TUI->>Runtime: cancel(turn_id)
    Runtime->>Runtime: phase = Cancelling(id)
    Runtime->>Agent: cancellation.cancel()
    Agent-->>TUI: TurnCancelled
    Runtime->>Runtime: phase = Idle
```

## Slash (no turn)

```text
submit("/model gpt-4o")
  → Slash /model
  → AppState.levels.model updated
  → Notification("model switched…")
  → phase stays Idle
```

During a turn the runtime validates `/model`, publishes the new selection and context window, queues the overlay for serial persistence and acknowledges the command. The next request uses the new model.

`prompt()` waits for `TurnCompleted`/`Cancelled`/`Failed`, or `Shell` Finished/Failed, or for `Notification`/`Exited` when no turn started.

## Bang shell

```mermaid
sequenceDiagram
    participant TUI
    participant Runtime
    participant Shell

    TUI->>Runtime: apply(Submit { input: Shell })
    Runtime->>Runtime: TurnId::next()
    Runtime->>Runtime: phase = Running(id)
    Runtime-->>TUI: Shell(Started)
    Runtime->>Shell: bash/powershell in workspace root
    Shell-->>Runtime: stdout/stderr/exit
    Runtime-->>TUI: Shell(Finished | Failed)
    Runtime->>Runtime: push user envelope, persist, phase = Idle
```

The TUI shows the typed `!` line as a user row and the last 100 output lines as a result row. The committed user message is the parseable envelope so resume/rewind can rebuild the same rows. The agent does not auto-reply.

---

# Invariants

1. `Running(turn_id)` means exactly one active request **of the driver's**: its own agent turn, or a bang-shell command. A subagent's turn runs alongside and never enters `AppPhase`; its progress is `AppState.levels.subagents`.
2. Every driver `AgentEventEnvelope.turn_id` matches `phase.turn_id()` while the phase is `Running`, `Awaiting`, or `Cancelling`. Agent envelopes are not emitted for bang-shell, and a subagent's envelope carries its own `agent_id` and `turn_id` instead.
3. Each agent turn — the driver's or a subagent's — emits exactly one `Started` and exactly one of `Completed | Cancelled | Failed`. Each bang-shell request emits exactly one `Shell::Started` and exactly one of `Finished | Failed`.
4. `ToolFinished` always follows the `ToolStarted` of the same `ToolCallId`. A call that never ran — a tool hidden in Ask mode, an approval the user declined — reports `ToolFinished` alone, because nothing started.
5. While `Running`, `Awaiting`, or `Cancelling`, only `cancel`, `set_mode`, `/model`, `/agents`, `/exit`, `stop_subagent`, `stop_subagents`, `respond`, and `shutdown` are applied immediately. Everything else waits in the inbox.
6. Only the driver's own events feed the frontend's checklist, context gauge and usage readout. A subagent's `Usage` is its own and its `TodosChanged` is not the user's; a frontend routes a subagent's envelope to that subagent's view and nothing else.
7. A subagent's events reach the frontend while the runtime is busy with a turn of its own, or idle between turns: every agent publishes straight onto the shared `EventBus`, so no runtime drain is needed for them to land.

Runtime is a single app actor. It is not the `oven-host` crate:

```rust
struct Runtime {
    agent: Agent,
    shared: Arc<Shared>,      // state, events and services shared with App
    control: Control,         // commands, config, selection, active turn and pending reply
    wake_rx: Receiver<()>,    // the registry changed
    root: PathBuf,
    session: Option<SessionStore>,
    slash: Arc<SlashRegistry>,
    persisted_messages: usize,  // agent messages already in the session file
    persisted_rev: u64,         // history revision `persisted_messages` belongs to
}
```

`oven-host` is stateless infrastructure from the app actor's point of view. It owns no session, Agent, event stream, or app state. Its filesystem entry point rejects empty, parent-relative, absolute, and platform-prefixed paths before joining them to a workspace root. This is lexical path confinement; callers requiring protection against symlink traversal must add a canonicalization or symlink policy before treating the workspace as a security sandbox.

```rust
impl Runtime {
    async fn run(mut self, mut inbox: InboxReceiver) { /* dispatch */ }
}
```

`runtime/mod.rs` owns the actor: the input loop that also serves subagent
events, dispatch, and persistence. `runtime/turn.rs` owns what happens while a
turn runs — `start_turn`, `run_shell` and slash commands. `shared.rs` publishes snapshots and events.
`control.rs` handles commands while the turn holds `&mut Agent`.
`builder.rs` owns construction; `subagent.rs` owns delegated runs.
