<div align="center">

<img src="./docs/logo/01-prompt.svg" alt="Oven" width="112" height="112" />

# Oven

[English](README.md) · [简体中文](README.zh-cn.md) · **日本語** · [한국어](README.ko.md)

<p align="center">
  <a href="https://github.com/guuzaa/oven/releases/latest"><img src="https://img.shields.io/github/v/release/guuzaa/oven?label=release&amp;color=2f6feb" alt="最新リリース" /></a>
  <a href="https://github.com/guuzaa/oven/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/guuzaa/oven/ci.yml?branch=master&amp;event=push&amp;label=CI" alt="CI の状態" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey" alt="macOS と Windows に対応" />
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="Rust と GPUI で開発" />
  <a href="LICENSE"><img src="https://img.shields.io/github/license/guuzaa/oven?color=green" alt="MIT ライセンス" /></a>
  <img src="https://img.shields.io/badge/status-preview-orange" alt="プレビュー版" />
</p>

**軽量設計。はじめから高速。**

Oven はターミナルとデスクトップで使える軽量なオープンソースのエージェントハーネスです。
コーディングエージェントに作業を任せ、実行中のコマンドを追いながら、ファイルごとに変更を確認できます。

</div>

> [!WARNING]
> Oven はプレビュー版です。本番環境での使用はお控えください。

## インストール

[Oven デスクトップ版](https://oven.paulden.site/ja/downloads#desktop)は Apple シリコン搭載の Mac と Windows x64/ARM64 に対応しています。
CLI も同梱されています。更新時は[両方を一緒にアップグレード](docs/permissions-preview.md#从旧版本升级)してください。

CLI だけをインストールする場合は、OS に合わせて次のコマンドを実行します。

**macOS / Linux**

```bash
curl -fsSL https://oven.paulden.site/install | bash
```

**Windows (PowerShell)**

```powershell
irm https://oven.paulden.site/install | iex
```

## 使い方

**デスクトップ** — プロジェクトフォルダを開き、「設定 → モデルとプロバイダー → プロバイダーを追加」を選びます。
中央のセッションで作業を依頼し、右側のワークベンチで変更を確認します。

**ターミナル** — ターミナルを開き直し、プロジェクトのディレクトリに移動します。
最初のコマンドで[モデルを設定](docs/model-setup.md)し、必要に応じて API キーを入力します。次のコマンドでセッションを開始します。

```bash
oven model add --activate
oven
```

まずは「このプロジェクトのエントリーポイントはどこですか？ テストの実行方法も教えてください」と聞いてみましょう。
`/model` でモデルを切り替え、`/permissions` で権限を確認できます。ターミナルで `oven -c` を実行すると、セッションを再開できます。

## プロジェクトの権限

Oven はディレクトリごとに選択した環境を記憶します。どの環境でも、ファイルの内容やツールの出力がモデルのプロバイダーに送信されることがあります。

| 実行環境 | エージェントの権限 |
| --- | --- |
| 読み取り専用 | プロジェクトのファイルを読み取れます。書き込み、コマンドの実行、ネットワークツールの使用はできません。 |
| サンドボックス | プロジェクトのファイルを編集できます。コマンドはネットワークから切り離したコピー上で実行します。 |
| 制限付き編集 | プロジェクトのファイルを編集できます。この端末でコマンドを実行するには毎回承認が必要です。 |
| ネイティブ | ユーザー権限でコマンドを実行し、プロジェクトの連携機能を利用できます。信頼できるプロジェクトでのみ選んでください。 |

ホスト上で実行するコマンドは、ユーザーのファイル、認証情報、ネットワークにアクセスできます。
[プラグイン](docs/plugins.md)、MCP、[メモリ](docs/memory.md)を有効にできるのはネイティブ環境だけです。
`oven environment set` で[プロジェクトの実行環境](docs/oven-cli.md#project-environment)を変更できます。

## トークン使用量

`oven usage` は[ローカルの実行履歴](docs/oven-cli.md#oven-trace)をもとに、すべてのワークスペースのトークン使用量を集計します。
`week`、`month`、`year` を付けると、それぞれ直近 7 日間、30 日間、365 日間の使用量を確認できます。

## ソースからビルド

Rustup が[指定のツールチェーン](rust-toolchain.toml)を選択します。リポジトリのルートで CLI をビルドして起動します。

```bash
cargo xtask build --tui --release
./target/release/oven
```

[デスクトップ版](docs/desktop.md#desktop-prerequisites)のビルドには `cargo xtask build --desktop`、[CI チェック](docs/ci.md#run-locally)には `cargo xtask ci` を使います。

## 関連資料

[使い方ガイド](https://oven.paulden.site/ja/docs) · [CLI リファレンス](docs/oven-cli.md) · [`~/.oven/config.toml`](crates/oven-app/config.example.toml) · [サブエージェント](docs/subagents.md) · [PTC](docs/ptc-mode.md)
