# oven-cli

The `oven-cli` crate builds the `oven` executable. Its entry point in
`src/main.rs` parses arguments with Clap. The CLI handles one-shot queries,
session selection and the `model`, [`mem`](memory.md), `trace` and [`usage`](../README.md#token-usage) subcommands.
For interactive sessions it opens an `App` and passes it to [oven-tui](oven-tui.md).

Before configuring a provider, run `oven -Q /permissions` to check workspace access or `oven usage week` to read the local report. Both commands work offline. Sending a model request requires a configured provider.

## Mode selection

| Invocation | Behavior |
| --- | --- |
| `oven` or `oven tui` | Start the TUI in the current directory, even when Desktop is installed. |
| `oven -C DIR` or `oven tui -C DIR` | Start the TUI in the specified directory. |
| `oven desktop [-C DIR]` | Start a new desktop process even from a non-interactive shell. Report a missing app or display as an error. |
| `oven -Q QUERY` | Print one response and exit. |
| `oven model`, `oven mem`, `oven trace`, `oven usage` | Run the requested management command and exit. |

`--desktop` and `--tui` are aliases for the corresponding subcommands.
`-C DIR` or `--cd DIR` selects an existing working directory. Omit it to
use the current directory. Both `oven -C DIR desktop` and `oven desktop -C DIR`
work. The TUI requires a terminal on both stdin and stdout.

`oven desktop` returns control to the shell as soon as the desktop process
starts. Its exit status reports whether the process started successfully.

`--session/-s` (also `OVEN_SESSION`) and `--continue/-c` are mutually exclusive.
`--amnesia` skips durable memory for the run, including one-shot queries.
A client using `--amnesia` cannot join a live session started with memory
enabled, even as a reader. Start a new session or wait for the old runtime
to close. A regular client joining a session started with `--amnesia` keeps
memory disabled for that runtime, including after handoff.
Desktop opens a new session and rejects these session options.

### Project environment

Use `oven environment show`, `set` or `forget` to inspect, change or remove
the saved choice for the current directory. Set and forget require an
interactive terminal. Reopen the project after a change.

On Windows 10 or when the running service reports that it cannot isolate
commands, option 1 is **Limited**. It allows ordinary project file edits.
Review the command and working directory, then select **Run on host once**
to approve one invocation. The command and its children can use your files,
credentials and network. Press Esc to reject. If requests are disabled,
`/permissions` shows the user and project restrictions. One-shot queries
cannot approve commands.

### Sharing an interactive session

Run `oven -s ID` in the same workspace to join a running session. `oven -c`
prefers an active session in the workspace and falls back to saved history.
The first client controls the session. Later clients follow the live
response in read-only mode. Scroll with the arrow keys or Page Up and
Page Down, press End to follow, or press `q` to leave. When the controller
leaves, the oldest remaining reader takes control, including any pending
approval. Rejoining does not displace that controller.

Both executables can start the local server on demand. They use a private
Unix socket or a Windows named pipe under the same user profile. No
separate installation or startup command is required. One-shot queries
(`oven -Q`), help and version checks run without starting the service.

The local server receives new image attachments alongside commands.
Both clients read saved images from the shared session store.

Desktop uses one window per user profile and build channel. You can run as many TUIs as you
need. [Scheduled tasks](desktop.md#background-operation-and-scheduled-tasks)
and work submitted in Desktop continue after the last viewer leaves.
When the last client leaves an idle session, Oven releases it. For work
started only in the TUI, a running
turn, pending question, queued input or unfinished subagent gets **60 seconds** to reconnect. Open the same
session from either interface to continue. If the turn finishes sooner,
Oven saves the result and releases the runtime. At expiry Oven cancels
outstanding work. Approvals are never granted by timeout. A TUI-only server exits when
all clients and runtimes are gone and there are no enabled schedules.
After a Desktop launch the server stays in the background when you close
the window. On Windows, **Quit Oven** also requests server shutdown. Run
`oven stop-server` after quitting all clients and finishing active work to
stop it. The next interactive launch reloads saved schedules.
A server crash loses in-flight work.
Reopen saved history and check tool effects before retrying a command.

The client that starts or restores the runtime supplies its execution
environment. Handoff preserves that environment, including PATH, proxy
settings and provider overrides. After the runtime closes, the next opener
supplies fresh values. Only selected variables are forwarded. Shell, Git,
MCP and plugin subprocesses do not inherit Oven provider overrides. See
[the environment allowlist](../crates/oven-host/src/environment.rs).
If an older standalone writer holds the file lock, the saved-history
reader requires reopening after that writer exits.

The CLI launches a separate executable without linking GPUI. It looks
beside the CLI and in the [desktop install locations](desktop.md#install-the-desktop-preview).
For a custom installation, set `OVEN_DESKTOP` to the absolute path of the
desktop executable. On Linux a non-empty `WAYLAND_DISPLAY` or `DISPLAY`
is required. If the selected executable fails to start, the CLI reports
the error. With no terminal available the TUI exits with status 2.

Warnings from config loading and session resolution go to stderr and never abort
startup. On interactive exit the resolved session id is printed as
` oven -s {id}` so it can be copied back into a shell.

### Service status

Run `oven server-status` to inspect the local service without starting
it. Use `oven server-status --json` for scripts. The result includes
`runtime` (release or development), `running`, `expected_protocol` and
the server's `protocol`. If the service cannot report activity,
`management`, `clients`, `sessions`, `running_schedules` and `idle` are
`null`. Treat unknown activity as unknown, even when no window is open.

Use a CLI from the [same build channel](storage.md) as Desktop.
Release builds use `~/.oven/run`. Debug builds now use `~/.oven/dev`.
An older debug service may still own the release endpoint. To retire
it, finish active work, quit all clients and use its original CLI or
the current release CLI to run `oven stop-server`.

The service checks again for active clients, sessions and scheduled work
before stopping. On initial launch Oven can replace a 0.4.3 or 0.4.4
service that confirms an idle shutdown. Earlier builds without that
acknowledgement need a manual exit. Reopen the new client to resume
scheduling. The [management protocol](session-wire.md#service-management-v1)
is independent of the session version.

### Diagnosing interrupted model streams

If the model stream fails, keep the session open and check which tools already
ran before asking Oven to continue. A failed first turn may have no saved
history yet. Oven does not replay a partially consumed response.

For TUI and Desktop sessions, check `~/.oven/logs/oven-server.log`. The
server opens this rotating log on the first provider stream failure.
Match the timestamp, short session ID and turn ID. Each failed attempt
records the model, protocol and stage. When available, it also records
HTTP status, timing, I/O errors and HTTP/2 reset or shutdown reasons.
`sse_data_bytes` counts data in complete events, excluding framing and
partial events. The diagnostic omits URLs, headers, prompts, tool arguments
and response text.

- `body` with `UnexpectedEof` means the HTTP body ended prematurely.
- `event_decode` means a complete SSE event could not be decoded.
- `early_eof` means the stream closed without the expected terminal event.

## `oven trace`

Use `/trace` during a turn to see the run ID and live counts. On the command
line, `oven trace ls` lists runs by start time and shows their session.
`oven trace show` opens the most recently started run. Pass a run ID or unique
prefix to select another. `oven trace stats` summarizes all retained runs.
`oven trace show --failed` keeps failures, rejections, cancellations and
their ancestors. Children appear under the tool that spawned them when
the parent call is available.

Counts cover the selected events. Elapsed time spans the first through last
event. The summary estimates provider intervals from step starts and reported
durations. It merges overlapping intervals and credits provider time first,
then tool time, then the remaining time. Retry waits are shown separately
and included in reported provider time. An interrupted step can lack timing
data. A tail can omit starts and model information.

`oven trace ls --session <id>` lists matching runs and
`oven trace show --session <id>` shows matching turns, oldest run first.
`oven trace rm <id>` removes one closed run. Use `oven trace prune --keep N`
or `oven trace prune --older-than DAYS` to remove older temporary runs.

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
Automatic and manual pruning also remove abandoned `.pending` and `.lock`
files after one hour if the run has no JSONL file and neither file is locked.

Use `oven trace show --text` to include recorded text and reasoning from
a full trace. It cannot recover omitted text.

`--tail N` shows the last N events only, for a trace too long to read at
once. The steps still say when they started, counted from the start of the
run, so a tail says where it sits in it. A trace that holds a line the reader
cannot parse — a run that was killed mid-write leaves one behind — still shows
the events that were written whole, and says how many lines were left out.

## `oven model`

`oven model ls` (or bare `oven model`) prints every configured model — the one
each provider would use, then its declarations, then the catalog `oven-llm`
ships, then `--refresh`'s endpoint answer — marking the model in use with `*`
and naming where each row came from. `oven model add` walks the same fields the
config needs, `oven model rm` drops a provider or one declaration. Both write
only `~/.oven/config.toml`; a project file that also declares the provider is
reported rather than edited.

The walk is line-oriented, not a modal: `commands/prompt.rs` prints a question,
reads one line, and takes a number as list index or anything else as the value,
so a model id can always be typed by hand. It is a `Prompter` trait, so the
whole flow is testable with scripted answers and a session with no terminal
answers nothing — every question is also a flag, and a missing required one
fails naming it (`--base-url is required (stdin is not a terminal)`). The API
key is read with the terminal in raw mode and echoed as `*`. When a provider
already has a key in the configuration, adding a model on the same connection
skips the key prompt. For example, `oven model add deepseek --model deepseek-v4-pro`
reuses the DeepSeek key. Use `--api-key` to replace the user key or
`--api-key-env` to use the environment.

`add` deliberately does not switch models: it selects the provider only when
`--activate` is passed or when nothing usable is selected already. A shipped
model is left undeclared unless a flag overrides something, because a declared
entry replaces its catalog entry instead of merging with it — so an override is
seeded from the whole catalog entry first.

### `oven model add` flags

| Flag | Purpose |
| --- | --- |
| `--base-url` | Set the endpoint for a custom provider. |
| `--protocol` | Select a custom provider's protocol (default `completions`). |
| `--api-key` / `--api-key-env` | Save a key or read it from `OVEN_API_KEY` without saving it. |
| `--model` | Set the model ID used by the provider. |
| `--context-window`, `--max-output-tokens` | Set token limits. Values like `200k` and `1m` are accepted. |
| `--no-tools`, `--no-vision` | Mark the model as lacking tool support or image input. |
| `--reasoning-effort` | Override the model's reasoning effort. See `oven model add --help` for accepted values. |
| `--activate` | Switch to the new provider and model. |
| `--no-verify` | Skip the one-token connectivity check. |
| `--yes` | Write the configuration without showing a preview. |
