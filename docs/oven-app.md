# oven-app

`oven-app` is the application layer. It composes `oven-agent` (the agent loop
and tools), `oven-host` (shell and process infrastructure), `oven-mem` (durable
memory) and `oven-llm` (providers, routing, model catalog) into one
long-lived task driven by commands, and publishes facts back as events. It makes no rendering decisions
and owns no presentation state: `oven-tui` is a client of this crate, so the
same runtime also serves the desktop client and headless runs.

The app loads the [runtime profile](runtime.md) and manages [JavaScript plugins](plugins.md) through
`oven-plugin` and its default `oven-js` backend. Discovery captures source for review.
An approval binds to the path and snapshot. The app checks permissions again when
a callback requests a host service.

The crate is layered, and a layer reaches only into the ones below it:
`api` (the facade), `runtime`, `commands`, `capabilities`, `core` and
`platform`. One edge moves the other way: the runtime assembles the `App`
handle the facade hands out.

A frontend sends input and control messages through its `App` handle.

```text
App::apply(Command) ── Mailbox ──────▶ Runtime ──▶ Agent / shell / session
App::subscribe ◀────────────────────── event bus
App::watch_state ◀──────────────────── published state
```

Every request a frontend makes is a `Command`, and `App::apply` is the one
entry that applies it. The methods beside it — `submit`, `rewind`,
`cancel`, `respond` — are the same commands spelled out for callers that stay
in Rust.

The runtime drains ordinary inputs between turns. The common mailbox
stays active during provider calls, tools, approvals, shell commands and
compaction. The runtime owns the selection, config, cancellation tokens and
pending reply. The frontend receives snapshots and events.

## Entry chain

| File | Role |
| --- | --- |
| `src/lib.rs` | re-exports the public surface. |
| `src/api/app.rs` | the `App` handle: `apply(Command)`, control methods, event subscriptions, state accessors. |
| `src/api/input.rs` | classifies submitted text into an `Input`. |
| `src/client.rs` | `Headless`: a client that asks the app something and reads the answer off the event stream. |
| `src/api/builder.rs` | service composition: config → tools, MCP servers, skills, memory, agent. |
| `src/runtime/mod.rs` | the runtime actor — input loop, dispatch, persistence. |
| `src/runtime/turn.rs` | what happens while a turn or a `!` command runs. |
| `src/runtime/control.rs` | runtime-owned selection, config, active turn, pending request and cancellation |
| `src/runtime/model.rs` | model validation, context window and config persistence |
| `src/runtime/shared.rs` | state, events, router, registry and shutdown signal |
| `src/runtime/shared/live.rs` | commands such as `/agents` and `/exit` that can run during a turn |
| `src/runtime/mailbox.rs` | ordered commands and optional receipts |
| `src/runtime/scheduler.rs` | input delivery, withdrawal and background notices |
| `src/runtime/lifecycle.rs` | turn phases, cancellation and pending replies |
| `src/runtime/snapshot.rs` | revisioned state publication |
| `src/commands/mod.rs` | `SlashRegistry`, `CommandContext`, `CommandOutcome`; one module per built-in. |
| `src/runtime/plugins.rs` | plugin discovery, approvals and lifecycle. |
| `runtime/tools/` at the repository root | tool declarations, execution, display and output. |
| `src/capabilities/js.rs` | mounts a workspace selection and drives JavaScript tool callbacks. |
| `src/capabilities/services.rs` | connects session services and approvals to `oven-host`. |
| `src/capabilities/skills.rs` | skills: named guidance merged into the system prompt, and the registry that discovers them. |
| `src/capabilities/subagent.rs` | delegated runs — the registry, the concurrency cap, one task per subagent. |
| `src/capabilities/mcp/` | server registry plus the stdio/HTTP client that bridges remote tools. |
| `src/capabilities/notes.rs` | connects durable memory to the host. |
| `src/capabilities/view.rs` | how a tool call renders when only its name and input survive. |
| `src/core/config.rs` | the merged `AppConfig` and its file format. |
| `src/core/session.rs` | JSONL persistence and the recent-session index. |
| `src/core/event.rs` | the bus every event a frontend can see travels on. |
| `src/core/state.rs` | the rule that reads the published state off the agent and the router. |
| `src/core/provider.rs` | routers, clients and the credential-free listings. |
| `src/core/complete.rs` | the one prefix rule every completion list shares. |
| `src/core/memory/evidence.rs` | validates and stores code references for compacted facts. |
| `src/platform/git.rs` | queries tracked files and compares them with a recorded commit. |
| `src/memory.rs` | the memory operations `/memory` and `oven mem` share. |
| `src/platform/` | paths, the tracing subscriber, the trace of a run, the local shell envelope. |

`App` has three constructors:

```text
App::builder(root) ─▶ load_config() ─▶ [load_memory()] ─▶ open()            // no session on disk
                                                    ├──▶ open_session(id)   // JSONL under ~/.oven/sessions
                                                    └──▶ query(p)           // open, one prompt, shut down
App::open(root)     ─▶ builder + load_config + load_memory + open; a broken config is an error
```

`load_memory` is opt-in on the builder: skipping it (`oven --amnesia`) mounts
no memory tools and adds nothing to the system prompt.

`open_interactive` and `open_session` build the interactive router for setup.
`open` uses the non-interactive router. `open_session(Some(id))` resumes an
existing session. The first opener holds the exclusive writer lock. Other
openers get an App with `is_read_only()` and `levels.session.read_only` set
to true. Readers follow saved messages, usage and todos via `watch_state()`.
They check file size and modification time every 500 ms and reload changed
history, including rewinds. They have no command driver, tools or trace writer.
Commands return `SessionError::ReadOnly`. Reopen to request the writer lock again.

Passing `None` or an ID without a file starts a fresh session with a generated
UUID v7. Resolving *which* recent session a root
used belongs to the caller: `oven --continue` reads `session::recent_session_id`
before it opens. `AppBuilder::with_config` bypasses the filesystem entirely,
which is how the tests build an app.

Use `app.set_mode(mode).await?` to wait for the driver to publish a mode
and `app.respond(id, response).await` to learn whether a reply was accepted.
Cancellation and subagent stop methods enqueue commands synchronously.
Reading the published state is either a snapshot (`state()`) or a
`watch::Receiver` (`watch_state()`), plus the common projections — `model`,
`provider_view`, `configured_providers`, `agent_id`, `subagents`, `todos`,
`last_turn_usage`, `session_id`, `state().history`, `slash_commands`.

`App::shutdown` cancels the running turn and returns how many queued prompts
the runtime dropped without ever running them, so a frontend can tell the user
what it lost on the way out.

`App::prompt` is the convenience path used by both `AppBuilder::query` and the
tests: it subscribes, submits the prompt, then collects text deltas until the
turn completes, fails, cancels, a shell command finishes, or a non-turn
notification arrives. Loop-limit prompts are answered with `LoopLimitDecision::Exit` so a
headless run always terminates.

## Inputs and events

`App::classify(text)` classifies the text once, with the slash registry the
runtime shares, into an `Input`:

```rust
pub enum Input {
    Chat(String),
    Shell(String),                          // `!command`; empty is kept so the runtime can say why nothing ran
    Slash { name: String, args: String },   // a registered command; unknown `/x` stays `Chat`
    Rewind,
}
```

A frontend classifies with `App::classify` and submits the result, so a
message is read once: `App::submit(input)` queues it for the driver and
returns it, so a frontend can draw it the way the runtime will treat it.

During a turn the runtime handles `/mode`, `/model`, `/agents`, `/exit` and explicit `/ask` or `/plan` changes immediately.
Commands requiring exclusive access to the driver wait for the turn to end.

`Submit` returns `Submitted(QueuedInput)` for immediate display.
`Schedule` returns `Accepted(InputId)`. With `Delivery::CurrentTurn` a chat
may join the current turn at the next tool result. The scheduler retains
unconsumed inputs in arrival order for subsequent turns. Deferred prompts
appear through `UserAppended` or `InputStarted`. Each ID can be claimed once.
`Withdraw { id }` returns `Withdrawn(Input)` while that input is still waiting
and `Refused` once claimed.

`App::subscribe()` gives each consumer an unbounded queue. Views that may
pause can use `App::subscribe_bounded()` to share a 512-event ring. Both
deliver the same `Arc<AppEvent>`. On lag, resubscribe and refresh `App::state()`, including its
`pending_request` field, as described in the [desktop integration notes](desktop.md).
A missed stream delta cannot be replayed.

| `AppEventKind` | Emitted when |
| --- | --- |
| `Agent(AgentEventEnvelope)` | streamed text, thinking, tool calls and results, turn start/end — from the driver and every subagent |
| `RequestResolved { request_id }` | the request announced earlier closed: answered, dropped at the turn's end, or replaced |
| `Subagent(SubagentEvent)` | `Focus { id }` — a frontend should open a view on one subagent |
| `HistoryChanged { reason }` | the history was replaced wholesale — rewind, `/clear`, compaction (see [State](#state)) |
| `Shell(ShellEvent)` | `!cmd` started, finished, failed |
| `Compaction(CompactionEvent)` | history compaction started, completed (before/after tokens), failed, or cancelled |
| `Notification { text }` | one-shot backend replies: `/model` confirmations, errors that are not fatal |
| `Error { message }` | turn or IO failure; the runtime keeps running |
| `Exited` | `/exit` accepted |

## Runtime loop

`Runtime` owns the agent plus everything the agent does not: the session store,
the persistence bookkeeping (`persisted_messages`, `persisted_rev`) and the
`RunPolicy` one turn may spend, derived from config so every run the runtime
starts is bounded the same way. The state, event bus, router and
subagents it shares with `App` live in `Shared`. `run` selects, with `biased`
priority, on shutdown, the mailbox, scheduled inputs and the subagent wake signal; every input is
logged by kind. It dispatches on the `Input`:

| Input | Path |
| --- | --- |
| `Rewind` | truncate the last turn, persist, publish |
| `Shell` | `run_shell` — a host process, not a turn; an empty command is rejected with a notice |
| `Slash` | `SlashRegistry::run`, then the outcome is applied |
| `Chat` | `agent.run(input, ctx, sink)` |

A turn is driven by a `tokio::select!` with `biased` priority, so shutdown is
never starved by a flood of stream deltas:

| Branch | Purpose |
| --- | --- |
| `shutdown.cancelled()` | cancel the turn and take its result |
| `control.next()` | handle a command from a frontend |
| `request_rx.recv()` | publish an approval, question or loop-limit request |
| `wake_rx.recv()` | the subagent registry changed → mirror it into `AppState` |
| `turn` | the turn future itself |

During session writes, model discovery and other I/O, `Control::drive` polls
the operation alongside control commands. Live model switches publish the
selection immediately and enqueue a config write. One worker serializes those
writes with idle model and provider changes. Shutdown drains the queue.

- The agent reads the latest `Selection` from a watch channel before each provider call, before
  gating tool calls and once each tool gets its execution slot. An in-flight
  provider call keeps its original model and effort. A queued tool that loses
  permission cannot start. The selection of an already running tool stays fixed.
- A per-turn channel carries `(TurnId, PendingRequest)` to the runtime. The driver keeps
  the responder and publishes a read-only prompt. A matching response travels
  through a oneshot channel. An incorrect ID or response kind leaves the prompt
  open. Answering, ending the turn or replacing the request emits `RequestResolved`.
- `Scheduler` holds parked chats until the turn uploads tool results.
- `App::cancel(turn_id)` cancels only if `turn_id` is still the running turn.
  Compaction is not a turn, so `App::cancel_compaction` is what aborts it;
  the TUI's cancel key calls that while the phase is `Compacting`. The driver
  ignores a delayed cancellation if its compaction ID has expired.

After the turn: session meta is stamped, trailing agent events are drained,
and state is synced. If context usage reached `compact_threshold`,
auto-compaction is armed before the turn is persisted, so a cancel during
that write aborts the summary and never calls the model. The finished turn
stays persisted; cancelling the summary does not reclassify it as a cancelled
turn. The phase returns to `Idle` when the driver is free, and stays
`ShuttingDown` if shutdown already won, so a failed turn never wedges the UI.

## State

Each `watch` update publishes an `AppState` revision containing levels,
queued input labels, the pending request and shared history.

```rust
pub enum AppPhase {
    Idle,
    Running { turn_id },
    Awaiting { turn_id },
    Cancelling { turn_id },
    Finishing,
    Compacting { id },
    ShuttingDown,
}
```

The snapshot is the only carrier of levels — mode, model, reasoning effort,
context window, providers, models, subagents, the phase itself — so a frontend
reads them as they stand and no event repeats them. What an `Awaiting` turn
waits for is the agent event that announced the request, not part of the phase,
and `Compacting` marks the driver busy summarizing. Cancel aborts that summary
request, including mid-stream, and leaves the session file where it was. The
one thing a snapshot cannot say is that the history was replaced, so that goes
out as `HistoryChanged { reason }` (`Rewound`, `Cleared`, `Compacted`,
`External`): a view rebuilds itself from the state and tells a rewind from a
`/clear`.

Each history entry pairs its message with a timestamp and optional thinking
duration. Changes to levels share the existing history slice.

The levels' `provider` is a `ProviderView`, not the app's `ProviderConfig`:
the API key stays in this layer, and a frontend is told only whether a
credential is configured. `App::provider_view` hands out that same view; the
configuration that carries the key never leaves the app layer.

`context_tokens` is the input of the last response (cache reads included) plus the
output it added to the history, and `context_window` comes from the router's model
info; both refresh on every `AgentEvent::Usage`, so the ctx% moves during a turn
instead of only at its end. Unknown windows disable the ctx% display and
auto-compaction.

## Sessions

`core/session.rs` persists a conversation as JSONL: one `Record` per line, either a
`Message`, a `TokenUsage` (written once after the final assistant message of a
user turn), a `Thinking` span for the reasoning that preceded an assistant
message (start timestamp plus `duration_ms`), a `TodoList` snapshot or
`SessionMeta`, each with a Unix-ms timestamp, appended as the turn progresses so
a crash loses nothing beyond the last unflushed line. Reading accepts older
formats — bare messages and the `{message, usage}` envelope — with timestamp 0,
and skips lines whose `type` tag it does not know, so a file written by a newer
version still loads.

The `SessionMeta` record names the format the file was written in
(`oven_proto::SESSION_FORMAT_VERSION`). A file that records a newer format than
this build reads is refused rather than half-understood: its records may mean
something this build does not know.

Each line is read knowing the format of its file: the meta that is its first
record names it, and a file whose first record is not a meta is in
`SESSION_FORMAT_WITHOUT_VERSION`. Writing takes the file's format by the same
rule. The version is taken from the raw line before the meta is read, so a
meta in a format this build does not know is refused as that format even when
its shape has changed; any integer counts as a format, so `-1` is refused like
`0` or `99`. A meta further down does not name the file's format, but one that
names a format this build does not read still refuses the file.

Before a line is deserialized, `upgrade_line` in `core/session.rs` runs
`upgrade_step` once for each version from the line's up to the one this build
writes. A legacy line — bare message or envelope — is first put into the typed
lines format 1 writes for the same records, so it goes through the same steps.
Format 2 added an optional field. Format 3 adds the asset source for
[session images](image-input.md). Both upgrades leave older lines unchanged.
The first image submission in a legacy session continues in a new v3 copy.

A file keeps the format it was written in. The records written into it are
written in that format, so a session resumed from an older file keeps meaning
what it meant: a format that does not know the working directory does not get
one, and the file keeps saying the version it said before. A new file is in
the format this build writes.

The meta also names the directory the session was started in — the root the app
was pointed at, which is the shell's directory when it was pointed at none. A
session resumed in another directory says so: the paths its conversation names
mean something else there. A file written before that was recorded names no
directory, and there is nothing to compare it against, so it is ignored.

Persistence is incremental: `persist_turn` appends only the records past
`persisted_messages`, so a turn costs one open/flush cycle no matter how long the
conversation is. A structural reset (`clear`, restoring a session) bumps the
history revision, which drops `persisted_messages` back to 0 and re-syncs
`persisted_rev`, so the next write re-syncs from the start of history instead of
skipping the reset. `rewind` rewrites the file outright. `/clear` starts a
new session with a fresh todo snapshot.

Manual and automatic compaction keep the session ID. Each successful
compaction archives the previous JSONL in a read-only segment and starts
the active context with one summary. Browsing older messages does not
send the archived turns back to the model.

The [summary request](../crates/oven-agent/src/runtime/compact.rs) asks the
model to use the user's language, keep names and identifiers paired exactly
as written, and preserve the scope of constraints and later corrections.
Summaries can still omit details. Use the archive to confirm exact wording.
If the provider reports an output limit or requests a tool during
summarization, Oven keeps the current history so the user can retry.

`SessionStore` is shared behind a `Mutex` so the runtime can point it at a new
file mid-session, and reports the session id only once the file has content —
a session that was opened but never persisted stays invisible to `/continue`.

The `recent_sessions` table in [`~/.oven/state.db`](storage.md) maps each
canonical workspace root to the session last used there. Desktop gets
previews from `index.db`. Session recovery and project deletion read the
original JSONL files and retain the existing writer locks.

## The trace of a run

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

Each bus measures elapsed time from its own origin on the process
monotonic clock. The bus routes turn context directly to the trace writer
so frontend lifecycle events keep their ordering. The writer flushes on
turn boundaries and shutdown. A crash may lose buffered events. The
reader parses JSONL as bytes and counts malformed lines, including split
UTF-8 characters. It retains complete events on either side of the damage.

The failures of a run are in the log as well: the projection writes every
agent event under the `oven.agent` target, and the default filter keeps what
happened at `info`. A reply the provider sent that cannot end the turn — it
carries no answer, or it was cut off — is reported as it happens, with what
the provider stopped for, how many blocks it sent and what it used, so the
question "why did the model answer with nothing" is answered by the log of
the run that failed, with or without a trace file.

## Slash commands

The registry in `commands/` accepts commands implementing `SlashCommand`.
The `/trace` command reads live counters without waiting for the driver.


```rust
pub struct CommandContext<'a> {
    agent: Option<&'a mut Agent>,
    pub subagents: &'a Subagents,
}

pub trait SlashCommand: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    fn execute(&self, cx: &mut CommandContext<'_>, args: &str) -> Result<CommandOutcome, AppError>;
}
```

A command reaches the driver and the subagent registry, and returns an outcome
the runtime applies. The registry is shared state a command may act on directly
— stopping or dropping a subagent is the registry's own business — while
anything that moves app state still comes back as an outcome.

`cx.agent()` hands back the driver, or `AppError::AgentBusy` while a running turn
holds it. That one call is what decides whether a command applies mid-turn or
waits: `/agents` never asks, so it works while a subagent is being watched;
`/clear`, `/compact`, `/memory`, bare `/plan`, bare `/ask` and `/setup` all ask, so they
queue. `SlashRegistry::run_shared` runs a command with no driver at all, and
`Ok(None)` is how it says the command is one that needs it.

| Command | Does |
| --- | --- |
| `/plugins` | lists plugins. Use `inspect <id>`, `enable <id> <digest>`, `disable <id>`, `reload` or `close` to manage [approved snapshots](plugins.md) |
| `/loop <goal>` | starts the [bundled review workflow](runtime.md#bundled-commands) in the default profile |
| `/watch [change\|create\|remove] <file>`, `/watch after 10m` | starts a [one-shot watch](watch.md) without interrupting a reply. Use `/watch list` or `/watch stop <id>` to manage it |
| `/model [id] [effort]` | switches (or reports) the model and reasoning effort; writes the overlay to the user config |
| `/setup name=… api_key=… [model=… base_url=… protocol=…]` | merges a provider overlay and rebuilds routing around it |
| `/compact` | archives the current context and continues the same session with a summary |
| `/clear` | clears history, todos and session |
| `/exit` | emits `goodbye` and `Exited` |
| `/mode [name]` | lists or selects a mode, including [PTC](ptc-mode.md) when available |
| `/plan [on\|off]` | changes planning or reports the current mode, planning state and checklist |
| `/ask [on\|off]` | changes or reports write restrictions and command approval |
| `/agents [<name> \| stop <name\|all> \| forget <name>]` | lists subagents, or focuses, stops and drops one |
| `/memory [show <ref> \| rm <ref>]` | lists memories, or shows or removes one. `<ref>` is `workspace/<id>`, `user/<id>`, or a bare id when it is unique |

Commands return a `CommandOutcome` the runtime interprets — `Reply` becomes a
notification, `Passthrough` falls through to an agent turn, `Exit` emits
`Exited`, `ModeChanged` switches the live mode, `ModelChanged` rebuilds routing,
`ProviderChanged` rebuilds the whole router, `Cleared` and `Compact` touch
persistence, `FocusSubagent` publishes a `SubagentEvent::Focus`, and `Memory`
is performed by the runtime against the store the builder loaded. Nothing in
`commands/` performs IO of its own.

`memory.rs` is where the memory outcomes land. It is the single implementation
of `list`, `show`, `remove` and `file_path` that `/memory` and `oven mem` share,
so the slash popup and the CLI subcommand cannot disagree about a reference or
a wording.

`core/complete.rs` holds the prefix rule the completion lists in the TUI select with:
ASCII-case-insensitive, an empty query keeping every key, and `matches_model`
also accepting the wire id a slug resolves to. `oven-tui` renders the indices
`select` returns, so the rule cannot drift between the slash popup, the picker
and the setup wizard.

## Providers and config

`provider.rs` turns config into a `Router`. The router carries the retry
policy (timeout, retries, exponential backoff from config), and every
provider with a usable key is registered as it is. If nothing registers,
`open` fails with
`no API key for any provider; set provider.api_key or run /setup`, but the
interactive path deliberately returns an *empty* router instead, so the startup
can show the setup wizard rather than an error.

`config.rs` merges a user-level `~/.oven/config.toml` (created from
`config.example.toml` on first run) with a project-level `.oven.toml`, project
settings taking precedence for providers. Unset fields fall back to
`OVEN_MODEL`, `OVEN_BASE_URL` and `OVEN_API_KEY`. The loader rejects project
`runtime.js` scripts and preserves a user's `runtime.defaults = false`.
Known vendor names are canonicalized (`grok` → `xai`, `kimi` → `moonshot`), unknown
vendors require a `base_url`, and per-model metadata can be declared in
`[providers.<slug>.models.<wire-id>]` — context window, output limit and the
capability flags — so a custom gateway still gets ctx%, auto-compaction and
correct request validation. A provider table's own flat metadata is inherited by
every model under it that leaves a field unset.

`save_provider_at` rewrites the file in the canonical format whenever `/model`
or `/setup` changes something.

Config is edited by its own CLI subcommands, so that API is split by intent rather
than by file: `load_file` reads one file with nothing merged in, `save_at`
writes a whole config back, and `remove_provider` / `remove_model` are the
deletions the merge-only `save_provider_at` cannot express — removing the
active provider reselects the first remaining one, and removing the model in
use clears the selection so it falls back to a preset. `empty()` is the
starting point for a file that does not exist yet, because `Default` seeds the
builtin `deepseek` entry and a new file must not inherit it. `provider_toml`
renders the block a save would write, with the API key masked, so a frontend
can preview it.

`provider.rs` also answers what a listing needs without spending a credential:
`provider_catalog` reads the static vendor table (empty for a custom vendor),
and `provider_models` is the real `GET /models`. `verify` sends one token so
`oven model add` can fail before it saves.

Switching providers at runtime (`set_provider`) fills missing fields from the
saved entry and the vendor presets, checks for a key and builds a candidate
router. Before activating or saving it, Oven requests the edited provider's
model list with a timeout of at most five seconds. An explicit authentication
failure reports `API key rejected` and leaves the current configuration and
router intact. Other discovery failures fall back to known and declared models.
Oven retains cached choices from other providers. During a successful swap,
subagents holding the old router finish their requests on it.

## Tools, MCP and skills

[JavaScript declarations](../runtime/tools/) define the tools. The [runtime profile](runtime.md) selects the default set, roles, mode order and prompt sections. The builder attaches skill sources, memory after `load_memory`, and delegation when enabled. The public named constructors and `BUILTIN_TOOLS` in [js/compat.rs](../crates/oven-app/src/capabilities/js/compat.rs) offer access to the same JavaScript tools. Application startup resolves the JavaScript catalog directly.

The execution adapter runs a JavaScript callback until it returns output or requests an operation. `oven-host::Workspace` asks the session to authorize the operation, then executes it or calls back into the session for live resources. Each process invocation with Ask enabled carries the actual command to the approval channel. Workspace file edits use versioned snapshots and atomic publication.

`answer` publishes a `Question` on the turn's question channel and returns
the user's reply as its result. The tool recommends up to 60 characters
for the question, 20 for each option label and 40 for each description.
Longer prompts are preserved. The tool accepts up to four options and
returns up to 4,000 Unicode code points of the user's answer, including
a trailing ellipsis if it truncates the text. It needs a frontend, so
it fails with `no user is available to answer the question` on a bare
`Agent`.

## Subagents

`capabilities/subagent.rs` supervises delegated work: one registry, one concurrency cap, one
tokio task per subagent. [`subagents.md`](./subagents.md) is the full design.

`AppBuilder` composes it with the driver, because the two have to share a
router and an event channel from the start:

```text
AppBuilder::build_agent_with_router
  ├── tools ──► Subagents::new(SubagentParts { roles, router, … })
  ├── main Agent::with_router(router, tools + task + task_output + list_models)
  └── AppAgents { main, subagents, events, wake_rx, memory, session }
```

`AppAgents` is what `spawn_runtime` takes. The channel is the reason it exists:
every agent — the driver and each subagent — reports there, so the runtime
drains it in its outer loop while it is idle, not only inside a turn. The
supervisor keeps the matching `wake` sender: a ping with no payload that says
the registry moved, so the runtime can read the snapshot and publish
`AppState.levels.subagents` only when it actually differs.

The roles a subagent may run as are partitioned by what a tool may do rather
than listed by hand, so a tool that joins the read-only set reaches `explore`
without touching `build_roles`: `explore` mounts only `ToolPermission::Read`
tools with a read-only preamble, `general` mounts everything. Neither mounts
`answer`, `todo_write`, `task`, `task_output`, `memory_write` or
`memory_forget` — they speak to the user, manage the caller's plan, or would
nest delegation.

The registry is the single source of truth. `AppState.levels.subagents` mirrors it,
`/agents` reads it, and `task_output` reads it, so a panel and a tool can never
disagree. A subagent is addressed by name (`role#N`, allocated from per-role
counters) or by 1-based position, and at most `MAX_FINISHED` finished entries are
kept for a later look. Subagents are never persisted: only the `task` call and
its result are in the driver's session, so a resumed session shows no
subagents.

Config:

```toml
[subagents]
enabled = true        # mount task / task_output / list_models
max_concurrent = 4    # further spawns wait in `queued`
max_iters = 60        # provider round trips one subagent may take
wake_on_finish = true  # a background subagent finishing starts a turn on an idle driver
```

`capabilities/mcp/` declares MCP servers in config (`mcps.<id>`, stdio via
`command`/`args`/`env`, or streamable HTTP via `url`/`headers`) and connects them
at agent build time. `McpRegistry` validates each declaration — a duplicate id,
or one with neither a command nor a url, is rejected — and each server's
`tools/list` is bridged into the agent as `<server_id>_<tool_name>`, so the
model calls them like any other tool. The protocol sits behind two small traits
— `McpCaller` (one `tools/call`) and
`McpConnector` (connect a configured server and list its tools) — which lets
tests mock the server side with mockall instead of spawning a process, and lets
`AppBuilder::with_mcp_connector` inject one. A server that fails to connect
fails the build rather than starting without its tools.

Skills are deliberately *not* tools: they contribute system-prompt guidance and
are read through `skill_read`, discovered from `~/.oven/skills` then the
project's `.oven/skills` (later paths override).

## Shell mode

An input starting with `!` is executed as a host command in the workspace root
with a 300 s timeout — no LLM turn is involved. `run_shell` reuses the same
select loop as a turn, so `App::cancel` stops the process through a
`CancellationToken`. `platform/shell.rs` then formats the result into a `<local-shell>`
envelope (command, exit code, stderr section, output) and pushes it into the
history as a user message, so the model sees what the user just ran. The same
envelope is what `LocalShell::try_parse` understands when it arrives back from
the model.

`core/mention.rs` is a separate utility for the frontend: a `nucleo`-backed fuzzy
search over the workspace files with background rescans, so `@` completion never
blocks the UI thread. It never touches the agent.

## Tests

Unit tests live in-file (`core/session.rs`, `core/config.rs`,
`core/provider.rs`, `runtime/shared.rs`, `runtime/mailbox.rs`, `commands/*`,
`capabilities/js.rs`, `capabilities/services.rs`, `capabilities/notes.rs`, `platform/*`,
`capabilities/mcp/registry.rs`, `capabilities/mcp/client_test.rs`). The
runtime's behaviour — input ordering, queued commands, mid-turn model switches,
compaction, rewinds, session switching, approval and loop-limit handling,
steering, subagent supervision — is covered by `runtime/runtime_test.rs` with a
mocked provider. `tests/` holds the integration
paths: config merging (`config.rs`), MCP wiring through a mock
connector (`mcp_client.rs`), and tool and skill mounting (`tools_mcp.rs`), plus
`public_api.rs`, which pins the paths `oven-app` re-exports so moving a module
behind a new layer cannot silently move a public one. Nothing waits on
wall-clock sleeps, and timeouts are always explicit.
