# oven-cli

The `oven-cli` crate builds the `oven` executable. Its entry point in
`src/main.rs` parses arguments with Clap. The CLI handles one-shot queries,
session selection and the `model`, [`mem`](memory.md), `trace` and [`usage`](../README.md#token-usage) subcommands.
For interactive sessions it opens an `App` and passes it to [oven-tui](oven-tui.md).

Before configuring a provider, run `oven -Q "/plugins inspect review"` to inspect a local plugin or `oven -Q "/usage week"` to read the local report. Sending a model request still requires a configured provider.

## Mode selection

| Invocation | Behavior |
| --- | --- |
| `oven`, `oven -C DIR` or `oven tui [PROJECT]` | Start the terminal chat. Both stdin and stdout must be terminals. |
| `oven PROJECT`, including `oven .` | Open the installed desktop app when available. Otherwise start the TUI. |
| `oven desktop [PROJECT]` | Start a new desktop process even from a non-interactive shell. Report a missing app or display as an error. |
| `oven -Q QUERY` | Print one response and exit. |
| `oven model`, `oven mem`, `oven trace`, `oven usage` | Run the requested management command and exit. |

`--desktop` and `--tui` are aliases for the corresponding subcommands.
`-C DIR` sets the base for relative project paths and can appear before or
after a subcommand. Pass one existing directory. Use `./model` to open a
directory whose name matches a command. Desktop returns control to the
shell after spawning. Use `oven desktop -w .` or `--wait` to wait for exit.

`--session/-s` (also `OVEN_SESSION`), `--continue/-c` and `--amnesia` keep
a project launch in the terminal. The first two are mutually exclusive.
Amnesia skips durable memory for the run, including one-shot queries.
Desktop opens a new chat and rejects these session options.

The CLI launches a separate executable without linking GPUI. It looks
beside the CLI and in the [desktop install locations](desktop.md#install-the-desktop-preview).
For a custom installation, set `OVEN_DESKTOP` to the absolute path of the
desktop executable. On Linux a non-empty `WAYLAND_DISPLAY` or `DISPLAY`
is required. If the selected executable fails to start, the CLI reports
the error. With no terminal available the TUI exits with status 2.

Warnings from config loading and session resolution go to stderr and never abort
startup. On interactive exit the resolved session id is printed as
` oven -s {id}` so it can be copied back into a shell.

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
key is read with the terminal in raw mode and echoed as `*`.

`add` deliberately does not switch models: it selects the provider only when
`--activate` is passed or when nothing usable is selected already. A shipped
model is left undeclared unless a flag overrides something, because a declared
entry replaces its catalog entry instead of merging with it — so an override is
seeded from the whole catalog entry first. `README.md` has the flag list.
