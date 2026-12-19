<div align="center">

<img src="./docs/logo/01-prompt.svg" alt="Oven" width="112" height="112" />

# Oven

**Lightweight by design. Fast by default.**

Oven is a lightweight, open-source coding agent. Small binaries. Fast startup. Low memory usage.

Oven reads and edits your files, runs shell commands, delegates to subagents and remembers your project between sessions. Extend the terminal and desktop app with JavaScript commands, tools and hooks.

<p>
<img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-ff8550" alt="Platform: macOS, Linux, Windows" />
<img src="https://img.shields.io/badge/rust-1.100.1%2B-ff8550" alt="Rust 1.100.1+" />
<a href="https://github.com/guuzaa/oven/releases/latest"><img src="https://img.shields.io/github/v/release/guuzaa/oven?label=release&color=ff8550" alt="Latest release" /></a>
<a href="https://github.com/guuzaa/oven/blob/master/LICENSE"><img src="https://img.shields.io/badge/license-MIT-ff8550" alt="License: MIT" /></a>
</p>

[Desktop preview](docs/desktop.md) · [Install](#install) · [Usage](#usage) · [Configuration](#configuration) ·
[JavaScript plugins](#javascript-plugins) · [Interactive mode](#interactive-mode) · [Build from source](#build-from-source) ·
[License](#license)

</div>

> [!WARNING]
> **Status: not production-ready.**

## JavaScript plugins

Starting with v0.3.0, both [downloads](https://oven.paulden.site/downloads)
embed [QuickJS](docs/quickjs.md). Plugins run without Node.js. If you tried
the Lua prototype, follow the [migration notes](docs/plugins.md#moving-from-the-lua-prototype).

### Try a code review

1. Create `.oven/plugins/` in your project or `~/.oven/plugins/` for all projects.
   Copy [review.js](examples/plugins/review.js) there. If Oven is open, run `/plugins reload`.
2. Run `/plugins inspect review`. Check the path, source and requested capabilities.
   Only approve code you trust. Plugins can influence model requests and tool choices.
3. On desktop choose **Approve and enable**. In the TUI, press **Ctrl+Y** in an
   empty composer to fill in `/plugins enable review <digest>`, then **Enter** to confirm.
4. Try `/review focus on error handling`. The extra review instructions apply to this turn.
   Run `/plugins disable review` to revoke approval.

After editing a plugin, reload, inspect the diff and approve the new version.
Set `OVEN_NO_PLUGINS=1` before launch to skip external plugins and user profile scripts.
The default profile still provides [`/loop <goal>`](docs/plugins.md#loop-over-a-change-goal)
to implement, verify and review a change in one turn.

For a multi-step change, install [Forge](examples/plugins/forge/README.md).
Start with `/forge <goal>`, check `/forge status` locally, and use `/forge resume`
to continue from a saved workspace checkpoint.

### Write a plugin

Start with the [API 1 guide](docs/plugins.md#api-1), [hook timing](docs/hooks.md) and [offline tests](docs/runtime.md#test-javascript-tools).
The [review package](examples/plugins/review/) adds a tool, template, module and skill.
Install it **instead of** the single file because both use the same ID.
See [find-context.js](examples/plugins/find-context.js) for workspace reads and
[plan-execute.js](examples/plugins/plan-execute.js) for a two-stage workflow.
See the [QuickJS benchmarks](docs/quickjs-performance.md) and [design decisions](docs/plugin-decisions.md).

## Install

For the native macOS or Windows app, see [Install the desktop preview](docs/desktop.md#install-the-desktop-preview).
The commands below install the CLI.

macOS / Linux:

```bash
curl -fsSL https://oven.paulden.site/install | bash
```

Windows (PowerShell):

```powershell
irm https://oven.paulden.site/install | iex
```

> [!NOTE]
> `/install` serves the script matching the caller (`PowerShell/` in the
> `User-Agent` selects `install.ps1`); `/install.sh` and `/install.ps1` still work.

Restart your terminal, then verify with `oven --help`.

## Usage

```bash
# One-shot query
oven -Q "what does this project do?"

# Interactive TUI
oven

# Supply a model and key when unset in config
OVEN_MODEL=deepseek-v4-flash OVEN_API_KEY=sk-xxx oven

# Resume a session
oven --session my-session
oven -c                 # resume the most recent session in this directory

# Work in a different directory
oven -C /path/to/project

# Run without durable memory: no memory tools, nothing recalled into the prompt
oven --amnesia

# List, add and remove provider models without starting the TUI
oven model
oven model add            # asks for what the flags leave out
oven model rm xai
```

Run `oven --help` for the full CLI.

## How it works

Oven runs inside your project directory and supports Chat Completions and
Responses endpoints. The model can read and write files,
run shell commands, and delegate jobs to subagents
([`docs/subagents.md`](docs/subagents.md)).

- Durable memory under `.oven/memory` / `~/.oven/memory`, injected into the
  system prompt and managed with `memory_list`, `memory_search`, `memory_read`, `memory_write`,
  `memory_forget` or `/memory` ([`docs/memory.md`](docs/memory.md))
- MCP servers mounted as `<server>_<tool>` ([`docs/oven-app.md`](docs/oven-app.md))
- Sessions as JSONL files under `~/.oven/sessions/`, resumed with `-c`
- The architecture is described in [`docs/architectures.md`](docs/architectures.md)

## Configuration

Oven loads `~/.oven/config.toml` (created from a template on first run), then
merges project settings from `.oven.toml`. Provider settings fall back to
`OVEN_MODEL`, `OVEN_API_KEY` and `OVEN_BASE_URL` when the corresponding fields
are unset. Keep `runtime.js` in the user config. For project-specific JavaScript,
use [reviewable plugins](#javascript-plugins) under `.oven/plugins/`.

`oven model` manages that file without starting the TUI:

```bash
oven model                       # every configured and shipped model
oven model ls myproxy            # just one provider
oven model add                   # interactive: provider, endpoint, key, model, limits
oven model rm myproxy/my-model   # drop one model; `oven model rm myproxy` drops the rest
```

`oven model add` writes to `~/.oven/config.toml` and, unless `--activate` is
passed, leaves the current model selected. Every question is also a flag, so a
script needs no answers at all — a missing required one fails naming it:

```bash
oven model add myproxy --base-url https://proxy.example/v1 --api-key sk-xxx \
  --model my-model --context-window 200k --max-output-tokens 8k --no-vision
```

| Flag | Meaning |
| --- | --- |
| `--base-url` | endpoint; required for a vendor oven does not ship |
| `--protocol` | `completions` (default) or `responses`; unknown vendors only |
| `--api-key` / `--api-key-env` | save a key, or read `OVEN_API_KEY` instead |
| `--model` | wire id to add |
| `--context-window`, `--max-output-tokens` | limits, as `200k` or `1m` |
| `--no-tools`, `--no-vision` | capabilities the model lacks |
| `--reasoning-effort` | `none`, `low`, `medium` or `high` |
| `--activate` | also make this provider and model current |
| `--no-verify` | skip the one-token check that the key and endpoint work |
| `--yes` | write without showing the preview |

```toml
# Provider in use; every vendor is declared under [providers.<slug>].
active = "deepseek"

# Fraction of the model's context window that triggers automatic history
# compaction after a turn completes. 0 disables auto-compaction; /compact
# still works. Ignored when the active model's window size is unknown.
compact_threshold = 0.8

# Provider round trips one turn may take before the loop asks to continue.
max_iters = 200

# Keep the newest temporary runs. Zero disables all automatic cleanup.
trace_keep = 20
# Soft limit in MiB. Zero disables the size limit. The newest run always stays.
trace_max_mb = 128

[runtime]
defaults = true
discovery = "auto"

# Optional exclusions from the default profile
# [tools]
# disable = ["bash"]

[subagents]
enabled = true
max_concurrent = 4
max_iters = 60

[providers.deepseek]
model = "deepseek-v4-flash"
base_url = "https://api.deepseek.com"
api_key = "sk-xxx"
reasoning_effort = "high"

[providers.xai]
api_key = "xai-xxx"
reasoning_effort = "low"

# Only for a model oven does not ship: the wire id is the table key, and the
# limits are what turn on ctx% display and auto-compaction. Any of those keys
# can instead sit in the provider table itself, as a default for every model
# below it that leaves the field unset.
# [providers.myproxy]
# base_url = "https://example.com/v1"
# api_key = "sk-xxx"
# model = "my-model"
# context_window = 200000
# [providers.myproxy.models."my-model"]
# max_output_tokens = 8192
```

- The [runtime profile](docs/runtime.md) selects built-in tools, commands, modes,
  roles and prompts. Set `disable` under `[tools]` or `[modes]`
  to exclude built-ins or remove modes. Start a new session after profile changes.
- With `discovery = "auto"`, larger tool sets can use `tool_search` and
  `tool_invoke`. See [tool discovery](docs/plugins.md#tool-discovery) for provider
  limits, preferences and the `"off"` and `"always"` options.
- `max_iters` — provider round trips one turn may take before the loop asks
  whether to continue; `[subagents]` tunes delegation (`enabled`,
  `max_concurrent`, and the subagents' own `max_iters`).
- `trace_keep` — how many temporary runs Oven keeps; the newest ones stay and
  the older ones go, and `0` disables automatic cleanup.
- `trace_max_mb` sets the soft size limit for closed temporary runs. The newest stays
  even when it exceeds the limit. Set `0` for count-only retention.
- `active` — the canonical vendor slug in use; aliases are accepted on read
  (`grok` → `xai`, `kimi` → `moonshot`, `glm` → `zhipu`). A known vendor needs
  only `api_key`: its endpoint, wire protocol and model catalog come from
  `oven-llm`. A custom vendor also needs `base_url`, and may set `protocol`
  (`completions` or `responses`) to override the default.
- a provider table may also carry `context_window`, `max_output_tokens`,
  `supports_system_prompt`, `supports_tools`, `supports_streaming` or
  `supports_vision` directly: they are the defaults every entry under
  `[providers.<slug>.models]` inherits wherever it leaves a field unset, so a
  vendor whose models share one window declares it once. A model that sets a
  field keeps its own value, and the stored entries stay as written.
- `[mcps]` — MCP servers: stdio (`command`/`args`/`env`) or remote
  streamable HTTP (`url`/`headers`); their tools are mounted as
  `<server>_<tool>`.
- `AGENTS.md` / `CLAUDE.md` from `~/.oven/` and the project root are
  injected into the system prompt.
- Skills live in `SKILL.md` directories under `~/.oven/skills/`
  and `.oven/skills/` (project wins).
- Sessions are JSONL files under `~/.oven/sessions/`.

## Interactive mode

Type a prompt and press Enter to send. `Esc Esc` cancels a running turn, or
rewinds the last exchange when idle. `Shift+Tab` cycles through Agent, Plan and Ask by default.
`Ctrl-C` quits.

## Slash commands

| Command  | What it does |
|----------|--------------|
| `/plugins` | List plugins. Use `inspect <id>`, `reload`, `disable <id>` or `close` to manage them |
| `/loop <goal>` | Implement and review a change with the default profile |
| `/attach <path>` | Add a PNG or JPEG. See [image commands](docs/image-input.md) |
| `/usage [week\|month\|year\|all]` | Show total and per-model input and output tokens across projects |
| `/trace` | Show live counts and the current run ID |
| `/clear` | New chat (new session, old file kept) |
| `/exit`  | Quit |
| `/model` | Switch model: `/model <id> [none\|low\|medium\|high]` |
| `/setup` | Configure provider: `/setup name=... api_key=...` |
| `/plan`  | Show mode and checklist. Switch with `/plan on` or `/plan off` |
| `/agents` | List subagents; `/agents <name>` opens one, `/agents stop <name\|all>` stops them |
| `/compact`  | Compact conversation history into a summary; auto-compaction triggers at `compact_threshold`. |
| `/memory` | List, show or remove memories: `/memory [show <ref> \| rm <ref>]`, where `<ref>` is `workspace/<id>`, `user/<id>` or a bare id |

The TUI reads cached model metadata at startup. Running `/model` checks for
updates from models.dev in the background. The desktop app checks at startup.
Both share `~/.oven/cache/models-v1.json` and make at most one download attempt
per hour, including failed attempts. If an update fails, Oven keeps the last
valid cache or uses the built-in defaults. Explicit settings take priority.

## Token usage

Run `oven usage` in a shell or `/usage` in a chat. Both show all retained
history by default. Use `week`, `month`, or `year` for a rolling window of
7, 30, or 365 days. For example, `oven usage month` and `/usage month`
show the same 30-day report.

Totals include input and output tokens reported by providers for all models
and subagents in saved session traces and retained temporary runs. Cached
context tokens are part of input. A dash (—) means cache usage was unavailable,
and ≥ marks a lower bound when only some requests reported it. Deleted
traces and runs with tracing disabled are missing from these counts. The
report runs locally and makes no model request. New traces attribute each
step to its selected model, including changes during a turn. Older traces
can only identify the model recorded at the start of each turn.

## Traces

Oven appends execution history to `~/.oven/traces/<session-id>.jsonl`.
Resuming a session adds a run to the same file. Deleting the session removes
its history. Session history has no automatic count or size limit. The first
read in the desktop timeline or a new turn imports matching records from
the project's legacy `.oven/trace/` directory if present. Original files
stay in place because one run may contain turns from several sessions.
After upgrading, open Trace for an older session to include its imported
records in the usage report. Refresh the report after the import.

New records contain identifiers, model and tool names, usage, timings and
outcomes. They omit prompts, reasoning, responses and tool output. Older
full traces may contain sensitive text.

Temporary runs without a session use `~/.oven/traces/runs/`. Only these
runs are subject to `trace_keep` (20 by default), `trace_max_mb` (128 MiB)
and `oven trace prune`. The newest temporary run survives the size limit.

```sh
oven trace show                # Most recently started run
oven trace show --failed       # Failures and their parent calls
oven trace stats               # Summaries of retained runs
oven trace ls --session <id>   # Runs containing this session
```

## Logs

Oven writes a rotating log to `~/.oven/logs/oven.log` (10 MiB per file, one backup). The TUI never prints logs to the terminal. Increase verbosity with `OVEN_LOG=debug` (or `RUST_LOG`).

## Build from source

Rustup selects Rust 1.100.1 from `rust-toolchain.toml`. The default members
build the CLI and libraries. On macOS and Windows, use
`cargo run -p oven-desktop` for the [desktop preview](docs/desktop.md).

```bash
# From the repository root
cargo build --release --locked -p oven-cli
./target/release/oven
```

## License

[MIT](LICENSE).
