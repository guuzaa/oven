# oven-proto

`oven-proto` is the protocol layer: the vocabulary a frontend and the app
runtime share. Everything a frontend can observe or request is named here —
the events that report what happened, the state that says what the system is
now, and the commands that ask for something to be done.

The crate uses `oven-llm` for messages and tokens, `oven-errors` for error
codes and reports, serde for JSON and rkyv for binary payloads. It has no
runtime, filesystem, clock or agent dependency.

That is the whole point. A frontend that speaks this crate — a terminal, a web
page, a remote client — can be written without the agent runtime in its
dependency tree, and the app runtime can be written without knowing how any
of them render what it reports.

```text
oven-llm ──► oven-proto ◄── oven-agent ──► oven-app ──► oven-tui
                  ▲                              │
                  └──────────────────────────────┘
                    the app runtime speaks it
```

## The boundary

Only the `App` facade crosses the protocol boundary. Inside it, nothing is
serialized: the runtime calls the agent, the agent reports through
`EventSink`, and the bus fans the events out to whoever subscribed.

```text
frontend ────JSON────► transport ──Rust call──► App ──► Runtime ──► Agent
        ◄──JSON/rkyv──            ◄──Rust call──┘      ◄──EventSink──┘
```

A transport therefore does exactly two things: turn what it received into a
`Command`, and turn what the app published into bytes. It never has to know
what a tool is, what a turn is, or how the agent loop works.

## The four nouns

| Noun | Type | Direction | What it is |
| --- | --- | --- | --- |
| Command | `Command` | in | A request to do something |
| Event | `AppEvent` | out | What happened while running |
| State | `AppState` | out | What the system is now |
| Result | `CommandResult` | out | What one command did |

Commands never contain events. Events never contain commands. Turn streaming
is not the same as session history.

### Commands

One enum covers every request a frontend can make, so a transport carries a
single message type in each direction and the set of things a frontend may ask
never grows past what the app already answers.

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

`App::apply` applies one:

```rust
let outcome = app.apply(Command::Submit { input: app.classify("fix foo") }).await?;
```

A command carries an `Input`, not raw text: the app owns the slash registry,
so it is the one that classifies. A frontend asks `App::classify` for the
classification and sends the result.

`Submit` returns `Submitted(QueuedInput)` for immediate display.
`Schedule` returns `Accepted(InputId)`. With `Delivery::CurrentTurn` a chat
may join the current turn at the next tool result. The scheduler retains
unconsumed inputs in arrival order for subsequent turns. Deferred prompts
appear through `UserAppended` or `InputStarted`. Each ID can be claimed once.
`DeliverNow { id, turn_id }` changes an eligible queued chat to
`CurrentTurn` in place and wakes the active model request. The next step
uses the visible reply prefix and the selected chat in the same turn.
In-flight tools still finish before delivery. Clients offer this action
only when the server advertises
`delivery: "next_turn"` on that row. An expired turn or a claimed input
returns `Refused`. The original ID remains valid for withdrawal until delivery.
`Withdraw { id }` returns `Withdrawn(Input)` while that input is still waiting
and `Refused` once claimed. Plugin commands carry their registration generation in the runtime queue. A disable action claims its cancellation immediately. Cleanup remains scheduled and cannot be withdrawn.

### Events

`AppEventKind` is what a frontend reacts to. The agent's own events ride
inside it, tagged with the agent and the turn they belong to, so a frontend
routes an envelope to the conversation it belongs to and ignores the rest.

```text
Agent(AgentEventEnvelope)      an agent's turn, stream or tool event
RequestResolved { request_id } the request a turn was waiting on is closed
Subagent(SubagentEvent)        something to do about a subagent
HistoryChanged { reason }      the history was replaced wholesale
Shell(ShellEvent)              a `!` command ran
Compaction(CompactionEvent)    the history was summarized
Plugin { plugin_id, turn_id, name, data }    transient structured payload from a plugin
Notification { text }          something to tell the user
ImagesRejected { code, message, text, images }    failed input returned to the composer
Error { code, message }        a failure with an optional classification
Exited                         the app is done
```

The [session protocol](session-wire.md#error-compatibility) describes how
clients handle missing codes, structured rejections and older peers.

`AgentEvent` is the agent's half of the same vocabulary: `Turn`, `Stream`,
`Tool`, `TodosChanged` and `Usage`.

A `TurnEvent::StepFinished` can report `ContinuationRequested` for an intermediate answer or `CandidateDiscarded` to retract provisional text. Its optional `sources` list carries the contributing plugin IDs and reasons. Clients settle from the shared history and usage when the turn ends.

### State

Each published revision includes the following fields.

```rust
pub struct AppState {
    pub plugins: Arc<Vec<PluginInfo>>,
    pub plugin_review: Option<Arc<PluginReview>>,
    pub plugin_status: Arc<BTreeMap<String, String>>,
    pub plugin_progress: Arc<BTreeMap<String, PluginProgress>>,
    pub plugin_notice: Option<Arc<String>>,
    pub revision: u64,
    pub pending_request: Option<(TurnId, AgentEvent)>,
    pub queued_inputs: Arc<Vec<QueuedInputView>>,
    pub levels: AppLevels,
    pub history: Arc<[HistoryEntry]>,
}
```

`AppLevels` holds the phase, the mode, the model, the reasoning effort, the
provider, the checklist, the usage and the context gauge. A frontend keeps it
current from a stream of updates, and it is cheap enough to send on every
change.

The `plugin_status` map holds active workflow labels by plugin ID. The optional
`plugin_progress` entries add a current step, total and optional detail for a
label. Read both maps from the same snapshot, including after a subscription
gap. The plugin list contains metadata and active commands. A review contains
the requested source snapshot or diff and its version-specific action. Both
clients submit the action through the existing slash input.

`AppLevels.watch_available` advertises the [watch command](watch.md). Older
snapshots default to false and an empty `watches` list. Each active entry
has a session-local ID, event kind, optional path, deadline in Unix
milliseconds and a ready flag. Completed watches leave the list and emit
a notification. A change to a nonempty `last_manual_watch` identifies a
new manual result. Use this ID to trigger background alerts. Removing a
row with Stop or receiving a plugin notification does not signal completion.

Read one snapshot on connection and after lag. Each `HistoryEntry` pairs
a shared message with its timestamp and thinking duration. Level changes
share the history slice. Phase and pending request change together.

The state has a serde form like the rest of the vocabulary, so a transport
forwards it as bytes instead of mirroring it by hand.

### The credential never crosses

`AppLevels::provider` is a `ProviderView`, not the app's `ProviderConfig`:

```rust
pub struct ProviderView {
    pub name: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub protocol: Option<ProviderKind>,
    pub has_api_key: bool,        // whether one is configured, never which
    pub reasoning_effort: Option<ReasoningEffort>,
}
```

The API key stays in the app layer. A frontend is told whether a credential
is configured, so it can offer `/setup`; it never receives the credential
itself. `App::provider_view` hands out that same view, and the configuration
that carries the key never leaves the app layer.

## The wire format

For local v1 sessions, `oven_proto::codec::encode_update` and
`decode_update` select JSON or rkyv for each update. The transport in
`oven-client` handles frame lengths and attachment bytes. See the
[session wire format](session-wire.md) for the binary layout.

The JSON representation uses two common serde conventions.

- An enum that carries its own fields is **internally tagged**:
  `#[serde(tag = "kind", rename_all = "snake_case")]`.
- An enum with a variant that wraps *another enum* is **adjacently tagged**:
  `#[serde(tag = "kind", content = "data", rename_all = "snake_case")]`.

```json
{"kind":"submit","text":"fix foo"}
{"kind":"respond","request_id":4,"response":{"kind":"approval","value":"approved"}}
{"kind":"tool","data":{"kind":"started","call_id":7,"name":"read","view":{"summary":"Read src/lib.rs","collapse":true}}}
{"kind":"notification","data":{"text":"model switched"}}
```

Ids are `u64` counters, so a frontend can order what it receives without
asking the app layer.

`Record` is the one exception to the `kind` tag: it is the session file's
own format, one JSONL line each, and it has been tagged `type` since the
first session file was written. Changing it would invalidate every session on
disk.

## What the crate holds

| Module | Holds |
| --- | --- |
| `command` | `Command`, `CommandResult` |
| `app_event` | `AppEvent`, `AppEventKind`, `AppId`, `ShellEvent`, `CompactionEvent`, `SubagentEvent` |
| `event` | `AgentEvent`, `AgentEventEnvelope`, `TurnEvent`, `StreamEvent`, `ToolEvent`, `ToolResult`, `CallOutcome` |
| `state` | `AppState`, `AppLevels`, `AppPhase`, `SessionState`, `HistoryChangeReason`, `ProviderView` |
| `interaction` | `Question`, `QuestionOption`, `UserResponse`, `ApprovalDecision`, `LoopLimitDecision`, `AnswerResponse` |
| `subagent` | `NodeInfo`, `NodeStatus` |
| `todo` | `TodoList`, `TodoItem`, `TodoStatus` |
| `record` | `Record`, `SessionMeta`, `SESSION_FORMAT_VERSION`, `SESSION_FORMAT_WITHOUT_VERSION` |
| `id` | `AgentId`, `TurnId`, `ToolCallId`, `UserRequestId` |
| `mode` | `AgentMode`, `ToolAccess` |
| `permission` | `ToolPermission` |
| `view` | `ToolView` |
| `error` | `AgentError`, `MAX_ITERS_EXCEEDED` |
| `sink` | `EventSink`, `NullSink`, `VecEventSink` |
| `input` | `Input` |

`oven-app` re-exports the vocabulary it hands to a frontend, so
`oven_app::AppEvent` still resolves. `oven-agent` does not: it names the
protocol where it uses it, so a crate that needs an event depends on
`oven-proto` for it.

## Two rules for the vocabulary

**The clock is the caller's.** `NodeInfo::elapsed_ms(now_ms)` takes the
current time rather than reading it. A protocol crate that pulled in the
host's clock would drag filesystem infrastructure into every frontend that
speaks it; passing `now_ms` keeps the crate a leaf and makes the answer
reproducible.

**The session format is part of the protocol.** `Record` and `SessionMeta`
describe what a session file holds. A frontend that reloads a session reads
the same records the runtime wrote, so the format is named here rather than
buried in the app layer. `SESSION_FORMAT_VERSION` is the format this build
writes; a `SessionMeta` records the version its file was written in, so a
reader can tell a file it understands from one a newer oven wrote.
`SessionMeta::is_readable_by_this_build` is that rule: a file written by a
newer oven holds records this build does not know, so it is refused rather
than half-understood. `SESSION_FORMAT_WITHOUT_VERSION` is the format a file
written before the version was recorded is in.

`SessionMeta::is_readable_by_this_build` accepts the formats from
`SESSION_FORMAT_WITHOUT_VERSION` to `SESSION_FORMAT_VERSION`; a file that names
one outside them is refused.

**The meta names the file's format as its first record.** A file whose first
record is not a meta is in `SESSION_FORMAT_WITHOUT_VERSION`. A meta further
down does not name the file's format, but one that names a format this build
does not read still gets the file refused. A reader takes `format_version`
from the raw line before it reads the meta, so the tag `session_meta` and the
integer field `format_version` keep their name and type in every format; the
rest of the meta may change shape like any other record.

**A file keeps the format it was written in.** `Record::into_version` is how a
record is written in a given format: what that format does not know, it does
not get. A session resumed from an older file is written in that file's
format, so the records in it keep meaning what they meant then.

**The version moves on only when an older build would misread a file**: a
field renamed, removed or made required, a record whose meaning changed. A new
optional field or a new record type does not move it, because an older build
skips a field or a record type it does not know. Moving the version locks
every older build out of the files written in it. A version that moves on
brings two things: a step in the app's `upgrade_step` that turns a line in the
version before it into one in it, and what `Record::into_version` does to
write a record back in the older format. Format 2 is the first that records
its version; the number 1 is taken by the files written before it was
recorded. Format 3 adds `ImageSource::Asset`. The app copies legacy sessions
into a new v3 file before adding the first image. `Input::Images` carries the
caption and ordered references together. The reader is local to the process.

## Using it

The terminal uses it today, in process:

```rust
let events = app.subscribe();               // Arc<AppEvent>
let state = app.watch_state();              // AppState
app.apply(Command::Submit { input }).await?; // Command
```

A web backend adds a transport on top and changes nothing below it:

```rust
async fn handle(socket: WebSocket, app: App) {
    let mut events = app.subscribe();
    let mut levels = app.watch_state();
    // read commands from the socket, apply them with app.apply
    // forward events and the levels to the socket
}
```

The transport is the only thing that has to know about JSON, websockets or
HTTP. Everything below it speaks Rust.

## Extending it

Adding a command is a change to `Command` and to `App::apply`, and nothing
else — a frontend that does not know the new variant is unaffected.

Adding an event is a change to `AppEventKind` and to whatever raises it.

Changing the shape of an existing variant is a breaking change: the wire
format is the contract, and a frontend written against the old shape will
misread the new one. Add a variant instead.
