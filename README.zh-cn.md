<div align="center">

<img src="./docs/logo/01-prompt.svg" alt="Oven" width="112" height="112" />

# Oven

[English](README.md) · **简体中文** · [日本語](README.ja.md) · [한국어](README.ko.md)

<p align="center">
  <a href="https://github.com/guuzaa/oven/releases/latest"><img src="https://img.shields.io/github/v/release/guuzaa/oven?label=release&amp;color=2f6feb" alt="最新版本" /></a>
  <a href="https://github.com/guuzaa/oven/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/guuzaa/oven/ci.yml?branch=master&amp;event=push&amp;label=CI" alt="持续集成状态" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey" alt="支持 macOS 和 Windows" />
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="使用 Rust 和 GPUI 构建" />
  <a href="LICENSE"><img src="https://img.shields.io/github/license/guuzaa/oven?color=green" alt="MIT 许可证" /></a>
  <img src="https://img.shields.io/badge/status-preview-orange" alt="预览版" />
</p>

**轻量设计，天生就快。**

Oven 是适用于终端和桌面的轻量开源智能体框架。
你可以把任务交给编程智能体，跟踪它执行的命令，逐个文件审查改动。

</div>

> [!WARNING]
> Oven 目前是预览版，尚不适合在生产环境中使用。

## 安装

[下载 Oven 桌面版](https://oven.paulden.site/zh/downloads#desktop)，支持搭载 Apple 芯片的 Mac 和 Windows x64/ARM64。
桌面版已包含 CLI，升级时请[同时更新两端](docs/permissions-preview.md#从旧版本升级)。

如果只需安装 CLI，请按系统选择命令。

**macOS / Linux**

```bash
curl -fsSL https://oven.paulden.site/install | bash
```

**Windows (PowerShell)**

```powershell
irm https://oven.paulden.site/install | iex
```

## 快速上手

**桌面版** — 打开项目文件夹，前往「设置 → 模型与服务商 → 添加服务商」。
在中间的会话里提交任务，在右侧工作台审查改动。

**终端** — 重新打开终端，进入项目目录。
先用第一条命令[配置模型](docs/model-setup.md)，按提示填写 API 密钥，再用第二条命令启动会话。

```bash
oven model add --activate
oven
```

试着问问「项目的入口在哪里？怎么运行测试？」
用 `/model` 切换模型，用 `/permissions` 查看当前权限。在终端运行 `oven -c` 可继续之前的会话。

## 项目权限

Oven 会为每个目录记住你的选择。无论选择哪种环境，文件内容和工具输出都可能发送给模型服务商。

| 运行环境 | 智能体权限 |
| --- | --- |
| 只读 | 只能读取项目文件，不能写入、执行命令或使用联网工具。 |
| 沙箱 | 可以编辑项目文件，命令在离线副本中运行。 |
| 受限编辑 | 可以编辑项目文件，每条命令都需你批准后才能在本机执行。 |
| 本机 | 以你的身份执行命令，可加载项目集成。仅用于可信项目。 |

在本机执行的命令可以访问你的文件、凭据和网络。只有本机环境能启用[插件](docs/plugins.md)、MCP 和[记忆](docs/memory.md)。
运行 `oven environment set` 可更改[项目运行环境](docs/oven-cli.md#project-environment)。

## Token 用量

`oven usage` 根据[本地执行记录](docs/oven-cli.md#oven-trace)统计所有工作区的 Token 用量。
加上 `week`、`month` 或 `year` 可分别查看最近 7、30 或 365 天的用量。

## 从源码构建

Rustup 会自动选择[项目指定的工具链](rust-toolchain.toml)。在仓库根目录构建并运行 CLI。

```bash
cargo xtask build --tui --release
./target/release/oven
```

用 `cargo xtask build --desktop` 构建[桌面版](docs/desktop.md#desktop-prerequisites)，用 `cargo xtask ci` 运行 [CI 检查](docs/ci.md#run-locally)。

## 延伸阅读

[使用文档](https://oven.paulden.site/zh/docs) · [CLI 参考](docs/oven-cli.md) · [`~/.oven/config.toml`](crates/oven-app/config.example.toml) · [子智能体](docs/subagents.md) · [PTC](docs/ptc-mode.md)
