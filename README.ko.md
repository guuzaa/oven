<div align="center">

<img src="./docs/logo/01-prompt.svg" alt="Oven" width="112" height="112" />

# Oven

[English](README.md) · [简体中文](README.zh-cn.md) · [日本語](README.ja.md) · **한국어**

<p align="center">
  <a href="https://github.com/guuzaa/oven/releases/latest"><img src="https://img.shields.io/github/v/release/guuzaa/oven?label=release&amp;color=2f6feb" alt="최신 릴리스" /></a>
  <a href="https://github.com/guuzaa/oven/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/guuzaa/oven/ci.yml?branch=master&amp;event=push&amp;label=CI" alt="CI 상태" /></a>
  <img src="https://img.shields.io/badge/platform-macOS%20%7C%20Windows-lightgrey" alt="macOS, Windows 지원" />
  <img src="https://img.shields.io/badge/built%20with-Rust%20%2B%20GPUI-dea584?logo=rust" alt="Rust와 GPUI로 개발" />
  <a href="LICENSE"><img src="https://img.shields.io/github/license/guuzaa/oven?color=green" alt="MIT 라이선스" /></a>
  <img src="https://img.shields.io/badge/status-preview-orange" alt="미리 보기 버전" />
</p>

**가볍게 설계하고, 처음부터 빠르게.**

Oven은 터미널과 데스크톱에서 쓰는 가벼운 오픈 소스 에이전트 하네스입니다.
코딩 에이전트에 작업을 맡기고, 실행 중인 명령을 살펴보며 파일별로 변경 사항을 검토할 수 있습니다.

</div>

> [!WARNING]
> Oven은 미리 보기 버전입니다. 아직 프로덕션 환경에서 사용하기에는 적합하지 않습니다.

## 설치

[Oven 데스크톱 앱](https://oven.paulden.site/ko/downloads#desktop)은 Apple Silicon Mac과 Windows x64/ARM64를 지원합니다.
앱에 포함된 CLI도 [데스크톱 앱과 함께 업데이트하세요](docs/permissions-preview.md#从旧版本升级).

CLI만 설치하려면 운영 체제에 맞는 명령을 실행하세요.

**macOS / Linux**

```bash
curl -fsSL https://oven.paulden.site/install | bash
```

**Windows (PowerShell)**

```powershell
irm https://oven.paulden.site/install | iex
```

## 시작하기

**데스크톱** — 프로젝트 폴더를 열고 **설정 → 모델 및 제공업체 → 제공업체 추가**를 선택하세요.
가운데 세션에서 작업을 요청하고 오른쪽 작업대에서 변경 사항을 검토하세요.

**터미널** — 터미널을 다시 열고 프로젝트 디렉터리로 이동하세요.
첫 번째 명령으로 [모델을 설정](docs/model-setup.md)하고 요청이 표시되면 API 키를 입력하세요. 두 번째 명령으로 세션을 시작하세요.

```bash
oven model add --activate
oven
```

먼저 “이 프로젝트의 진입점은 어디인가요? 테스트는 어떻게 실행하나요?”라고 물어보세요.
`/model`로 모델을 전환하고 `/permissions`로 현재 권한을 확인할 수 있습니다. 터미널에서 `oven -c`를 실행하면 세션을 이어갈 수 있습니다.

## 프로젝트 권한

Oven은 디렉터리마다 선택한 환경을 기억합니다. 어떤 환경에서든 파일 내용과 도구 출력이 모델 제공업체에 전송될 수 있습니다.

| 실행 환경 | 에이전트 권한 |
| --- | --- |
| 읽기 전용 | 프로젝트 파일을 읽을 수 있습니다. 쓰기, 명령 실행, 네트워크 도구 사용은 차단됩니다. |
| 샌드박스 | 프로젝트 파일을 편집할 수 있습니다. 명령은 네트워크와 분리된 프로젝트 복사본에서 실행됩니다. |
| 제한된 편집 | 프로젝트 파일을 편집할 수 있습니다. 이 컴퓨터에서 명령을 실행하려면 매번 승인이 필요합니다. |
| 네이티브 | 사용자 권한으로 명령을 실행하고 프로젝트 연동 기능을 사용할 수 있습니다. 신뢰하는 프로젝트에서만 선택하세요. |

호스트에서 실행되는 명령은 사용자의 파일, 자격 증명, 네트워크에 접근할 수 있습니다.
[플러그인](docs/plugins.md), MCP, [메모리](docs/memory.md)는 네이티브 환경에서만 활성화할 수 있습니다.
`oven environment set`으로 [프로젝트 실행 환경](docs/oven-cli.md#project-environment)을 변경할 수 있습니다.

## 토큰 사용량

`oven usage`는 [로컬 실행 기록](docs/oven-cli.md#oven-trace)을 바탕으로 모든 작업 공간의 토큰 사용량을 집계합니다.
`week`, `month`, `year`를 붙이면 각각 최근 7일, 30일, 365일의 사용량을 확인할 수 있습니다.

## 소스에서 빌드하기

Rustup이 [프로젝트에 지정된 툴체인](rust-toolchain.toml)을 선택합니다. 저장소 루트에서 CLI를 빌드하고 실행하세요.

```bash
cargo xtask build --tui --release
./target/release/oven
```

[데스크톱 앱](docs/desktop.md#desktop-prerequisites)은 `cargo xtask build --desktop`으로 빌드하고, [CI 검사](docs/ci.md#run-locally)는 `cargo xtask ci`로 실행하세요.

## 관련 문서

[사용 설명서](https://oven.paulden.site/ko/docs) · [CLI 참조](docs/oven-cli.md) · [`~/.oven/config.toml`](crates/oven-app/config.example.toml) · [하위 에이전트](docs/subagents.md) · [PTC](docs/ptc-mode.md)
