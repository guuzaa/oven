# Rust CI

[Rust CI](../.github/workflows/ci.yml) checks pull requests against
`master`. The [planner](../.github/ci/plan.py) compares the PR merge commit
with its base. A move counts as a deletion and an addition.

| Change | Checks on a pull request |
| --- | --- |
| Root Markdown, `docs/`, `scripts/` or `web/` only | Planner tests |
| CLI, TUI or JavaScript fixtures | Linux CLI build, smoke, fixtures, default workspace tests and Clippy |
| Desktop crates | Linux desktop smoke |
| Desktop views, UI, GPUI tests or scenarios | Linux and Windows desktop smoke, Windows Clippy |
| Shared crates, runtime or plugins | Both Linux suites |
| Cargo manifests, lockfile, build scripts, toolchain, CI or unknown paths | Full matrix |

The planner combines scopes. Platform filenames and platform markers in
added or deleted Rust lines add Windows or macOS jobs to the affected suites.
Windows CLI checks cover x64 and ARM64. Windows desktop checks cover x64.
A missing base triggers the full matrix.

A separate quick job checks formatting for Rust builds and runs the
`oven-editor` unit tests for desktop changes. Clippy runs alongside tests.
The default workspace includes `oven-llm`. Running its tests separately
from desktop smoke avoids changing the dependency features between the
desktop tests and the render benchmark.

## Run locally

Run `cargo xtask ci` for the Rust checks on this host. It runs the checks
below in order and stops at the first failure. You can also pass one or
more names, for example `cargo xtask ci desktop bench`.

| Check | What it runs |
| --- | --- |
| `quick` | Workspace formatting and xtask unit tests |
| `editor` | Standalone editor tests |
| `clippy` | Clippy on all targets of the default workspace members |
| `tui` | Default workspace build, CLI help and version, local model and offline JavaScript fixtures, then default workspace tests |
| `desktop-clippy` | Desktop Clippy with warnings denied, included by default on Windows only |
| `desktop` | Desktop, editor, UI and icon tests |
| `bench` | Compile the render benchmark without opening a window |

The TUI checks need Python 3, loopback TCP and a PTY. Install the
[Desktop prerequisites](desktop.md#desktop-prerequisites) for Desktop checks.
Use `cargo xtask ci quick clippy tui` on a terminal-only machine.
The [package check](desktop.md#build-and-test) launches the packaged app
and runs only when requested with `cargo xtask ci package` on macOS or a
disposable GitHub-hosted Windows runner.

GitHub Actions selects these same checks for each job, sets up the build
environment and runs the [planner tests](#check-routing-locally) separately.

## Client end-to-end tests

The CLI and Desktop jobs run the [shared Rust scenarios](e2e.md) through
their regular Cargo tests. The quick job tests the Rust task runner.
Run `cargo xtask e2e markdown` to check the composer on both clients locally.

## Full coverage

A qualifying push to `master` or a manual Rust CI run checks the CLI on
Linux, macOS and both Windows architectures. It also runs [desktop
smoke](../.github/workflows/desktop-smoke.yml) on Linux, macOS and Windows
x64. The full matrix and PRs touching `crates/desktop/app/benches/` compile
the render benchmark. Run Desktop smoke manually for the optional
[packaged application check](desktop.md).
The Windows x64 package job verifies the published v0.4.4 installer against
its pinned SHA-256 before passing its path in `OVEN_PREVIOUS_INSTALLER`.
This exercises an upgrade from a client that can leave a session server
running. The test installs and uninstalls Oven on a disposable hosted runner.

The [setup action](../.github/actions/rust-ci/action.yml) uses the pinned
Rust toolchain, disables incremental builds and debug symbols, and keeps
debug assertions enabled. Only pushes to `master` save dependency caches.
Build family, task, OS and architecture separate the caches. When comparing
runs, check queue time, cache hits, compilation and test duration separately.
The first run after a toolchain change can start cold.

## Check routing locally

Run these commands at the repository root with Python 3.11 or later.
Use a merge base for a local branch. The planner reads committed changes.

```sh
python3 -B -m unittest discover -s .github/ci
BASE_SHA="$(git merge-base origin/master HEAD)" python3 .github/ci/plan.py
```
