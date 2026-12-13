# Oven desktop preview

[oven-desktop](../crates/oven-desktop/) is a GPUI client for
Apple Silicon macOS and Windows x64. It shares the agent, provider settings,
session format and tools with the CLI. Both clients use Rust 1.100.1 and the root
`Cargo.lock`. Use `cargo test --workspace --locked` for all eight crates.
The default members keep GPUI out of CLI builds on other targets.

## Run locally

```sh
cargo run --locked -p oven-desktop
```

Choose **打开项目** and select a trusted project directory. Oven loads
`~/.oven/config.toml`, the project's `.oven.toml`, memory and configured
integrations. The sidebar reports the shell, Git and ripgrep found on PATH.
If prompted, enter a provider name and API key in **模型设置**. Saving updates
the user config on disk. The optional Base URL changes the destination for
provider requests. Use the model button below the draft to pick or type a
model ID.

Press Enter to send and Shift+Enter for a new line. The mode button cycles
through agent, plan and ask. In agent mode tools can run without confirmation.
When a request appears, use the arrow keys and Enter, click a response, or
type a free answer for questions. Esc closes a panel first and otherwise
cancels the active turn. The sidebar keeps live chats open across project
switches. Reopen a project to see saved sessions with matching working
directory metadata.

**文件变更** groups successful file_edit and file_write calls by path. It
shows the number of edits and added and removed lines for each file.
Expand a file to read edits in order. The list renders up to 48 lines per
chunk. Copy on the file header copies the full diff. Full writes show the
supplied contents as additions. Counts include every edit to the same line.
Changes made by shell commands and external editors are outside this view.
Interrupted streaming text stays visible until the window closes. Only
completed steps and the prompt are restored from the session file.
Older sessions without working directory metadata remain available via CLI.

## Build and test

```sh
cargo test --locked -p oven-desktop
cargo run --release --locked -p oven-desktop -- --check
cargo run --release --locked -p oven-desktop -- --window-check "/path/to/test project"
```

The tests run a local model fixture on loopback with a temporary home,
exercise a question and response, check streaming and cancellation, reject
a second process opening the same session, and restore saved messages.
The headless check switches modes without a model request. The window check
opens a real project and quits after three seconds. Use a clean project
for the window check since startup loads configuration and creates a trace.

On macOS run `crates/oven-desktop/package/macos.sh` from the repository root.
The default output is `target/release/Oven.app` and
`Oven-macOS.zip`. Open the bundle from Finder. Local builds use an ad hoc
signature. For distribution, set `OVEN_SIGN_IDENTITY` to the Developer ID
identity and `OVEN_NOTARY_PROFILE` to the notarytool keychain profile.

On Windows build with MSVC and the Windows SDK shader compiler on PATH.
Use Inno Setup 6 to produce a per-user installer with a Start menu shortcut.

```powershell
cargo build --release --locked -p oven-desktop
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" crates/oven-desktop/package/windows.iss
```

When setting `CARGO_TARGET_DIR`, pass the absolute release directory as
`/DBuildDir=...` to ISCC. For signed packaging sign the executable first,
then define `Signed` and supply the Inno Setup sign tool named `oven`.
CI builds development artifacts only. Distribution signing, notarization,
clean installation, upgrades, real provider calls and interactive input
method checks remain release gates.

## v0.1.8 prerequisites

The [probe](../scripts/desktop-smoke/src/main.rs) has its own workspace
and lockfile. Rust 1.94 and 1.97 failed with E0658 in gpui-macros 0.3.0
(`trim_prefix_suffix`) on macOS. The probe pins the [GPUI package
pair](https://gpui.rs/docs/reference/versioning/) to 0.3.0 and CI uses
Rust 1.100.1. After changing workspace package
versions, rerun the probe without `--locked` and commit its updated lockfile.

```sh
cargo run --locked --manifest-path scripts/desktop-smoke/Cargo.toml -- --check
cargo run --locked --manifest-path scripts/desktop-smoke/Cargo.toml
```

The first command links the desktop binary, opens an interactive workspace
without a persisted session, switches to Plan, checks watched state and
awaits shutdown. It sends no model request. The second opens a window and
displays the result. CI runs the first command in release mode. Native
rendering and input need separate checks on both systems.

- [macOS](https://gpui.rs/docs/platforms/macos/) needs Xcode and Metal.
  The probe uses font-kit and runtime shaders so it can build without
  the offline metallib compiler. Test startup on a clean machine.
- [Windows](https://gpui.rs/docs/platforms/windows/) needs MSVC and the
  Windows SDK with fxc.exe for release builds. Test on a Direct3D 11
  capable machine. Start with Windows x64 and Apple Silicon in CI.

## Attaching a window

1. Use `AppBuilder::open_interactive()` for provider setup. Open a saved
   conversation with `open_session`. Share one live App per session across
   windows. Opening a persisted session acquires a nonblocking OS lock
   on a sibling .lock file before reading history. The file remains after
   shutdown. The OS releases the lock when the writer closes. Both clients
   need the locking implementation for mutual exclusion.
2. Call `subscribe_bounded()` before reading `state()` and `pending_request()`.
   Drop any watch borrow before querying the runtime or awaiting work.
   Reconcile questions, approvals and loop limits by turn and request ID.
   Subscription and reads are separate operations. Refresh the pending
   request on changes and when `respond` returns false.
3. Each slow view can lag behind the shared 512-event ring. On `Lagged`,
   resubscribe, discard incomplete incremental output, refresh the current
   prompt and state, then rebuild from history when the turn settles.
   Missed deltas cannot be replayed. Keep `subscribe()` for consumers that
   continuously drain every event.
4. Esc cancels the active turn. Closing one view drops its subscriptions.
   When the final owner exits, await `App::shutdown()` before dropping Tokio.

## v0.2.0 acceptance checks

- Launch from Finder or Explorer, pick an explicit project root and verify
  shell and provider discovery without the launching terminal's environment.
- Implement [GPUI views](https://gpui.rs/docs/concepts/overview/) for the
  composer and virtualized transcript. Test Chinese IME composition, paste,
  selection, Markdown, long diffs and scrolling while streaming. Keyboard
  handling and prompt layout currently live in oven-tui.
- Test long questions and options, approvals, Esc during generation, closing
  a window mid-turn, reopening a pending prompt and resuming saved history.
  Check that a concurrent open reports a busy session and works after exit.
- Package and test a signed, notarized macOS app and a signed Windows
  installer on clean hosts. Keep desktop artifacts separate from CLI archives.
