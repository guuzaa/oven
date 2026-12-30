<div align="center">

<img src="./docs/logo/01-prompt.svg" alt="Oven" width="112" height="112" />

# Oven

**Lightweight by design. Fast by default.**

Oven is a lightweight, open-source harness for the terminal and desktop.
Coordinate coding agents, follow running tasks and review changes. Agents can
edit files, run shell commands, delegate tasks to
[subagents](docs/subagents.md) and
[remember workspace details](docs/memory.md) across sessions.

<p>
<img src="https://img.shields.io/badge/platform-macOS%20%7C%20Linux%20%7C%20Windows-ff8550" alt="Platform: macOS, Linux, Windows" />
<img src="https://img.shields.io/badge/rust-1.100.1%2B-ff8550" alt="Rust 1.100.1+" />
<a href="https://github.com/guuzaa/oven/releases/latest"><img src="https://img.shields.io/github/v/release/guuzaa/oven?label=release&color=ff8550" alt="Latest release" /></a>
<a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-ff8550" alt="License: MIT" /></a>
</p>

[Install](#install) · [Usage](#usage) · [Configuration](#configuration) · [Plugins](#javascript-plugins) · [Build from source](#build-from-source)

</div>

> [!WARNING]
> Oven is not ready for production use.

## Install

The [desktop preview](docs/desktop.md#install-the-desktop-preview) includes
the CLI on Apple Silicon Macs and Windows x64 and ARM64.
To install just the CLI, including on Intel Macs, Linux
and headless machines, run the command for your platform.

**macOS and Linux**

```bash
curl -fsSL https://oven.paulden.site/install | bash
```

**Windows (PowerShell)**

```powershell
irm https://oven.paulden.site/install | iex
```

Restart your terminal and run `oven --help` to verify the installation.

## Usage

In [Oven Desktop](docs/desktop.md), choose a **workspace** on the left.
Use the **session** in the center to submit tasks and respond to approvals.
Open the **workbench** on the right to inspect files, changes and traces.

In the terminal, open your workspace directory. Run the first command to choose a provider and
model, then run `oven` to start a session.

```bash
oven model add --activate
oven
```

Press **Enter** to send a prompt, **Shift+Tab** to cycle through available
modes, or **Esc** twice to cancel a running turn. **Ctrl+C** quits.

Agent is the default. Use [PTC](docs/ptc-mode.md) with `/mode ptc` to
search, edit and verify changes across files in one step. Switch back with
`/mode agent` for delegation or checklist tools. Use `/plan on` for planning
and `/ask on` to hide file writers and review each model command.
An approved command can still change files. Each setting
stays active across mode changes until you turn it off.
On Windows, PTC starts disabled. Review [PTC isolation](docs/ptc-mode.md#ptc-isolation)
before enabling process compatibility.

```bash
oven tui                              # Start the TUI (same as oven)
oven ptc status                       # Show local PTC isolation and preference
oven desktop                          # Open the current workspace in Desktop
oven desktop -C /path/to/project       # Open another directory in Desktop
oven -Q "What does this project do?"  # Ask a single question
oven -c                               # Resume the latest session in this directory
oven --session my-session             # Open a named session
oven -C /path/to/project              # Work in another directory
oven --amnesia                        # Skip durable memory for this run
```

Use `/model` to switch models and `/permissions` to check the current session.
In Desktop, open the combined mode and permissions menu to change modes,
manage access and approvals, or revoke grants. Model and reasoning effort
remain separate controls. Set defaults for new sessions under **Settings →
User configuration → Default permissions**. Full Access always requires a
separate confirmation in the current session.

Use `oven mem` in a terminal to manage saved memories explicitly.

## Configuration

Choose a project environment when opening a new directory in Desktop or the
interactive terminal. Oven remembers your choice for that directory only.

| Environment | Model access |
| --- | --- |
| **Native** | For projects you trust. Commands run as you with access to host files, credentials and the network. Project integrations can run. |
| **Sandbox** (Workspace) | Can overwrite ordinary workspace files. Commands run in an offline copy. If isolation fails, file tools remain available. |
| **Limited** | Can read and edit ordinary project files. Each command requires your approval to run on the host with your files, credentials and network. Network tools are disabled. |
| **Read Only** | Can read ordinary workspace files. Model commands, writes and tool network requests are blocked. |

On Windows 10 and other systems without command isolation, choose **Limited**,
**Read Only**, or **Native** for a trusted folder. Native always requires
confirmation. If a saved Sandbox project loses command isolation, Desktop
offers to switch to Limited or review Native access. Changing the environment
reconnects the idle conversation and preserves its draft. No command is replayed.
Use `oven environment set` to change the choice from a terminal.

File contents and tool output may reach the configured model in every environment.
One-shot queries, scheduled runs and subagents cannot inherit Native access
or approve host commands. Limited gives them file access only. A saved Read
Only choice also applies to these runs. If the directory decision cannot be
verified, Oven requires Read Only.

Finish active work, quit old clients and upgrade the CLI and Desktop together.
The new client can replace an idle 0.4.3 or 0.4.4 service on startup.
Run [`oven server-status`](docs/oven-cli.md#service-status) to check the
current build's service. If an older service cannot confirm idle shutdown,
quit it using the matching installation and retry. [Windows Setup](docs/desktop.md#install-the-desktop-preview)
also verifies the installation before replacing files. Reopen Oven to
resume scheduled work.
Use `/permissions` in the session to check its
actual environment, directory choice and configuration limits.
`oven -Q /permissions` reports a separate, noninteractive run.
See the [migration guide and platform results](docs/permissions-preview.md).

Keep provider settings in [`~/.oven/config.toml`](crates/oven-app/config.example.toml).
Old user files are read in place. Unset provider fields fall back to
`OVEN_MODEL`, `OVEN_API_KEY` and `OVEN_BASE_URL`. Project `.oven.toml` can only
narrow access. Review and move any needed project provider settings yourself.
Use `profile = "read_only"` in the user file to require Read Only everywhere.
Use `sandbox = "on"` to cap normal startup at Sandbox. The value `"off"` still
requires an explicit Native choice for the directory. Older `profile = "workspace"`
and `approval = "on_request"` settings remain valid.

```toml
[permissions]
# sandbox = "on"
approval = "on-request" # or "never" to reject operations that need approval
# allow_host_exception = false # block command requests in both Limited and Sandbox
allow_full_access = false
```

By default, only Limited projects can request one-time host execution.
Older configurations may explicitly set `allow_host_exception = false`.
Remove that line to restore the default or select **Limited only** in
Desktop's default permissions. Setting it to `true` also allows manual
requests in Sandbox when isolation is unavailable.

Run `oven model` to list models or `oven model add` to configure a provider.
Add `--api-key-env` to read the key from `OVEN_API_KEY` without saving it.

<details>
<summary>Flags for <code>oven model add</code></summary>

| Flag | Meaning |
| --- | --- |
| `--base-url` | endpoint for a custom provider |
| `--protocol` | protocol for a custom provider (default `completions`) |
| `--api-key` / `--api-key-env` | save a key, or read `OVEN_API_KEY` instead |
| `--model` | model ID used by the provider |
| `--context-window`, `--max-output-tokens` | limits, as `200k` or `1m` |
| `--no-tools`, `--no-vision` | capabilities the model lacks |
| `--reasoning-effort` | `none`, `low`, `medium` or `high` |
| `--activate` | also make this provider and model current |
| `--no-verify` | skip the one-token check that the key and endpoint work |
| `--yes` | write without showing the preview |

</details>

See [provider settings](docs/oven-app.md#providers-and-config) and
[runtime profiles](docs/runtime.md) for advanced configuration.

## Extension compatibility

Native can load MCP definitions, approved plugins, runtime scripts, browser
tools, skills, memory, project instructions and Git context. Sandbox, Limited and
Read Only leave these integrations inactive, including bundled JavaScript
commands such as `/loop` and `/usage`. Temporary Full Access does not start
them. Reopen a project after changing its environment in another client.

## Token usage

Run `oven usage` in a terminal to see token counts across
workspaces. Add `week`, `month` or `year` for the past 7, 30 or 365 days.

The report runs locally and counts only [retained traces](docs/oven-cli.md#oven-trace),
including subagent calls. Cached tokens count toward input. A dash (—) means
cache data is unavailable and ≥ marks a lower bound.

## Build from source

Rustup selects the toolchain pinned in [`rust-toolchain.toml`](rust-toolchain.toml).
From the repository root, build and run the CLI with its built-in TUI.

```bash
cargo xtask build --tui --release
./target/release/oven
```

For [Desktop](docs/desktop.md#desktop-prerequisites), use `cargo xtask build --desktop`.
Omit the client flag to build both binaries in one Cargo invocation.
Builds go to `target/debug` by default. Add `-r` for `target/release`.

Run [CI checks](docs/ci.md#run-locally) with `cargo xtask ci` or select
[end-to-end scenarios](docs/e2e.md) with `cargo xtask e2e`.

## License

[MIT](LICENSE).
