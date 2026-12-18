# Oven desktop preview

[oven-desktop](../crates/oven-desktop/) is a GPUI client for
Apple Silicon macOS and Windows x64. It shares the agent, provider settings,
session format and tools with the CLI. Both clients use Rust 1.100.1 and the root
`Cargo.lock`. Use `cargo test --workspace --locked` for the full workspace.

For [JavaScript plugins](plugins.md), run `cargo run --locked -p oven-desktop` from the `plugin` checkout. The v0.2.0 downloads predate plugins. Enter `/plugins` in the composer to list plugins, then `/plugins inspect <id>` to review the source and capabilities before selecting **Approve and enable**. Use `/plugins reload` after edits and `/plugins disable <id>` to revoke approval.

The default members keep GPUI out of CLI builds on other targets.

## Install the desktop preview

Choose a [release](https://github.com/guuzaa/oven/releases) that includes
the desktop asset for your platform. The CLI archives and terminal install
scripts are separate.

| Platform | Asset | Installation |
| --- | --- | --- |
| macOS on Apple Silicon | `Oven-macOS.zip` | Extract the ZIP, move Oven.app to Applications and open it from Finder. |
| Windows x64 | `Oven-Windows-x64.exe` | Run the per-user installer and launch Oven from the Start menu. |

Preview builds may have an ad hoc macOS signature or an unsigned Windows
installer. The OS may block them. Use a trusted signed distribution or build
from source. Intel Macs, Windows ARM64 and Linux desktop builds are outside
the current preview targets.

**Upgrade.** Close Oven before replacing the app or running the new installer.
Back up the user folder `~/.oven` and project-local `.oven` directories first.
After upgrading, open the same project and check an existing conversation
and its attachments. Updates are manual.

**Uninstall.** Quit Oven, then remove Oven.app on macOS or use Installed
apps on Windows. Keep the user and project data for the CLI or a later
installation. Those directories can contain API keys and private history.

**Known limits.** One writer can open a saved conversation at a time.
Unsent drafts and partial responses survive only in the running window.
Windows, clean-machine installation, native IME behavior and real-provider
onboarding still need release acceptance.

## Run locally

```sh
cargo run --locked -p oven-desktop
```

Oven starts a new chat in the folder supplied on the command line or the
most recent available desktop project. When no project is selected, the
chat stays visible with typing, attachments and sending disabled. Use the
folder button above the draft or **Open project** (打开项目) to select a
trusted directory. Oven loads
`~/.oven/config.toml`, the project's `.oven.toml`, memory and configured
integrations.
If prompted, choose a provider and enter an API key. Review the model ID
and base URL before choosing **Save and use**. This activates the model
and updates the user configuration shared with the CLI. Use the model
button below the draft to switch later. If setup fails, correct the fields
and choose **Retry**. Oven scrolls to the first invalid field. Tab and
Shift+Tab keep the focused field in view. The form keeps your entries while
it stays open and clears the API key on success or when you leave the form.
The message draft stays in the chat.

If the model list request returns HTTP 401 or 403, Oven keeps the previous
configuration. Check the key and its permission to list models. Providers
that time out or lack a model list can still use a manually entered model.
Send a message to confirm the model can respond.

Open **Settings → Environment** to see the shell, Git, ripgrep and Cargo
paths visible to the desktop process. This checks executable files without
running them. On macOS, Oven adds standard system, Homebrew and user Cargo
directories to Finder's PATH. Windows uses PowerShell. Restart the app after
changing its launch environment. Missing optional tools do not block chat.

Below the input, **Context** shows the share of the model window used by
the latest response (input plus output). **Cache hit** is the share of input
tokens read from cache. Output tokens per second use the full model request
time, including retries and excluding tool execution. The rate updates when
a step finishes. Missing timing or window information appears as a dash.

Choose **Trace** in the top right of a chat to see its recorded runs.
The timeline shows turns, model requests and tool calls on a shared time
axis, including overlapping work. Use **Older** and **Newer** to switch runs,
**Reload** after a turn finishes, and Esc to return to the conversation.
The view reads retained traces for this session and omits message text and
tool output.

Choose **By model** to break each task down by model ID. **By task**
returns to the combined totals. The ↻ indicator shows the retry count and
total wait in milliseconds. Retry events have no separate billed usage,
so Oven does not assign a speculative charge to them.

Task numbers match the timeline rows. Each top-level turn starts a task.
Nested agent requests contribute their own model's input and output tokens
and estimated USD cost to the parent task. Estimates use the installed model
catalog at viewing time and standard input rates even for cached tokens.
Missing prices, incomplete usage reports or damaged traces show **Cost
unknown**. Token counts then reflect only recorded responses.
See the [desktop evaluation cases](../evals/desktop/README.md) for the
repeatable tasks and batch cost report.

## Project memory

Open **Settings → Project memory** to search the active project's notes
by ID, summary, content or source. Combine search with **All**, **Current**
or **Outdated**. The counter shows matches and the total number of notes.
Select a note to inspect its location
and source, edit the summary and text, then choose **Save** or press ⌘S
on macOS or Ctrl+S on Windows. **Mark as outdated** requires a second
click and keeps the file. **Cancel** discards the edit. Leaving the panel
retains the editor in that chat until you return or close the window.

Use **Import instructions** for project rules you endorse or **Import
reference** for historical material. Pick one UTF-8 file up to 256 KiB.
Review and edit the preview before saving. The summary is limited to
120 characters and the body to 4,000. Instructions become preferences and
references become facts. The saved source is project-relative for files
under the project and otherwise includes the full path. Review this before
sharing the project memory directory. Cancel leaves the source and store
untouched.

**Reload** scans `.oven/memory` again. Saving checks the note against
the version that opened in the editor. If it has changed, copy your edits,
cancel and reload. The editor only lists workspace notes. When the runtime
profile omits memory, the editor builds its own workspace index on the
first save. Editing a note leaves the runtime profile unchanged.

When an Agent chat is idle, **Summarize and extract notes** asks for
confirmation before calling the current model. This can incur costs.
Oven continues with a summary and retains the original session. During
compaction the model can suggest up to three verified facts, including
decisions, rationale and failed approaches. Extraction is optional.

When the model supplies project paths, Oven records up to eight tracked
files and the current HEAD commit. Opening the note compares those files
with that revision, including local edits. A difference prompts review.
It does not prove the note is wrong. The recorded revision is the baseline
at extraction time, not necessarily the commit that introduced the code.
Notes without references have no automatic comparison.

## Hand off to another model

Open a saved chat, wait for the turn to finish and choose **Hand off to new
chat** from its sidebar menu. Review the draft and select a model before
sending. The source conversation remains unchanged. The draft includes
the session ID, model, first and five most recent user requests or answers,
the last assistant reply, up to 30 changed file paths and the task checklist.
Long excerpts end with an ellipsis. Check for omitted constraints and add
any outstanding tests. The draft excludes tool output, reasoning, images
and unsent input.

## Desktop controls

**Settings → General** controls the mode for new chats, light, dark or
system appearance, message font size and how completed work steps and
intermediate replies appear. Oven saves these preferences and the interface
language in `~/.oven/config.toml`. On the first launch without a `[desktop]`
section it imports existing `desktop-settings.json` and `desktop-language`
preferences. The old files are no longer updated.

```toml
[desktop]
language = "zh-CN"   # zh-CN, en, ja, ko. Omit to use the system language.
appearance = "light" # light, dark, system
font_size = 15       # 12–22 px
expand_steps = false
all_replies = false
# mode = "ask"       # ask, plan, agent. Omit for the default mode.
```

Only the user config controls these preferences. A project's `.oven.toml`
cannot override them. Use **Settings → General → Language** to switch immediately.
Messages, tool output and backend diagnostics keep their original text.

Pick **Agent**, **Plan** or **Ask** in a new conversation or open the mode
menu beside the model. Use ↑/↓ and Enter to choose, or Esc to dismiss.
Agent and Plan can edit files and run commands. Ask can read the project
and requests confirmation for command execution.

| Action | macOS | Windows |
| --- | --- | --- |
| Open a folder | ⌘O | Ctrl+O |
| Open settings | ⌘, | Ctrl+, |
| Save in Settings → User configuration | ⌘S | Ctrl+S |
| New chat in the current project | ⌘N | Ctrl+N |
| Show or hide the sidebar | ⌘B | Ctrl+B |
| Find a project or chat | ⌘F | Ctrl+F |
| Send or open the selected search result | Enter | Enter |
| Insert a line break | Shift+Enter | Shift+Enter |
| Select all, copy, cut, paste | ⌘A, ⌘C, ⌘X, ⌘V | Ctrl+A, Ctrl+C, Ctrl+X, Ctrl+V |
| Undo a text edit | ⌘Z | Ctrl+Z |
| Redo a text edit | ⇧⌘Z | Ctrl+Y or Ctrl+Shift+Z |
| Move to the start or end of the current line | ⌘← / ⌘→ | Home / End |
| Move to the start or end of the draft | ⌘↑ / ⌘↓ | Ctrl+Home / Ctrl+End |
| Move by word | Option+← / → | Ctrl+← / → |
| Delete by word | Option+Backspace / Delete | Ctrl+Backspace / Delete |

Hold Shift while moving to extend a selection. Line shortcuts use explicit
line breaks. Word movement uses Unicode boundaries. In an input field,
double-click a word to select it or triple-click to select the line.
On macOS, ⌘Backspace deletes to the start of the line and ⌘Forward Delete
deletes to its end.

Undo restores the text and selection together. A paste or a confirmed IME
composition counts as one edit. Cancelling composition preserves redo.
Each field keeps up to 100 steps in memory, with a 2 MiB limit per undo
or redo stack. Sending a draft or switching to a new question resets the
corresponding field's history. API key fields disable copy, cut and history.

The **Projects** sidebar groups open and saved chats under their folders.
Click a folder to expand or collapse it. Several folders can stay open at
once. Click a chat to resume it, or hover over a folder and click the new
chat icon. Running chats and pending questions show their status beside
the title. Other chats show the time since their last activity.

Each folder starts with six chats, with pinned chats first. The selected
chat, running chats and chats awaiting a reply stay visible even if this
takes more than six rows. Choose **More** to see the next six. Searching
includes chats you haven't expanded with **More**.

Use the filter icon to search projects and conversation titles, including
collapsed folders. Type a query, use ↑/↓ to select a chat and press Enter
to open it. Enter defaults to the first match. Shift+F10 opens the selected
chat’s menu. In chat, project and message menus, use ↑/↓ or Tab to choose
an action, Enter to activate it and Esc to dismiss the menu. Esc in the
search field clears the filter and restores the expanded folders.

Use **+ Image**, drop PNG or JPEG files on the composer, or paste a
screenshot to attach up to four images. Click a thumbnail to enlarge it.
Follow-up prompts send the images still in context to the selected model.
For backup, keep the [attachment directory](image-input.md) with the JSONL file.

The folder-plus icon opens a directory picker. The desktop remembers up
to 12 recent projects in `~/.oven/desktop-projects.json`. If there is room,
the sidebar also lists up to six recent CLI projects. Switching between
live chats retains their drafts.

Choose **⋯ → Delete all project chats** beside a project to remove all its chats, branches,
drafts and chat attachments after confirmation. This includes saved chats
hidden by the filter. Project files and project memory stay in place.
Wait for active turns to finish and close other clients using these chats.

Right-click a message to copy it or a selected passage. In an input field,
right-click to paste, or select text to also see Cut and Copy. Once a turn
finishes, choose **Branch from here** below an assistant answer to start
a new chat ending with that answer. To revise your own input, choose
**Edit in a new branch** beside it, then **Create branch** to review the revised draft and
attachments before sending. The original chat stays in the sidebar. Branches share the project working directory,
so branching does not undo file changes.

Scroll up to read earlier messages and use the jump button to return to
the latest reply. Click a tool summary for details. The copy button
copies the original message. Code blocks show the language when supplied
and have their own copy button. Use Page Up and Page Down in the conversation
or file list. During a pending request these keys scroll the question.
Hold Shift to scroll the options independently.

While a turn is running, the line above the composer shows its activity.
When the agent writes a checklist, expand **Checklist** to see item status.
The count excludes cancelled items. Esc collapses the list. A pending
request takes its place until answered. If streaming events are lost,
Oven discards the incomplete output, resumes at the next model step and
refreshes from saved history when the turn settles.

When Oven asks a question, click a response,
use the arrow keys and Enter, or type a free answer. Approvals require
an explicit choice. Returning to a waiting chat brings its request back
into view. An unaccepted response keeps its draft until the request ID
changes. Holding Enter or Esc does not repeat submission or cancellation.
During composition the input method handles Esc. Clear an active search or
dismiss a menu or panel with Esc before cancelling the turn. Repeated presses
send only one cancellation for that turn.

Brief notices use one line in the header for four seconds. Errors take
priority. Scroll through a long error or copy its full text before dismissing it.

**Changes** (文件变更) groups file_edit and file_write calls by path.
Expand a file to read numbered attempts and failure messages in order, in
chunks of up to 48 lines. Only successful edits contribute to the line
counts and the copied diff. Files with only failed attempts have no copy
button. Full writes show the
supplied contents as additions. Counts include every edit to the same line.
Choose **Changes → Git diff** for a separate snapshot of tracked changes
under the project directory relative to HEAD. This includes staged and
unstaged work, shell commands and edits made outside Oven. Untracked files
are excluded. Git and an initial commit are required. Use **Reload** to
refresh and **Copy** for the entire patch. Git represents binary changes
with a notice. Non-UTF-8 text is displayed with replacement characters.
Interrupted streaming text stays visible until the window closes. Only
completed steps and the prompt are restored from the session file.
Older sessions without working directory metadata remain available via CLI.

## Settings

Open **Settings** in the sidebar or chat header. To change the language,
choose **General → Language**. On the settings home and General pages,
use ↑/↓ or Tab to move and Enter to select. Esc goes back one level. The close button dismisses the dialog
from any page.

You can change the language before opening a project. With a project open, expand a provider under
**Model settings** to switch models. The current provider appears first.
**Select a model** searches across providers and accepts a full model ID.

Choose **Add model** for a list of built-in providers and saved custom
providers. Built-in services offer their default model and endpoint when
available. Anthropic requires an OpenAI-compatible proxy. For a **Custom
provider**, enter a distinct name, choose Chat Completions or Responses,
and supply the API key, model ID and base URL. Optional context and output
limits apply to this model only. Esc returns to the provider list.

Under **User configuration**, edit the request timeout in seconds, retry
count and step limit per turn. The form loads when you first open this page.
Switching sections keeps your edits while the dialog stays open. Save to
apply these defaults to new chats.
Project overrides in `.oven.toml` still apply. The form preserves comments
and unrelated settings. If the same values changed on disk, use **Reload**
to discard the form edits and read the current file.

**Open config.toml** opens the shared user file with the system default
application. **Show in folder** reveals it in the file manager. Either
action creates the default template if the file is missing. This file can
contain API keys.

## Source layout

- `src/main.rs` starts GPUI and arranges shutdown.
- `src/runtime/` owns Tokio workers, project lookup and preference storage.
  Each worker publishes command results and the first update after an idle
  period immediately. During a burst it batches subsequent events until
  16 ms after the previous snapshot. Commands and shutdown can interrupt
  this wait.
- `src/model/` projects events and saved history into messages, file
  changes and requests without GPUI dependencies.
- `src/desktop/` manages focus, navigation, per-chat state and commands.
  Its `view/` modules render the sidebar, conversation, settings and diffs.
- `src/ui/` provides shared input, icons and theme primitives.
  Add Chinese, English, Japanese and Korean labels in `src/i18n.rs`.

## Build and test

```sh
cargo test --locked -p oven-desktop
cargo test --locked -p oven-desktop --features e2e --test window
```

The `runtime::tests::startup` integration test opens an isolated workspace,
switches modes and verifies a clean shutdown with no persisted session or
pending request. It runs as part of `cargo test` without a model request.

The loopback model test starts with an empty home. It exercises a failed
setup, a corrected provider URL, model selection, a question across two
chats, streaming, writer exclusion, restore, cancellation and a follow-up.
It verifies that a rejected replacement leaves the saved configuration and
working model intact. It also closes a worker during a streaming response, checks the cancelled
trace and reopens the saved session. The lag test overflows the bounded
event queue and checks resubscription and history recovery.

The [window tests](../crates/oven-desktop/tests/window.rs) use GPUI's
`HeadlessAppContext` and require no visible desktop. The opt-in `e2e` feature
enables `--headless-check` and the native `--window-check` driver. Both run
the same interaction checks. The headless driver advances GPUI timers and
frame callbacks while Tokio handles real disk and loopback I/O. It uses
Apple text shaping on macOS and GPUI's synthetic font metrics elsewhere.
Native font rendering, OS input and the GPU remain outside these tests.

Run either scenario alone by appending `headless_first_chat` or
`headless_project` to the second command above. Each uses a separate process
and temporary home. The first-chat test uses a local HTTP fixture. It rejects the first setup,
accepts the correction, advertises a second model and verifies the request
uses that model. The check requires an intermediate streamed fragment,
one message submission and a saved final reply. It uses dummy credentials.

For a native redraw benchmark, run the following from the repository root
with a visible desktop. On Windows add `.exe` to the binary path.

```sh
cargo build --release --locked -p oven-desktop --features e2e
python3 -B crates/oven-desktop/package/render_check.py target/release/oven-desktop
```

The script creates a temporary home and project. It requests 24 redraws
100 ms apart for each scene. The `draft` scene keeps a 500-line multilingual
draft in the input and checks that the caret stays visible at the end.
In `reading`, a reply grows by 20 paragraphs
per update while the viewport stays at message index 400 of 1,000. The
check then jumps to the end of the 500-paragraph reply for `chat`, appends
one paragraph per update for `stream`, and opens 1,000 workspace notes for
`notes`. Between these last two measurements, it scrolls up within the live
reply, appends 16 more paragraphs and checks that the reader stays on the
same page. The final `search` scene switches between the first and last of
5,000 matching chats. It verifies both the selection and the scroll position.
These chats exist only in the test window. Keep the window visible and avoid
mouse movement during the run.

Startup timings run from entry to Rust `main` to
the first GPUI paint and the first paint with an active project. They can
coincide when the session loads while the native window is being created.
The fixture supplies an explicit project and a saved UI language. Use
`--language en`, `--language ja` or `--language ko` to change the default
`zh-CN`. The message and note data stay the same across languages. The launch
breakdown separates setup, GPUI platform initialization, waiting for
preferences and setting bounds, and native window creation. Background
work overlaps these intervals. This includes font resolution and, on macOS,
Metal device discovery. The desktop loads recent projects and scans saved
chat titles during window creation. The project list can appear before the
titles finish loading.

Frame timings run from desktop render through the final GPUI paint callback,
excluding GPU presentation. The layout measurement includes view construction,
layout and prepaint up to the probe. Paint covers the remaining time through
the probe’s paint callback. Each phase has its own median. The mode command
timer starts when the fixture requests a new mode and ends when a frame
with that mode reaches the paint callback, including the worker round trip.
The notes opening timer starts when the fixture selects Project memory
and stops at the first paint after the scan succeeds. This includes loading
the 1,000 files, unlike the subsequent steady-state `notes` redraws.

For each incremental update, `stream` measures
the redraw, `stream-work` adds the time to apply the update to the chat, and
`stream-latency` includes the wait for the next frame. For all six scenes,
the median and p95 skip the first two frames. Total time includes every redraw.

To measure just the CPU cost of paginating a growing Markdown reply, run
the following test. It works without a visible window.

```sh
cargo test --locked --release -p oven-desktop measure_streaming_pages -- --ignored --nocapture
```

The test compares parsing the entire reply with updating the existing pages
after each character. It reports the mean per append for three starting sizes.
When a blank line separates the last two pages from earlier blocks, the
update can resume there. An edit to earlier text or a new reference definition
triggers a full parse. These timings exclude text layout, painting and display.

The initial project view (`intro`), mode menu (`mode-enter`) and settings
panel (`settings-enter`) run without forced redraws. Each sample window
includes the transition and two additional 100 ms checks to let it settle.
The script reports the first frame, median and total rendering time,
including incidental redraws. The first project frame can also be the
first window frame and include one-time setup. These measurements exclude
scene-only sprite updates.
macOS also reports peak RSS for the entire window check.
Pass multiple instrumented binaries to run them sequentially.

The standalone window check requires a directory and uses the minimum window size
of 780 × 580. It checks that long errors and notices leave room for answers,
expands a file with a failed edit between two successful edits, and tests
Esc with a search, an open panel and a running turn. It opens the project, changes mode
and waits for the worker update. It verifies that opening the mode menu leaves
the input in place and pressing ↑ on the first mode brings the last mode into view.
It then renders an in-memory conversation in the GPUI window,
checks the height of the single-line reasoning preview and expands a folded
group containing reasoning and a tool call. It verifies separate scrolling
for a long question and its answer choices. It switches between two chats,
simulates IME updates, cancellation and confirmation through GPUI, and
checks undo, redo and reverse selection after multiline paste. It supplies
paste text directly to leave the system clipboard untouched. It checks single submission
and explicit approval, and verifies the reading position during an update
to a 1,000-message conversation. It also opens a 5,760-line simulated patch
and displays the trace panel. At minimum width, it redraws the header
before clicking the chat, files and trace tabs to verify their positions
after GPUI caches the layout. It checks multilingual message wrapping,
keyboard navigation through each settings category and focus restoration
when the dialog closes. The setup check captures form
submissions locally, simulates a rejected key and a successful retry, and
checks focus, scrolling and draft retention. This sends no model request and
does not save the simulated chat. Use a clean directory since startup loads
project configuration, records it in recent projects and creates a trace.

On macOS run `crates/oven-desktop/package/macos.sh` from the repository root.
The default output is `target/release/Oven.app` and
`Oven-macOS.zip`. Open the bundle from Finder. Local builds use an ad hoc
signature. For distribution, set `OVEN_SIGN_IDENTITY` to the Developer ID
Application identity and `OVEN_NOTARY_PROFILE` to the notarytool keychain
profile. Run `crates/oven-desktop/package/macos.sh --distribution` to require
both. It builds a fresh bundle, signs, notarizes, staples and checks Gatekeeper
before replacing the local preview archive.

On Windows build with MSVC and the Windows SDK shader compiler on PATH.
Use Inno Setup 6 to produce a per-user installer with a Start menu shortcut.

```powershell
cargo build --release --locked -p oven-desktop
./crates/oven-desktop/package/windows.ps1
```

The script uses `CARGO_TARGET_DIR` or the workspace target directory.
For distribution, put the Windows SDK's `signtool.exe` on PATH, set
`OVEN_WINDOWS_THUMBPRINT` to the certificate thumbprint in the current
user's certificate store and pass `-Distribution`. It signs the executable,
installer and uninstaller and checks the executable and installer signatures,
timestamps and expected signer. Keep the private key in the signing environment.

[Desktop smoke](../.github/workflows/desktop-smoke.yml) runs Clippy on
Windows and tests `oven-desktop` and `oven-llm` on Windows x64 and macOS.
It also builds the release executable and runs the headless Cargo `window`
tests on both platforms. Pushes and pull requests build packages without
launching them. Manual Desktop smoke runs and Release CI additionally
launch the native packaged app.
Both workflows build the preview artifacts without the test driver. The
[package test](../crates/oven-desktop/tests/package/mod.rs) runs the same packaging
scripts in a temporary directory with the driver enabled. It exercises that
separate build, so the uploaded archive and installer contain no test driver.
Both workflows use the same [desktop setup](../.github/actions/desktop-setup/action.yml)
for the Rust toolchain, Cargo cache and Windows shader compiler.
Desktop smoke uses a separate cache and builds with optimization level 1
and LTO disabled to shorten test and executable builds. Release CI keeps
the workspace release profile, including ThinLTO.

[Release CI](../.github/workflows/release.yml) builds the desktop preview
packages on version tags. It uploads each package as a workflow artifact
even when package verification fails, for diagnosis. Once both desktop
packages pass verification and the CLI builds succeed, the GitHub release
includes `Oven-macOS.zip` (Apple Silicon) and `Oven-Windows-x64.exe` alongside
the CLI archives. CI uses an ad hoc macOS signature and an unsigned Windows
installer.

The [window fixture](../crates/oven-desktop/tests/common/mod.rs)
opens a temporary project whose name includes Chinese characters and a
space, checks that invalid TOML fails, and validates recent projects and
traces after exit. On macOS it extracts the archive, verifies its signature and launches the
bundle through Launch Services with a minimal PATH and a separate test home.
It checks the selected project and waits for the worker shutdown marker.
On hosted Windows runners it installs the package twice, checks each launch
and runs the uninstaller. The package checker seeds a format-2 session in
the temporary home. The app must reopen both Chinese messages, and the
original session must remain byte-for-byte intact after the checks, including
Windows uninstall. For a local macOS package check, run
`cargo test --release --locked -p oven-desktop --features e2e --test window -- --ignored packaged_window`.

Distribution signing, notarization,
clean installation, upgrades, real provider calls and interactive input
method checks remain release gates.

## Desktop prerequisites

Use the Rust version in [rust-toolchain.toml](../rust-toolchain.toml).
The desktop crate pins the GPUI packages in its [manifest](../crates/oven-desktop/Cargo.toml).

- [macOS](https://gpui.rs/docs/platforms/macos/) needs Xcode and Metal.
  The client uses font-kit and runtime shaders so it can build without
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
2. Call `subscribe_bounded()` before reading `state()`, which includes `pending_request`.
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
- Test Chinese IME composition, paste, selection, Markdown, long diffs and
  scrolling while streaming in the desktop composer and transcript.
- Test long questions and options, approvals, Esc during generation, closing
  a window mid-turn, reopening a pending prompt and resuming saved history.
  Check that a concurrent open reports a busy session and works after exit.
- Package and test a signed, notarized macOS app and a signed Windows
  installer on clean hosts. Keep desktop artifacts separate from CLI archives.
