<div align="center">

<img src="./docs/logo/01-prompt.svg" alt="Oven" width="112" height="112" />

# Oven

**English** · [简体中文](README.zh-cn.md) · [日本語](README.ja.md) · [한국어](README.ko.md)

<p align="center">
  <a href="https://github.com/guuzaa/oven/releases/latest"><img src="https://img.shields.io/github/v/release/guuzaa/oven?label=release&amp;color=2f6feb" alt="Latest release" /></a>
  <a href="https://github.com/guuzaa/oven/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/guuzaa/oven/ci.yml?branch=master&amp;event=push&amp;label=CI" alt="CI status" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey" alt="macOS and Windows" />
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="Built with Rust and GPUI" />
  <a href="LICENSE"><img src="https://img.shields.io/github/license/guuzaa/oven?color=green" alt="MIT license" /></a>
  <img src="https://img.shields.io/badge/status-preview-orange" alt="Preview" />
</p>

**Lightweight by design. Fast by default.**

Oven is a lightweight, open-source harness for the terminal and desktop.
Give coding agents a task, follow the commands they run and review changes file by file.

</div>

> [!WARNING]
> Oven is in preview and is not ready for production use.

## Install

[Download Oven Desktop](https://oven.paulden.site/downloads#desktop) for Apple Silicon Macs or Windows x64/ARM64.
It includes the CLI. [Upgrade both together](docs/permissions-preview.md#从旧版本升级).

To install just the CLI, run the command for your platform.

**macOS / Linux**

```bash
curl -fsSL https://oven.paulden.site/install | bash
```

**Windows (PowerShell)**

```powershell
irm https://oven.paulden.site/install | iex
```

## Usage

**Desktop** — Open a project folder, then go to **Settings → Models & providers → Add provider**.
Send a task in the center pane and review changes in the workbench on the right.

**Terminal** — Reopen your terminal in the project directory.
The first command walks you through [model setup](docs/model-setup.md). Enter your API key if prompted. The second starts a session.

```bash
oven model add --activate
oven
```

Try asking “Where is the entry point, and how do I run the tests?”
Use `/model` to switch models and `/permissions` to check access. Run `oven -c` to resume a session.

## Project permissions

Oven remembers your choice for each directory. In every environment, file contents and tool output may be sent to your model provider.

| Environment | What the agent can do |
| --- | --- |
| Read Only | Read project files. Writes, commands and network tools are blocked. |
| Sandbox | Edit project files. Commands run in an offline copy. |
| Limited | Edit project files. Each command needs your approval to run on your machine. |
| Native | Run commands as you and load project integrations. Use only for trusted projects. |

Host commands can access your files, credentials and network. Only Native enables [plugins](docs/plugins.md), MCP and [memory](docs/memory.md).
Run `oven environment set` to change the [project environment](docs/oven-cli.md#project-environment).

## Token usage

`oven usage` reports token counts across workspaces from [local traces](docs/oven-cli.md#oven-trace).
Add `week`, `month` or `year` for the last 7, 30 or 365 days.

## Build from source

Rustup selects the [pinned toolchain](rust-toolchain.toml). From the repository root, build and run the CLI.

```bash
cargo xtask build --tui --release
./target/release/oven
```

For [Desktop](docs/desktop.md#desktop-prerequisites), use `cargo xtask build --desktop`. Run [CI checks](docs/ci.md#run-locally) with `cargo xtask ci`.

## Further reading

[User guide](https://oven.paulden.site/docs) · [CLI reference](docs/oven-cli.md) · [`~/.oven/config.toml`](crates/oven-app/config.example.toml) · [Subagents](docs/subagents.md) · [PTC](docs/ptc-mode.md)
