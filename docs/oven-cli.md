# oven-cli

The `oven-cli` crate builds the `oven` executable. Its entry point in
`src/main.rs` parses arguments with Clap. The CLI handles one-shot queries,
session selection and the `model`, [`mem`](memory.md) and `trace` subcommands.
For interactive sessions it opens an `App` and passes it to [oven-tui](oven-tui.md).

## Mode selection

`Cli` has these flags: `--cd/-C` (workspace root, global so it may follow a
subcommand), `--session/-s` and `--continue/-c` (mutually exclusive session
selection; an explicit id wins, otherwise the newest session for this root),
`--query/-Q`, `--amnesia` (skip loading durable memory for this run, in
both interactive and headless modes; `oven mem` is unaffected), and `--trace
MODE` (what the trace of the run keeps: `full` writes every word of it,
`quiet` writes no trace at all; without the flag the trace keeps the shape of
the run).

`Cli::run` dispatches to one of four modes:

| Condition | Behavior |
| --- | --- |
| a subcommand is present | run it and exit; no session, no TUI (`oven model …`) |
| `--query QUERY` present | headless: `AppBuilder::query`, print the response, exit. No TUI is started. |
| `--query` absent and stdin/stdout are both TTYs | interactive: `oven_tui::run(app)` |
| `--query` absent and either side is not a TTY | print usage, exit code `2` |

Warnings from config loading and session resolution go to stderr and never abort
startup. On interactive exit the resolved session id is printed as
` oven -s {id}` so it can be copied back into a shell.

## `oven trace`

Use `/trace` during a turn to see the run ID and live counts. On the command
line, `oven trace ls` lists runs by last write and shows their initial session.
`oven trace show` opens the most recently written run. Pass a run ID or unique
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
or `oven trace prune --older-than DAYS` to remove older runs.

Each run writes one JSONL file under `.oven/trace/` unless you pass
`--trace quiet`. The default stores identifiers, model and tool names, usage,
timings and outcomes. It omits prompts, reasoning, replies, tool summaries,
tool output, error messages, questions and todo text. `--trace full` keeps
the original event bodies, which may contain sensitive information.
Session persistence and logging operate independently.

By default, automatic cleanup keeps up to 20 closed runs within 128 MiB.
The newest run stays even if it exceeds the budget. Set `trace_max_mb = 0`
to disable the size limit or `trace_keep = 0` to disable automatic cleanup.
Active writers hold a file lock. Pruning skips them and explicit removal
reports that the run is active.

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
