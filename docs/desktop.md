# Oven desktop preview

[oven-desktop](../crates/desktop/app/) is a GPUI client for
Apple Silicon Macs and Windows x64 and ARM64. Ubuntu x64 builds are available
from source. It shares the agent, provider settings,
session format and tools with the CLI. Both clients use Rust 1.100.1 and the root
`Cargo.lock`. Use `cargo test --workspace --locked` for the full workspace.

Open **Settings → About Oven** to see the installed version and the first nine characters of the build commit when available. You can check for updates, visit the [website](https://oven.paulden.site) or open the [GitHub repository](https://github.com/guuzaa/oven) before opening a workspace.

Oven includes [JavaScript plugins](plugins.md). Enter `/plugins` in the composer to list plugins, then `/plugins inspect <id>` to review the source and capabilities before selecting **Approve and enable**. Use `/plugins reload` after edits and `/plugins disable <id>` to revoke approval.

The default members keep GPUI out of CLI builds on other targets.

## Workspaces, sessions and the workbench

Oven is a task console. Open a folder as a **workspace** in the left sidebar.
Select a **session** on the left. In the center, submit a task, queue more work,
answer questions or approve actions. The sidebar shows which sessions are
running or waiting. Expand a session to see its side chats. Collapse it to
see their count. Search includes side chats, and each page counts only
top-level sessions. Open the **workbench** on the right to follow subagents,
review the checklist, inspect changes or run a terminal alongside that session.

Before opening an unfamiliar project, review its resolved directory and choose
a **Project environment**. **Sandbox** runs commands in isolation. **Read Only**
prevents model writes, commands and network tools. Files you share may still
reach your model provider. **Native** requires a second confirmation. Only
choose it for trusted projects. Project integrations and commands can use your
OS account’s files, credentials and network. A command running as your user
can also change Oven settings. Existing policy restrictions still apply.

On Windows 10 and other systems without a command sandbox, choose **Limited**
to edit ordinary project files and review each agent command. Check the full
command, working directory, interpreter and timeout. Approving it allows that
one invocation to run as you, outside the sandbox, with access to files,
credentials and the network. You can decline and keep editing. Network tools
stay off. Ask, Plan and unattended tasks cannot request host execution.

In a saved Sandbox project, an idle conversation offers **Limited · Review
each command** and, when policy permits, **Trust project and run natively**.
Changing the environment never retries a command. Finish running tasks and
approvals first. Oven keeps Limited if the sandbox later becomes available.
Choose Sandbox again in project settings to restore isolated commands.

If you see **Files Only**, check **Settings → Limits & permissions → Default
permissions** and project restrictions. **Limited only** allows per-command
review in Limited. **Off** prevents these requests and **Include Sandbox
exceptions** also permits the manual two-step Sandbox review. These defaults
apply to new sessions.

Oven keeps your choice in your user profile for this exact directory. A
replacement directory or a link pointing at a new target needs its own choice.
Press Esc to cancel before opening the session. When the record cannot be read
or saved safely, you can open the project Read Only for this visit.

From the shield beside the model picker, choose **More permission settings →
Project environment**. The dialog opens over the current conversation. Press
Esc or choose **Cancel** to return to your draft. You can also open it from
**Settings → Limits & permissions → Project environment → Review or change**.
The settings page shows the current session's access, and the directory
review marks the saved choice. Change it or select **Forget choice** to
revoke that folder's authorization. Choosing a different environment reconnects
the current idle conversation and retains history, draft text, attachments
and unsaved configuration edits. Reopen other conversations to pick up the
new choice. After you forget it, Oven asks again on the next open.

The **Native** badge identifies a trusted directory. **Full Access** is a
separate temporary session grant. Choosing **Workspace** from the current
session's access menu limits that session only. It leaves the saved folder
choice intact. In Native Ask, each command needs approval. An approved command
can use your account's files, credentials and network. Ask blocks writes
through file tools. Changing Agent, PTC, Ask or Plan cannot grant project access.

Under **Limits & permissions**, **Use project choice** permits Native only
for a folder you explicitly trusted. An older `profile = "workspace"` in your
user settings does not assign trust. **Require sandbox at startup** saves
`sandbox = "on"` and keeps even trusted projects in Sandbox or Read Only
when they start. Turning it off does not override Read Only, a project's
stricter settings or a missing directory authorization. Save these defaults
before opening a new session. Windows PTC compatibility is a separate
account-wide choice.

In **Limits & permissions**, use Tab and Shift+Tab to move between fields and
controls. Focused controls scroll into view. Press Space or Enter to activate
a button. Enter in a numeric field saves the form.

When a workspace is collapsed, its folder shows the highest-priority session
status, in order of waiting for input, failed, unread and running. An orange
dot means a session needs input. A green dot means a reply is unread.
Expand the folder to see individual sessions. Unread sessions are visible even beyond
the first page. Select a background notification to open the session that
needs input or has finished.

During a reply, type a follow-up to switch **Stop** to **Send**.
Press Enter or click **Send** to queue your message. Press Esc to stop
the reply and keep your draft. In a side chat, Esc stops the side reply
and keeps the popup open. **Stop** returns when the composer is empty.
Queued messages appear below the reply with a moving clock. Text and
images wait in send order.
Use **×** beside a waiting message to return it to the composer for editing.
Read-only sessions can see waiting messages.

To add a waiting text message to the current reply, click the up arrow
beside its clock. **Send now** stops the current model request, keeps the
text already shown and continues the same task with your message. If a
tool is running or awaiting approval, the message follows its result.
You can withdraw the message until the task picks it up. If the reply
ends first, the message keeps its place in line. Images and commands
wait for their own turn.

Hover for half a second over a clipped session title, tab or file name to
scroll through it in place. The text pauses at the end and repeats while
the pointer stays over it. With reduced motion enabled, the full label
appears in a tooltip. Hover over a workspace folder icon or a document tab
icon to see its path.

Each input and response is a [logical page](desktop-markdown.md) made of ordered
blocks. Scroll through long answers in full. Hover over a marker along the
left edge of the transcript to preview that turn, or click it to jump to the
question. Thinking and tool steps can still be collapsed.

## Background operation and scheduled tasks

Desktop runs once per user profile. Closing its window or using **⌘ W**
(**Ctrl W** on Windows and Linux) hides Oven on macOS, sends it to the
system tray on Windows or minimizes it on Linux. On Windows, click the tray
icon to restore Oven or right-click it for commands. Minimize keeps Oven
on the taskbar, as does closing when the tray is unavailable.
The window keeps its drafts, unsaved files and terminals.
Restore it from the Dock, tray or taskbar, or run `oven desktop -C DIR` to
bring the same window forward and switch workspaces. You can open multiple
TUIs alongside Desktop. If a TUI started the server, Desktop registers with
that same server before opening its window. Quitting the last TUI leaves it
running even when Desktop has no workspace open. On macOS and Linux,
**⌘ Q** or **Ctrl Q** quits Desktop and leaves the server running.

On Windows, choose **Quit Oven** in the tray or app menu, or press **Ctrl Q**,
to quit Desktop and stop the idle server. Save edits and finish pending tasks
first. Oven remembers your first confirmation that schedules will pause until
you reopen Oven. Close the window to keep schedules running.

If another client is connected, a task is still running or a different
installation owns the server, Desktop can quit while the server stays up.
Close remaining clients and run `oven stop-server` from that
installation. If the CLI is missing from PATH, use `bin\oven.exe stop-server`
in the installation folder.

1. Open the workspace where the agent should work.
2. Select **Scheduled tasks** above **Workspaces** in the sidebar, then **New task**.
3. Enter a name and instructions. Choose **Daily** with a local time such as
   `09:00`, **Interval** with a positive number of minutes, or **Once** with
   a future local date and time in `YYYY-MM-DD HH:MM` format.
4. Choose **Save and enable**. Each run starts a new chat using the workspace's
   configured model and permissions. Model calls can incur charges.
5. Use **Open chat** to review the latest run, answer a question, approve a
   tool or stop a turn. You can also run a task immediately, pause or resume
   its schedule, edit it or delete it. Pausing only affects future runs.

The server stores schedules and their execution history in [`~/.oven/state.db`](storage.md).
Desktop shows the latest run. Deleting a schedule removes its run records.
Previous chats remain in the workspace history. One task can have only one
active run. If several occurrences pass during sleep or downtime, the server
runs the overdue task once and calculates its next time from there.
A run interrupted by a server crash is never replayed automatically.

The server starts when you launch Desktop or an interactive TUI. After a
reboot, open either client to resume scheduling. To stop the server, wait
for active tasks to finish, quit all clients and run `oven stop-server`.

## Desktop menus

On macOS, use the system menu bar. On Windows, select **Oven** in the
upper-left corner or press **F10**. Use ↑ and ↓ to move, Enter to choose
and Esc to go back. Menus follow the language selected in Settings.

- **File** opens workspaces, lists up to 12 recent workspaces and opens the current
  folder in Finder, File Explorer or a terminal.
- **Edit** acts on the focused field or selected text.
- **View** opens Skills and controls the sidebar, workbench, usage panel, appearance and full screen.
- **Session** switches models and modes, attaches files and stops generation.
  To rename a saved session, choose **Rename Session** here or right-click
  the session in the sidebar. A blank name restores the original title.
  Oven stores a custom title in the session’s `session_meta.title`
  field. Renaming preserves the messages and last activity time. A read-only
  session needs writer access before you can rename it. You can
  rename an inactive session from the sidebar if no other writer holds it.
- **Window** manages the application window. **Help** links to the guide,
  website, repository, release notes and issue tracker.

**Oven → Check for Updates** opens About Oven and checks [oven.paulden.site](https://oven.paulden.site/latest) for the latest stable version.

## Workbench

Use the panel icon in the session header, **View → Workbench**, or **⌘ Shift B**
(**Ctrl Shift B** on Windows and Linux). Drag the left divider to resize the
workbench. Narrow windows show it over the session. Maximize fills the area
beside the workspace sidebar. Click the exposed session area or hide the workbench
to return to the draft. Opening the model picker hides an overlapping workbench.
The workbench and sidebar use the same spring animation. Panels move
immediately when reduced motion is enabled or a question needs an answer.

Drag the right edge of the workspace sidebar to resize it. Double-click the
sidebar divider to restore automatic sizing or the workbench divider to
restore its default width of 400 pixels. Double-click either edge of the
session column to restore its default width of 800 pixels. Oven remembers
whether the sidebar and workbench were open and saves the widths you chose
for the sidebar, session and workbench. These defaults apply
on restart and to newly opened sessions. A narrow window can temporarily limit
the widths. Opening search or the model picker leaves the saved layout alone.
The welcome screen keeps the workspace sidebar visible until you open a workspace.

Each open session keeps its own workbench and tabs while it stays in memory.
On restart, an open workbench shows the tool launcher at normal size.
Files, browser pages and terminals stay closed until you open them again.

Questions and approvals leave the keyboard focused on the workbench while
you edit a file or use the terminal. To respond by keyboard, hide the workbench
with **⌘ Shift B** (**Ctrl Shift B** on Windows and Linux).

Select **+** for the launcher. Use ↑/↓ and Enter or press a letter while the
launcher has focus. Typing in the session, editor or terminal stays in that tool.
With the workbench focused, Ctrl+Tab and Ctrl+Shift+Tab cycle through open tabs.
When space is tight, inactive tools shrink to icons. Hover to see their names.
When a link or tool in the session opens a hidden workbench, closing that
tab hides the workbench again. Other tabs remain available when you reopen
it. If you opened the workbench first, closing the last tab returns to the
launcher.

| Key | Tool | What opens |
| --- | --- | --- |
| F | Files | Workspace folders and editable text files in separate tabs |
| D | Changes | Edits recorded in this session, with a separate **Git diff** tab |
| T | Terminal | An interactive shell in the workspace folder |
| R | Trace | Recorded runs and token usage for this session |
| K | Checklist | Live task status |
| B | Browser | An HTTP or HTTPS address, including a local dev server |
| A | Subagents | Delegated tasks, recent exchanges and follow-ups |

Select the subagent count in the session header to open **Subagents**.
The header also shows active and failed tasks. Select a retained task in
the conversation to open that subagent directly. Active and failed tasks
appear first. Collapse **Finished** to hide completed and cancelled tasks.
An expanded side chat has its own list.

Select a task to read its recent exchanges. Each subagent keeps its own
draft and reading position. Tab and Shift+Tab cycle through visible tasks.
With the follow-up field focused, Enter sends a question to that subagent.
Use **Queue** to wait for the current turn. **Stop** cancels the turn and
clears that subagent’s queue. **Interrupt and send** also starts your new
question. The main conversation and its draft stay in the center. Respond
to approvals there before sending a follow-up. When both conversations
need more space, Oven temporarily hides the workspace sidebar. Use the
sidebar button to return to the session list. Widening the window restores
the previous layout.

The live session keeps up to eight finished subagents and the latest eight
exchanges per subagent. Reloading from disk starts with an empty list.

Hover over a completed tool step and select its workbench icon to see a
recorded change, a file or the captured result. Opening output does not
rerun the command. The workspace shell is independent of agent commands.
Switching tabs or hiding the panel keeps the shell running. Closing its
tab ends the shell. The terminal supports common control keys, scrollback,
paste and copying the visible screen. It implements a subset of terminal
styling and input sequences.

In **Files**, use ↑/↓ to select an entry or Home/End to jump to the first
or last entry. Enter or → opens it. Use ← or Backspace to return to the
parent folder. Hover over a file tab to see its workspace-relative path.

On Windows and macOS, select **Open with…** beside a file in the list or
in the editor toolbar to choose an application for that file type. Save
pending edits first. The external application opens the copy on disk.

File attachments in a message or draft refer to paths. Select a text file
to edit it in the workspace or preview it read-only outside the workspace.
If the file moved, restore it to the displayed path and select **Retry**,
or replace the attachment when editing the message.

Select an image label to preview it. Use the wheel to zoom, drag to pan,
and press ← or → to switch images. Press 0 to reset the view or Esc to close.
Copying a mixed message and pasting it back into the same running Oven
instance preserves the image and file labels. When resending an edited
message, only the attachments left in the editor are submitted.

Oven opens regular UTF-8 text files up to 256 KiB and skips symbolic links.
The editor uses the file name or extension to highlight code as you type.
It recognizes C++, Zig, JSON, TOML and many other languages. Unrecognized
files stay in plain text.

New lines and pasted text follow the first line ending in the file (LF or
CRLF). A dot in the tab marks unsaved edits. Use **Save** or ⌘S / Ctrl+S.
Oven compares the file on disk with the opened version before replacing it.
On conflict, select **Copy edits** to copy the whole edited document, then
close and reopen the file to reconcile the changes. Closing a modified tab
asks before discarding edits. Press Esc to keep editing.

**Browser** uses a private native web view on macOS and Windows. On Linux
it opens the system browser. Enter a complete URL or a local address such
as `localhost:3000`. Bare addresses use HTTP. On macOS and Windows, open
**Settings → Integrations → Browser** to manage [agent access to the
workbench browser](desktop-browser.md). The Plugins page links there too.

Enabled plugins can add [command panels](plugins.md#desktop-workbench-panels)
to the same launcher.

## Token usage

Select **Usage** beside **Settings** at the bottom of the sidebar.
Even with the sidebar hidden, you can open the usage panel with
**⌘ Shift U** on macOS or **Ctrl Shift U** on Windows. No workspace needs to be open.

The panel opens with the last 7 days of [local token usage](../README.md#token-usage) across workspaces.
Use the arrow keys to select the last 7 days, 30 days, year (365 days), or all history. Models are
ranked by total tokens. The bar and percentage show each model’s share.
Hover over a shortened count (K, M, B, T, P, E) for the exact token count.
Press **R** to refresh the current range and **Esc** to return to the session.
Reopening the panel resets the range to the last 7 days.

## Install the desktop preview

Choose a [release](https://github.com/guuzaa/oven/releases) with the package
for your OS and CPU. Each package contains the matching `oven` CLI.
The [standalone CLI](../README.md#install) is still available separately
for terminal use on a wider range of platforms.

| Platform | Asset | Installation |
| --- | --- | --- |
| macOS on Apple Silicon | `Oven-macOS-arm64.zip` | Extract the ZIP and move Oven.app to Applications. |
| Windows x64 | `Oven-Windows-x64.exe` | Run the per-user installer and launch Oven from Start. |
| Windows ARM64 | `Oven-Windows-arm64.exe` | Choose the native ARM64 installer on Arm PCs. |

On macOS add the following line to `~/.zshrc` to use the bundled CLI.

```sh
export PATH="/Applications/Oven.app/Contents/Helpers:$PATH"
```

On Windows leave **Add the Oven CLI to my PATH** checked. The default CLI
location is `%LOCALAPPDATA%\Programs\Oven\bin\oven.exe`.
Reopen the terminal and run `oven --version`. From a workspace directory,
`oven desktop` opens the desktop app and `oven tui` opens the terminal session.
See [launch options](oven-cli.md#mode-selection) for custom installations.

On Linux, download the [standalone CLI](../README.md#install) or build
the desktop client from source. See [Desktop prerequisites](#desktop-prerequisites).

Preview builds may have an ad hoc macOS signature or an unsigned installer.
The OS may block them. Use a trusted signed distribution or build from source.

**Upgrade.** Open **Settings → About Oven** to choose how Oven gets updates.

- By default, select **Check for Updates** and then **Download update**.
  Oven asks whether to **Restart and update** once it verifies the download.
- Turn on **Automatically download updates** to check immediately, at startup
  and every six hours while Oven runs. Oven downloads compatible updates in
  the background and pauses automatic checks while an update is ready.
  Click the up-arrow icon at the bottom right of the workspace sidebar to
  review and confirm installation.

Both modes fetch packages from oven.paulden.site and verify the file size
and SHA-256 digest. You can leave Settings and return to About Oven to see
progress. Save your edits and let running tasks finish before confirming a
restart. If you cancel, the download stays in `~/.oven/cache/updates/<version>/`
across sessions. Use the sidebar icon or **Restart and update** in About Oven
to resume. After reopening Oven, this step needs a connection to
oven.paulden.site to confirm the release digest. Oven checks the file again
before launching the installer.

On Windows, exit other Oven terminals before updating. For a manual install,
quit Desktop with **Ctrl Q** first. Closing the window leaves Oven in the tray.
Setup verifies that the server belongs to either executable in the target
folder. On that same connection it can request an idle server to stop using
the current protocol or the 0.4.4 stop protocol (v4). Sessions require a
matching version. [Service management](oven-cli.md#service-status) can
work across versions. Setup waits
for the server to exit and checks both files before copying. A connected
Desktop or terminal, an open session or a running scheduled task blocks
shutdown. Finish active tasks, close all clients and retry. If the previous
server uses an incompatible protocol, run its own `oven stop-server` first. Check write
permissions and close any program holding a file open if Setup still cannot
replace it. A successful in-app update relaunches Desktop. After a manual
update, reopen Oven to resume schedules.

On startup, Oven removes installed and older packages in the background
and discards partial downloads older than 24 hours. If a file is in use,
Oven retries during startup and again on the next launch. A verified newer
download replaces the previous pending package.

On macOS, Oven needs write access to the
folder containing Oven.app. Linux source builds require a manual rebuild.
Back up the user folder `~/.oven` and workspace-local `.oven` directories first.
After upgrading, open the same workspace and check an existing session
and its attachments.

**If Desktop reports a protocol mismatch.** Check the service and client
versions in the startup window. Run `oven server-status` with a CLI from
the same build channel. Finish tasks and quit other clients before choosing
**Retry**. Desktop can replace an idle 0.4.3 or 0.4.4 service. If the
service cannot confirm shutdown, use its matching installation to stop
it. Cancel leaves the service running. Avoid deleting files in the runtime
directory or forcing a busy process to quit.

**Uninstall.** Quit Oven and run `oven stop-server`. On macOS remove Oven.app and its PATH line.
On Windows you can use **Quit Oven** to stop the idle server before
removing Oven from Installed apps.
Removing the desktop package also removes the bundled CLI. Keep the user
and workspace data for the standalone CLI or a later installation. Those directories can contain API keys and private history.

**Shared sessions.** Open a running session in the sidebar to
follow live output. The first client controls sending, cancellation and
approvals. When it leaves, the longest-connected reader takes control.
Switching sessions sends any commands you already submitted before leaving
the previous session. Unsent drafts and attachments stay local. The sidebar
continues to show running tasks and pending approvals. Completed terminal
sessions appear in workspace history even while the terminal remains open.
If a connection fails, select the cached session again to retry with your
draft intact. Browsing the sidebar does not hold a session open. Desktop submissions and scheduled runs continue
when you leave the chat. TUI-only work has a **60 second** reconnection
window after the last client leaves. An idle session closes immediately. See [sharing a session](oven-cli.md#sharing-an-interactive-session)
for environment inheritance and crash recovery.

**Known limits.**
Windows, clean-machine installation, native IME behavior and real-provider
onboarding still need release acceptance.

## Run locally

`cargo xtask build --desktop` builds just `oven-desktop`. To build both
clients and launch Desktop from the CLI, run

```sh
cargo xtask build
./target/debug/oven desktop
```

### First launch

Use the language menu in the upper-right corner of the welcome screen,
then select **Get started**. The remaining steps use your selected language.
You can change it later in **Settings → General → Language**.

1. Search for a provider by name. Switch between **Coding plan** and
   **Pay-as-you-go API** without losing the name you typed. Press Enter to
   choose the highlighted result. If there are no matches, select **Clear
   filters** or choose **Custom provider** explicitly. Enter your API key and review
   the model ID and endpoint. **Verify and save** sends a short test request
   to that endpoint, which may incur a small charge. On success Oven saves
   the provider in `~/.oven/config.toml`, shared with the CLI. If the request
   fails, you can correct the values and retry. **Skip** continues to the
   workspace picker without saving the form.
2. Select **Open workspace** (打开工作区), drop a folder or choose a recent
   workspace. Use **⌘O** on macOS or **Ctrl+O** on Windows and Linux.
   Choose a trusted folder where Oven can read and write files and run
   commands. Canceling the picker keeps this step open. After you skip the
   guide, you can still drop a single folder onto the welcome screen or
   reopen one of the three most recent workspaces. Use ↑/↓ or Tab to move
   between the folder button and recent workspaces, then press Enter.

A configured CLI user starts at workspace selection. An existing desktop
installation keeps its normal startup behavior. **Set up later** dismisses
the guide. Before opening a workspace you can return through **Settings →
Models & providers → Open setup guide**. Oven remembers the setup step in
`~/.oven/desktop-layout.toml`. Unsubmitted credentials are discarded on exit.

### Opening a workspace

By default, Desktop reopens at its previous window size and shows the
saved session that was selected when you quit. The terminal command
`oven --continue` can open a different session. If the selected session was empty
or has been deleted, Desktop starts a new session. A different folder supplied
on the command line opens a new session in that folder.

Turn off **Settings → General → Restore previous session**
to start a new session in the specified folder
or the most recent available desktop workspace. To switch workspaces in a new
session, use the folder button above the draft. Oven loads `~/.oven/config.toml`,
the workspace's `.oven.toml`, memory and configured integrations.

If you skipped setup, choose **Connect a model** in an empty session or write
your first message right away. When you press **Send**, Oven asks you to
choose a provider and keeps your draft. After setup, press **Send** again
to send the message.

Enter an API key if the provider requires one. Review the model ID
and base URL before choosing **Save and use**. This activates the model
and updates the user configuration shared with the CLI. Use the model
button below the draft to switch later. If setup fails, correct the fields
and choose **Retry**. Oven scrolls to the first invalid field. Tab and
Shift+Tab keep the focused field in view. The form keeps your entries while
it stays open and clears the API key on success or when you leave the form.

If the model list request returns HTTP 401 or 403, Oven keeps the previous
configuration and highlights the key field. Check the endpoint, key and
permission to list models. Providers
that time out or lack a model list can still use a manually entered model.
Send a message to confirm the model can respond.

On macOS, Oven adds standard system, Homebrew and user Cargo
directories to Finder's PATH. Windows uses PowerShell. Restart the app after
changing its launch environment. Missing optional tools do not prevent you from starting a session.

Below the input, **Context** shows the share of the model window used by
the latest response (input plus output). **Cache hit** is the share of input
tokens read from cache. Output tokens per second use the full model request
time, including retries and excluding tool execution. The rate updates when
a step finishes. Missing timing or window information appears as a dash.

Choose **Workbench → Trace** to see the recorded runs for a session.
The timeline shows turns, model requests and tool calls on a shared time
axis, including overlapping work. The strip above it divides wall time into
model, tool and other time. Hover a segment for exact durations. Narrow
workbenches place timing bars below each event. **Slowest** compares call
durations from a common zero. **Failures** includes rejected calls.

**Live turn** follows the current turn while it runs. Scroll up to pause
following. When multiple runs are available, use the menu next to the
start time. Runs are numbered from the oldest saved run in the session,
and the menu lists the newest first. One run can span multiple turns.
Press Escape to dismiss the menu without switching runs. When the turn
finishes, Trace automatically reads the saved session. **Reload** refreshes
the current view. Earlier turns start folded and keep their failure markers.
Use the chevrons to expand turns and nested subagent calls.

Select a row to inspect timing, model and available usage or error details.
Drag the handle above the inspector to adjust its height. The input, output
and raw event views reflect the data available for that event. The live
view keeps short tool summaries in memory. Skeleton traces omit tool
arguments and output, and quiet mode leaves no saved run.

Choose **Usage → By model** to group usage by model ID. **By turn**
returns to the turn totals. The ↻ indicator shows the retry count and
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

## Workspace memory

Open **Settings → Workspace memory** to search the active workspace's notes
by ID, summary, content or source. Combine search with **All**, **Current**
or **Outdated**. The counter shows matches and the total number of notes.
Select a note to inspect its location
and source, edit the summary and text, then choose **Save** or press ⌘S
on macOS or Ctrl+S on Windows. **Mark as outdated** requires a second
click and keeps the file. **Cancel** discards the edit. Leaving the panel
retains the editor in that session until you return or quit Desktop.

Use **Import instructions** for workspace rules you endorse or **Import
reference** for historical material. Pick one UTF-8 file up to 256 KiB.
Review and edit the preview before saving. The summary is limited to
120 characters and the body to 4,000. Instructions become preferences and
references become facts. The saved source is workspace-relative for files
under the workspace and otherwise includes the full path. Review this before
sharing the workspace memory directory. Cancel leaves the source and store
untouched.

**Reload** scans `.oven/memory` again. Saving checks the note against
the version that opened in the editor. If it has changed, copy your edits,
cancel and reload. The editor only lists workspace notes. When the runtime
profile omits memory, the editor builds its own workspace index on the
first save. Editing a note leaves the runtime profile unchanged.

When an Agent session is idle, **Summarize and extract notes** asks for
confirmation before calling the current model. This can incur costs.
Oven continues with a summary and retains the original session. During
compaction the model can suggest up to three verified facts, including
decisions, rationale and failed approaches. Extraction is optional.

When the model supplies workspace paths, Oven records up to eight tracked
files and the current HEAD commit. Opening the note compares those files
with that revision, including local edits. A difference prompts review.
It does not prove the note is wrong. The recorded revision is the baseline
at extraction time, not necessarily the commit that introduced the code.
Notes without references have no automatic comparison.

## Desktop controls

**Settings → General** controls the mode for new sessions, light, dark or
system appearance, message font size and how completed work steps and
intermediate replies appear. Oven saves these preferences, the interface
language and panel layout in `~/.oven/desktop-layout.toml`. The keys go at
the top level of the file.

```toml
language = "zh-CN"   # zh-CN, en, ja, ko. Omit to use the system language.
appearance = "light" # light, dark, system
font_size = 15       # 12–22 px
expand_steps = false
all_replies = false
restore_window = true
# mode = "ptc"       # agent or ptc where available. Omit for the default mode.
sidebar_open = true
# sidebar_width = 320.0 # Omit for automatic sizing.
workspace_open = false
workspace_width = 400.0
chat_width = 880.0
```

The existing preference keys remain valid. `sidebar_open` and `sidebar_width`
control the left sidebar. `workspace_open` and `workspace_width` control the right workbench,
and `chat_width` sets the width of the session. The recent workspace list
and pinned chats live in `~/.oven/state.db`.

On exit, Desktop saves `window_width` and `window_height` in logical pixels
and records the display identifier in `window_display` when available.
Oven centers the window on that display, fitting it within the available
work area at the current scale. If the display is disconnected, Oven uses
the primary display. The existing `restore_window` key
controls session restoration. When enabled, Oven records `last_project` and
`last_session` for a saved session. Turning it off clears both session keys on exit.

Missing settings use the defaults. A workspace's `.oven.toml` cannot override
desktop preferences.
Use **Settings → General → Language** to switch immediately.
Messages and tool output keep their original text. [Desktop error messages](desktop-errors.md)
follow the selected language, including messages already on screen. When technical
details are available, use **View error details** or **Copy full error** to inspect
the original diagnostic.

For long or multiline notifications, choose **View details** or press F6 while
the notification is visible. You can copy the full text and close it with Esc.
Custom F6 shortcuts take precedence. Plugin updates show a count followed by
one inspection command per plugin in the details.

Click the model name in the composer to search across providers. In a wide
composer, hover over a model or highlight it with ↑/↓ to preview its reasoning
options. In a narrow composer, click the arrow beside the model to open those
options in the same menu. With a model highlighted, → moves to its details
and ← returns to the list. Press Esc to close without changing anything.

Click a model or highlight it and press Enter to use its saved preference.
Choosing a reasoning level switches to that model and applies the level in
one step. **Default** clears the override. **Reasoning (unverified)** lists
generic options the provider may reject. **Set up provider** opens connection
settings for an unconfigured provider. For the current model, click the
reasoning level beside its name to adjust it directly.

Open the shield beside the model and choose **Mode** to pick **Agent** or
[**PTC**](ptc-mode.md) where available. **Access level** changes the current
session's scope. Under **More permission settings** you can change the approval
policy, review the project environment and check access details in the chat.
**Temporary grants** appears when there are grants to review or revoke.
Use ↑/↓ and Enter to choose, or Esc to dismiss.
To start new chats in PTC, choose **Settings → General → Default mode → PTC**.
The mode menu shows the isolation used by the current session. On supported
macOS and Linux systems, PTC runs JavaScript with operating-system isolation.
If that isolation fails, Oven stops the worker. On Windows, PTC is off by
default, even when the MXC command sandbox works.

Under **Settings → Limits & permissions → PTC isolation**, **Auto** keeps
the platform default. **Require OS isolation** disables Windows compatibility.
On Windows, **Review compatibility…** opens a separate warning. Choose
**Allow compatibility** only if you accept running model-generated JavaScript
in a separate QuickJS process without OS isolation. A QuickJS vulnerability
could expose files, credentials and the network with your user privileges.
This permission covers **all projects on this user account**. Native,
Full Access, MXC settings and selecting a default mode cannot grant it.

PTC changes save immediately. Choose **Revoke compatibility** to withdraw
consent. A process worker checks consent again before each host batch. Reopen
the project to refresh its tool list after changing the setting. The current
session's displayed capability can differ from the saved preference.
If a saved PTC default is unavailable, Oven uses the session default and retains
the saved preference for workspaces where PTC is available.
If only Agent appears after upgrading on a supported system, a previous
session server may still be running. Finish active tasks, quit Desktop and
all TUIs, run `oven stop-server`, then reopen the updated Desktop. The
server also omits PTC when the mode or tool is disabled in configuration or
when no supported workspace read tools are available.
Plan and Ask are secondary settings and stay out of the mode menus,
including the default mode picker in Settings.
Use `/plan on` to track a checklist and `/ask on` to hide write and external
tools and require command approval. Switching modes keeps both settings.
Use `/plan off` and `/ask off` to clear them separately. Existing `plan` and
`ask` preferences enable their respective settings with the default profile.

### Keyboard shortcuts

Go to **Settings → Shortcuts** to search for an action or press a
key combination to find its current assignments. Select a key to replace it,
use **+** to add an alternative, or remove a key with **×**. Check the
preview and save. When two actions conflict, you can replace the other
assignment or swap compatible keys. Esc cancels recording.

Desktop shortcuts update immediately. Choose **TUI** to edit terminal
shortcuts and run `/reload-keys` in an existing TUI session. Oven creates
`~/.oven/keybindings.toml` on the first change. Resetting one client keeps
the other client's overrides. See the [shortcut reference](keybindings.md)
for the complete inventory and file format.

The following table lists defaults.

| Action | macOS | Windows |
| --- | --- | --- |
| Open a folder | ⌘O | Ctrl+O |
| Reveal workspace in Finder or File Explorer | ⇧⌘R | Ctrl+Shift+R |
| Select a model | ⌘L | Ctrl+L |
| Attach files | ⇧⌘I | Ctrl+Shift+I |
| Show or hide the workbench | ⇧⌘B | Ctrl+Shift+B |
| Toggle full screen | ⌃⌘F | F11 |
| Open help | ⇧⌘/ | F1 |
| Open settings | ⌘, | Ctrl+, |
| Save in Settings → Limits & permissions | ⌘S | Ctrl+S |
| New session in the current workspace | ⌘N | Ctrl+N |
| Show or hide the workspace sidebar when no draft text is selected | ⌘B | Ctrl+B |
| Bold, italicize or mark selected draft text as inline code | ⌘B, ⌘I, ⌘E | Ctrl+B, Ctrl+I, Ctrl+E |
| Strike through selected rich text | ⇧⌘X | Ctrl+Shift+X |
| Toggle numbered, bulleted or task lists in rich text | ⇧⌘7, ⇧⌘8, ⇧⌘9 | Ctrl+Shift+7, Ctrl+Shift+8, Ctrl+Shift+9 |
| Indent or outdent a list item and its children | Tab, Shift+Tab | Tab, Shift+Tab |
| Find a workspace or session | ⌘F | Ctrl+F |
| Send a compact draft or open the selected search result | Enter | Enter |
| Send an expanded draft | ⌘Enter | Ctrl+Enter |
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

Open **Skills** above **Workspaces** in the sidebar or choose **View → Skills**.
The [Skills page](skill-market.md) lists installed skills and offers **Open
marketplace** and **Create skill**. The workspace sidebar stays available.
Use the back arrow or Esc to go back one level. From the installed list this
returns to your conversation with its draft intact.

The **Workspaces** sidebar groups open and saved sessions under their folders.
Click a folder to expand or collapse it. Several folders can stay open at
once. Click a session to resume it, or hover over a folder and click the new
session icon. Running sessions and pending questions show their status beside
the title. Other sessions show the time since their last activity.

You can switch chats or workspaces while an answer is streaming and start
another task. Each chat keeps its draft, queued messages and tool approvals.
Return to the chat that requested approval to respond. **Stop** applies to
the selected chat. Switching away leaves its running tasks and permissions
in place. Once a background chat and its subagents finish, another connected
client can take control.

Each folder starts with six sessions, with pinned sessions first. The selected
session, running sessions and sessions awaiting a reply stay visible even if this
takes more than six rows. Choose **More** to see the next six. Collapsing and
reopening a folder in the same window keeps the number of rows you loaded.

Pin a blank session to keep it when switching sessions. Until its first
save, the pin lasts only in the current window. After Oven saves the first
turn, the pin survives restarts even if the turn finished in the background.
You can delete a completed background session directly from the sidebar once
other clients have released it.

Use the search icon to browse sessions across all folders, including collapsed
folders and sessions beyond the sidebar's current page. **All** matches workspace
names, session titles and quick actions. Combine a workspace name and words
from a title, such as `tiny-cli JSON`, in either order. Choose **Session** to
match titles only. Tab and Shift+Tab cycle through the search scopes and
keep the query. **Clear search** removes the query within the current scope.
After renaming a result, you can continue typing in the search field.
Typing a query highlights the first match. Use ↑/↓ to change the selection
and press Enter to open it. If the selected session disappears, select
another result before pressing Enter. Shift+F10 opens the selected
session’s menu. In session, workspace and message menus, use ↑/↓ or Tab to choose
an action, Enter to activate it and Esc to dismiss the menu. Esc in the
search field clears the filter and restores the workspace list's previous
scroll position. If search opened a hidden sidebar, it hides again when
you leave search.

### Compose a message

Type `/` in the main composer and choose a command with the mouse or arrow
keys. Enter opens the matching desktop control for `/model`, `/mode`,
`/permissions`, `/agents`, `/trace` and `/plugins`. Tab completes the text
so you can add an argument, for example `/plugins inspect review`. Escape
dismisses the suggestions. Commands with a goal or a file show an argument
hint. Removing the command with **×** keeps what you typed after it.

Use [`/watch change build.log` or `/watch after 10m`](watch.md) to get a
one-time notification while continuing the conversation. The rows above the
composer show active watches and [plugin progress](plugins.md#composer-progress).
For `/loop`, the row shows the round number and two stages, **Implement** and
**Review**. A filled dot marks the current stage, a check marks a completed
stage and an empty circle marks the next stage. A retry starts a new round
at **Implement**. With reduced motion enabled, the current dot stays still.

Select draft text to open the formatting toolbar near the selection.
Open **H** to choose **Heading 1**, **Heading 2**, **Heading 3** or
**Body text**. The button shows the current heading level. The toolbar
also offers bold, italics, strikethrough, inline code, fenced code blocks,
block quotes and lists. Switching between
bulleted, numbered and task lists replaces the existing markers. Use the
same list format again to remove it. Click a task checkbox to toggle the
corresponding Markdown marker. Undo, redo and copy preserve the source.

Start a line with `# `, `## ` or `### ` for three distinct heading sizes.
Rich text hides heading prefixes and paired emphasis, strikethrough and
inline code markers. Code uses a fixed-width font. Add a language name
after the opening fence for syntax highlighting. Choose **MD** in the
expanded editor to edit the source with all markers visible. Choose it
again to return to rich text. Both views send the same Markdown source.

Select part of a bold, italic or struck-through phrase and toggle that
format to remove it from just the selection. For example, in
`一二**三四五六**`, select 五六 and toggle bold to get `一二**三四**五六`.
The selection stays on 五六. Undo restores the formatting in one step.

Use **Expand editor** in the upper right to float the draft over the
session up to its header. The editor and the Git and token usage bar
use solid white backgrounds in light mode and the current page color in dark mode.
The editor keeps its width and bottom edge, with the formatting toolbar
visible above the text. The sidebar and workbench stay in place. Expanding
and collapsing respect the system setting for reduced motion.

In rich text, type `[]`, `[ ]` or `【】` at the start of a line followed by
a space to start a task. A space after `1。` starts a numbered list and
a space after `》` starts a quote. Undo restores the typed prefix.
Backspace at the start of the content removes one level of formatting.
Use Tab and Shift+Tab to move a list item with its children. File and
command completion take priority when their menus are open. In the expanded
editor, the menus for `@` and a leading `/` follow the caret. They open
above the line when there is too little room below it.

In the expanded rich text editor, type three backticks, optionally followed
by a language name, and press Enter to insert a matching closing fence.
The caret moves inside the block. In **MD** source mode these shortcuts
stay off and Enter inserts a plain line break.

In expanded rich text, Enter continues a list or quote, increments
numbered items and starts new tasks unchecked. Press Enter on an empty
item to exit, or Shift+Enter for a plain line break. Both `>quote` and
`> quote` work. Rich text styles lines with an explicit quote marker.
Leave a blank line before a new paragraph to end the quote in other
Markdown renderers. Send with **⌘Enter** on macOS or **Ctrl+Enter** on
Windows and Linux. **Esc** returns to the compact draft. Both views share
the selection, attachments and undo history.

Select text in an answer and choose **Quote** to insert it at the draft
caret and focus the composer. The session stays in place so you can
quote more passages and type between them before sending. Each quote
includes the full selection, even when its preview is short.

Quotes, files, images and long pastes appear in the text. Move across one
with the arrow keys, select and cut it, or remove it with ×, Backspace or
Delete. Undo restores the item. A blue highlight marks each quoted range
while it is in the draft. Quoting the same range again reuses its item.
Identical words at different positions are separate quotes. Click a quote
to jump to its source in the transcript. If the original is unavailable,
the saved excerpt opens instead. Click a paste to read it.
In the compact draft, pastes exceeding six lines or 4,096 characters occupy
one item. Expand the editor before pasting to edit long text directly.
To edit a long paste, click it and choose **Expand to edit**. This puts
the text back into the draft and opens the expanded editor. Undo restores
the item. Sending a collapsed paste includes its full text.

Use the paperclip, drop files onto the composer or paste copied files or
screenshots with **⌘V** on macOS or **Ctrl+V** on Windows and Linux. Click
a thumbnail to enlarge it and press Esc to close the preview. Up to four
PNG or JPEG images can travel with a message. When images appear between
words or you attach multiple images, the prompt uses numbered markers in
the same order as the attachments. A single image at the end keeps the
original caption. Removing an image leaves its source file intact.
The model picker shows image support when the runtime knows it. If you add
an image to a draft with a text-only model selected, Oven keeps the draft
and disables sending until you remove the image or switch models.
Follow-up prompts send the images still in context to the selected model.
For backup, keep the [attachment directory](image-input.md) with the JSONL file.

Other files add a path reference to the message. Choosing a file from
`@` completions also inserts a path, including for an image. The agent can
use tools to read the file if it has access. Files inside the workspace use
relative paths. For files outside the workspace, the full path goes into
the message and session history. Hover over a file to check its path.

The folder-plus icon opens a directory picker. The desktop remembers up
to 12 recent workspaces in `~/.oven/state.db`. If there is room,
the sidebar also lists up to six recent CLI workspaces. The sidebar and search
results order workspaces by the most recent session modification, newest first.
Workspaces without sessions appear last. Full paths break ties. Opening or
restoring a session leaves this order unchanged.

Switching between live sessions retains their drafts. When a new session or a renamed session has the
same title as another session in the workspace, Oven appends the first available
number, for example `Review(1)` or `Review(2)`.

If a saved draft cannot be read, Oven leaves it intact. New edits stay in
memory when you switch sessions. Before closing the app, copy your edits
and keep the original attachments. To load the saved draft, clear the
composer and choose **Retry**. Editing during a retry cancels the restore.
Autosave resumes after a successful read or when a new conversation gets
its own saved session.

Choose **⋯ → Delete all workspace sessions** beside a workspace to remove all its sessions, branches,
drafts and session attachments after confirmation. This includes saved sessions
hidden by the filter. Workspace files and workspace memory stay in place.
Wait for active turns to finish and close other clients writing to these sessions.
Switch back to any read-only sessions before retrying. If another writer blocks
deletion, your drafts and attachments remain available.

In a reply, double-click a word or triple-click a line. Keep the button down
and drag to extend the selection by whole words or lines. Shift-click to
extend it to another point in the same reply, including across paragraphs,
code blocks and table cells. After clicking text, press **⌘A** on macOS or
**Ctrl+A** on Windows and Linux to select the whole reply. Press **Esc** to
clear the selection. Copied table cells are separated by tabs.

Right-click a message to copy it or a selected passage. Copying a selection
in the session or a diff clears the highlight and briefly shows **Copied**.
In an editable field, copying keeps the selection. Right-click to paste,
or select text to also see Cut and Copy. Choose
**Branch from here** below a saved answer to start a new session ending with
that answer, even while a later response is streaming.

To revise your own input, wait for the response to finish, choose **Edit and resend**
beside the message, and edit it in the session input. Choose **Resend** or press
Enter to replace the message in the same session and remove all later messages.
Choose **Cancel edit** or press Esc to cancel. Both actions restore any draft and
attachments you had in the input. The revised prompt keeps its original
images. If the first model request fails, Oven restores the original session.
If a later request fails after tools have run, the session keeps those
completed steps. Editing or branching does not undo changes to workspace files.

A message fades in once when you send it. With reduced motion enabled it
appears immediately. The conversation briefly shows your newest message,
then follows the end of the reply as it grows. Waiting messages use up to
30% of the visible conversation when the reply fills the rest. If some
messages extend below the composer, click the message count to see them.
Scrolling manually pauses this automatic return to the reply.

Scroll up to read earlier messages. Once you scroll a few lines away from
the bottom, **Jump to latest** appears above the composer. It disappears
as you approach the latest reply. Scroll or move the pointer to the right
edge to reveal the scrollbar. Hover over the scrollbar to widen the thumb and reveal
the track. Mouse wheel steps and track clicks scroll smoothly. Drag
the thumb to take over immediately. Trackpad gestures follow your fingers.
With reduced motion enabled, wheel steps and track clicks take effect
immediately. Reaching the bottom of the transcript resumes following new
replies. The transcript, compact and expanded drafts, questions, and
answer choices scroll independently.

Completed steps show the elapsed time when available. Expand the summary
to see individual tool results, including failed attempts and their reasons.
Collapsed steps keep a short preview of each answer or skipped question.
Click a preview to see the full exchange.
The copy button copies the original message. Code blocks show the language
when supplied and have their own copy button. Use Page Up and Page Down in the session
or file list. During a pending request these keys scroll the question.
Hold Shift to scroll the options independently.

### Read and export answers

Hover over your message or a completed answer to see its time. Messages
less than 24 hours old show their age. Older messages from the current
week (starting Monday in your local time zone) show the weekday and time.
Earlier messages show the date and time. Hover over the time for the full
timestamp, including seconds.

Hover over a completed answer for actions such as **Copy** and **Fork**.
The **⋯** menu offers additional
actions such as **Export Markdown**. Right-click for the full menu.

Long answers stay open. For a quick look at an earlier answer, hover over
its turn marker on the left. The preview shows up to three lines with
Markdown formatting. Older turns can show a saved excerpt until you open
them. Hovering leaves your selection and reading position in place.

**Export Markdown** saves the full original answer to a new file, including
code fences and image references. It skips tool output and thinking.

Click an explicit Markdown link such as `[Notes](docs/notes.md)` or
`[Entry point](src/main.rs)` to open a file in the workbench editor.
Plain text and inline code such as `std.mem` stay unlinked even when the
path exists. Workspace boundaries, size limits and text file checks apply.

Markdown images can refer to a PNG or JPEG inside the workspace or to
`asset:<digest>` for an image attached to the current session. Click an image
to enlarge it. In a table, select the image icon and **View** to open the
picture in that cell. Use ← and → or the preview arrows to cycle through the
same row, including multiple pictures in one cell. Press 0 to reset zoom or
Esc to close. Table images load on demand. HTTP and HTTPS images require
explicit confirmation for each download, skip redirects and are blocked by
guarded permission profiles.

Successful MCP tools can return PNG and JPEG images. **View** on a tool
result opens the attachments even when the answer does not embed them.
The model receives text with references to those attachments.

Completed replies with local HTML links also offer **Preview** and **Source**.
Preview opens a restricted [offline report](visual-results/README.md) in the
workbench on macOS and Windows. Supported reports use plain HTML, embedded
CSS and native controls. They cannot run scripts, load remote resources or
use the agent's Browser controls. Linux and unsupported reports retain access
to source and any accompanying images. An ordinary link still opens the
editor. Save edits before previewing the current file from disk.

While a turn is running, the line above the composer shows its activity.
When the agent writes a checklist, expand **Checklist** to see item status.
The count excludes cancelled items. Esc collapses the list. A pending
request takes its place until answered. If streaming events are lost,
Oven discards the incomplete output, resumes at the next model step and
refreshes from saved history when the turn settles.

When Oven asks a question, click a choice or use ↑ and ↓ to select it.
Press Enter or choose **Reply** to confirm. Typing clears the selection.
Choosing an option replaces typed text, which you can restore with Undo.
Use Shift+Enter for a new line. To skip a question, click **Skip** or
press Tab from the answer field, then Enter. Esc returns to the field.

The counter appears at 3,600 characters. If your answer exceeds 4,000
Unicode code points after trimming surrounding whitespace, Oven keeps
the draft and waits for you to shorten it. This limit applies only to
answers to questions. Use the copy and expand buttons in the question
header to read longer prompts. In a side chat, expand the chat itself.

Approvals require an explicit choice. While a command awaits approval, its tool row shows
**Awaiting approval**. A declined command shows **Rejected**. Expand the
row to read the original reason. Returning to a waiting session brings its request back
into view. An unaccepted response keeps its draft until the request ID
changes. Holding Enter or Esc does not repeat submission or cancellation.
During composition the input method handles Esc. Clear an active search or
dismiss a menu or panel with Esc before cancelling the turn. Repeated presses
send only one cancellation for that turn.

If you stop a streaming reply, the partial text stays visible in the open
session with a **Stopped** label. Oven returns messages it successfully
withdraws to the composer in order, separated by blank lines. Attachments
and any new draft stay in place. Messages already delivered remain in the
conversation. Use **Edit and resend** below the latest stopped reply to review
the original editable prompt. Confirm to resend it or press Esc to return
to your draft. Stopping a reply does not undo tools that already ran.

Brief notices use one line in the header for four seconds. Errors take
priority. You can view or copy the details without dismissing the error. In the
file editor, **Copy edits** copies your unsaved text. Use **Reload** to
read changes made on disk, for example by a terminal command. Reload is
available when the file has no unsaved edits.

In a Git workspace, **Workspace changes this turn** compares files on disk
before and after the turn. Choose **View changes** or a file in the reply
to open that turn's saved results. The list includes shell writes, untracked
files that Git exposes, and commits made during the turn. Existing local
edits count only if they change again. A file restored to its original
contents disappears from the list. A rename appears as a deletion and an
addition. Concurrent edits by other processes can also appear.

Oven saves a preview only when the changed lines are covered by successful
tool inputs. Other files can have counts without a preview. Expanding a
visible reply loads its file list. Opening the changes panel loads the saved
previews. Binary files have no line counts. A notice indicates incomplete
scans.

If a follow-up or subagent notice arrives during a turn, the final reply
groups file edits from the whole turn. Intermediate replies keep their
other results.

For a modified file, **Undo** requires a unique match for each replacement.
Reversing all edits must restore the entire starting file. This also works
for partial-line edits without a saved preview. Oven checks both the file
on disk and the proposed draft against a saved fingerprint. If either has
changed, Oven skips the undo. You decide whether to save a verified draft.

Older turns, non-Git projects and turns without a baseline fall back to
**Tool edits**.
See [turn changes](turn-changes.md) for the capture limits.

Opening **Changes** (文件变更) directly shows the session's **Tool edits**.
This view groups file_edit and file_write calls by path.
Expand a file to read numbered attempts and failure messages in order, in
chunks of up to 48 lines. Only successful edits contribute to the line
counts and the copied diff. Files with only failed attempts have no copy
button. Unchanged lines in a replacement appear once as context in the
inline view and align across both columns in the side-by-side view.
These lines do not count as additions or removals. Full writes show the
supplied contents as additions. Counts include every edit to the same line.
Choose **Changes → Git diff** for a separate snapshot of tracked changes
under the workspace directory relative to HEAD. This includes staged and
unstaged work, shell commands and edits made outside Oven. Untracked files
are excluded. Git and an initial commit are required. Returning to the
Git diff tab refreshes the snapshot. Use **Reload** while the tab is open
and **Copy** for the entire patch. Git represents binary changes
with a notice. Non-UTF-8 text is displayed with replacement characters.

Use the **Inline** and **Side by side** buttons in either toolbar. The
choice applies to both views in the current session. Inline shows removals
above additions. Side by side puts the old text on the left and new text
on the right. Wrapped lines scroll together. Stripes mark spaces with no
matching text, and stronger shading marks changed words. Git line numbers
refer to the file. Session line numbers start at one for each edit snippet.
The Git **Copy** button preserves the original patch in both layouts.

Interrupted streaming text stays visible until you quit Desktop. Only
completed steps and the prompt are restored from the session file.
Older sessions without working directory metadata remain available via CLI.

## Settings

- [Model connections](model-setup.md) explains the separate API and coding plan presets.
- [Session titles](session-titles.md) covers native generation, choosing a model and disabling generation.

Open **Settings** at the bottom of the sidebar or press **⌘,** (**Ctrl+,**
on Windows and Linux). The left sidebar stays open while you browse settings.
**Disk usage** and **About Oven** appear below **Integrations**.
Choose **Back to session** or **Back to app** above the search box to return
with your workspace sidebar as you left it. **⌘B** (**Ctrl+B** on Windows and
Linux) is disabled while Settings is open.

Use **⌘F** (**Ctrl+F** on Windows and Linux) in Settings to find a page
or setting by name or category. You can also search in English. Select a
result with ↑/↓ and Enter. Esc cancels the search.
In **General → App font**, type part of a font name to filter the menu.
General and Browser changes save automatically. The circular arrow next to a
modified setting restores its default. In **Limits & permissions**, resetting an
item updates the form draft. Choose **Save** to apply it.

To change the language, choose **General → Language**. On the settings home and General pages,
use ↑/↓, Tab or Shift+Tab to move and Enter to select. In General this
includes appearance, font size, work steps and which replies to show when
steps are collapsed.
Esc goes back one level.

You can change the language before opening a workspace. With a workspace
open, **Models & providers** lists saved connections with the current one
expanded first. Each provider shows its address when available and the
number of listed models. The gear opens its connection settings even when
the list is collapsed or the server is offline.

To switch models, click the model name in the composer or press **⌘L**
(**Ctrl+L** on Windows and Linux). Search across providers or enter a full
model ID. The picker includes explicitly saved model IDs even if discovery
fails. A listed model does not guarantee that the server is reachable.
Choose **Manage providers** at the bottom of the picker to open the same
settings page without losing your draft.

Each provider shares its connection and any API key across its models.

- Choose **Add provider** to connect a service. Built-in services offer their
  default model and endpoint when available. Anthropic requires an
  OpenAI-compatible proxy. For a **Custom provider**, enter a distinct name,
  choose the protocol and supply the model ID, base URL and any required key.
- For **Ollama** or **llama.cpp**, start the server, choose **Load models**
  and select a model. You can also enter its exact ID, including any tag
  such as `qwen3.5:9b`. Oven defaults to
  `http://127.0.0.1:11434` for Ollama and `http://127.0.0.1:8080` for
  llama.cpp. You can include the `/api` or `/v1` suffix, respectively.
  Set a key on the provider only if the server requires authentication.
  Local protocols ignore the global `OVEN_API_KEY` and `OVEN_BASE_URL`.
  The CLI accepts the same settings with `oven model add ollama --model qwen3.5:9b`
  or `oven model add llamacpp --model tiny` for a server using the alias `tiny`.
- Expand a provider and choose **Add model**. Select a suggestion or
  enter its ID, then choose **Save**. Optional context and output
  limits apply to this model only. Adding an ID uses the existing connection
  without fetching the model list. Send a message to confirm access.
- Choose **Provider settings** to replace the shared key or edit the endpoint.
  Leave the key blank to keep it. Verify the address before saving because
  the selected endpoint receives the shared key.

Set **Default reasoning** in **Provider settings** for any connected
provider. Choose **Use built-in defaults** to restore the built-in model
settings or **Automatic** for discovery and catalog defaults on custom providers.
To override one model, click its row or choose **Add model**.
**Use provider default** clears that model’s override. **Save** keeps the
current session's model and the saved selection unchanged. When no model is
configured yet, **Save and use** activates the first connection.

- **Levels** lets you select multiple strengths. Include **Off** only when
  the model accepts an explicit request to disable reasoning.
- **On/off** gives the composer a simple switch. **Always on** and
  **Unsupported** hide the reasoning menu.
- **Token budget** takes a positive minimum and maximum. Use it only with
  Chat Completions endpoints that accept `thinking.budget_tokens`.

Use **Add alternate URL** to store more addresses for a provider. The up
arrow swaps an alternate with the current base URL. Check the selected
address and key before saving. Only the current URL receives requests.
Switching is manual. The provider table stores the current address in
`base_url` and additional addresses in `alternate_urls`.

Under **Limits & permissions**, edit the request timeout in seconds, retry
count, step limit per turn and context auto-compaction threshold. Enter a
whole percentage from 0 to 100. The default of 80% triggers compaction after
a turn when context usage reaches that share of the model's window. The file
keeps the fractional value (`compact_threshold = 0.8`). Set it to 0 to turn
off automatic compaction. You can still use `/compact`.

The form loads when you first open this page. Switching sections keeps
your edits while Settings stays open. Save to apply these defaults to new
sessions. The form preserves comments and unrelated settings. If the same
values changed on disk, use **Reload** to discard the form edits and read
the current file.

**Open config file** opens `~/.oven/config.toml` in the system default
application. Oven creates the file from the default template if it is
missing. This file can contain API keys.

## Source layout

The root Cargo workspace groups four crates under [`crates/desktop/`](../crates/desktop/).

- [`app/`](../crates/desktop/app/) (`oven-desktop`) owns the native application,
  its tests and platform packaging scripts.
- [`editor/`](../crates/desktop/editor/) (`oven-editor`) handles Markdown
  formatting, list continuation and source-to-display offsets independently
  of GPUI. Draft layout and reply pagination share a [source block index](desktop-markdown.md).
  The input field owns text, inline items, IME and undo.
- [`ui/`](../crates/desktop/ui/) (`oven-ui`) provides shared GPUI components,
  the theme and translations. Add Chinese, English, Japanese and Korean labels
  in [`ui/src/i18n.rs`](../crates/desktop/ui/src/i18n.rs).
- [`icons/`](../crates/desktop/icons/) (`oven-icons`) embeds icon assets for the UI.

Within `app/`, the source is organized by responsibility.

- `src/main.rs` starts GPUI and arranges shutdown.
- `src/runtime/` owns Tokio workers, workspace lookup and preference storage.
  Each worker publishes command results and the first update after an idle
  period immediately. During a burst it batches subsequent events until
  16 ms after the previous snapshot. Commands and shutdown can interrupt
  this wait.
- `src/model/` projects events and saved history into pages of blocks, file
  changes and requests without GPUI dependencies.
- `src/desktop/` manages focus, navigation, per-session state and commands.
  Its `view/` modules render the sidebar, session, settings and diffs.
- `src/ui/` connects the input field and native preferences to the shared theme.

## Build and test

```sh
cargo xtask ci desktop
cargo test --locked -p oven-desktop scenarios::
```

Run `cargo test --locked -p oven-desktop gpui_tests` for the independent
`#[gpui::test]` cases. They use virtual windows and a simulated clipboard to
exercise menu navigation, settings, text editing and scrolling. They also
run in the default test suite. Set `ITERATIONS=20`
to repeat them with different GPUI scheduler seeds.

The `runtime::tests::startup` integration test opens an isolated workspace,
switches modes and verifies a clean shutdown with no persisted session or
pending request. It runs as part of `cargo test` without a model request.

The loopback model test starts with an empty home. It exercises a failed
setup, a corrected provider URL, model selection, a question across two
sessions, streaming, writer exclusion, restore, cancellation and a follow-up.
It verifies that a rejected replacement leaves the saved configuration and
working model intact. It also closes a worker during a streaming response, checks the cancelled
trace and reopens the saved session. The lag test overflows the bounded
event queue and checks resubscription and history recovery.

The [desktop scenarios](../crates/desktop/app/tests/scenarios/mod.rs) use
`#[gpui::test]` and `TestAppContext`. Scenarios with workers launch a copy of the
Rust test executable with an exact test filter, a temporary home and an
isolated working directory. This lets real Tokio workers use the filesystem
and loopback HTTP without changing the environment of other tests.
Restart scenarios launch the same test twice with the same temporary home.
Run one scenario with `cargo test -p oven-desktop scenarios::language`.

Run `cargo test --locked -p oven-desktop scenarios::stability` in the default
debug profile. GPUI records element selectors only with debug assertions.
Most [stability tests](../crates/desktop/app/tests/scenarios/stability.rs)
drive an in-memory session through controlled updates. File suggestions use an
isolated workspace and the real file index. The resize test covers 780 × 580,
1080 × 760 and 1440 × 900 in all four interface languages with both themes.

For a jump that disappears before the next action, start a
[recording](../crates/desktop/app/tests/scenarios/observation.rs) before
the action. Call `stable` to compare the draft bounds on each GPUI paint
with a one-pixel tolerance, or `take` to check an intentional transition.
Use `debug_bounds` at checkpoints for individual buttons and menus.
The headless tests check geometry and interaction. Check font rendering,
colors and GPU flicker in a native window.

| Test | What it verifies |
| --- | --- |
| `onboarding_verifies_before_saving_and_restores_project` | First launch, rejected and corrected credentials, workspace selection and restart |
| `headless_first_session` | A rejected key, corrected setup, selection of a second model, a partial streamed reply, a single submission, saved history, branching and editing in place |
| `restore_session_memory` | Loading a format-2 session and retaining unsaved note edits across sections |
| `settings_and_extensions` | Changing and restoring the default mode, preserving configuration drafts and navigating the MCP editors |
| `sidebar_skills_opens_the_local_catalog_and_restores_the_draft` | Opening Skills outside Settings, creating a local skill and returning to the original draft |
| `invalid_project_fails_to_open` | A malformed configuration reports an error without opening a session |
| `review_a_fix_after_discussing_an_image` | Image history, a follow-up, model switching and a plugin review that reads the edited CSS |
| `remove_an_old_project_without_deleting_source_files` | Cancel and confirm deletion, preserving workspace files and unrelated sessions |
| `default_mode_applies_to_new_sessions_after_restart` | A new session uses the saved default mode |
| `switch_interface_languages_without_translating_user_content` | Switching languages preserves a draft, cancellation and restart preserve the selected language |

The first-session server listens on loopback and uses dummy credentials.
It waits for the test to observe the partial reply before streaming the
remainder. The test checks that the composer docks once and stays in place
as the completed reply moves into history.
The native `--window-check` entry point only verifies that a packaged app
opens its workspace and shuts down its workers. When the check window is
hidden or inactive, the check requests a draw while waiting for the editor
to regain focus. This keeps the same readiness criteria on desktops that
pause display callbacks for background windows.

Run `cargo test --locked -p oven-desktop benchmark_scenes` to exercise the
[render benchmark](../crates/desktop/app/benches/render/mod.rs) in a
virtual window without publishing timing data.

The standalone native benchmark requires Python 3 and a visible desktop.
Cargo builds the benchmark executable, which invokes the Python sampler.
The sampler starts a fresh process of that executable for the measurement.

```sh
cargo bench --locked -p oven-desktop --bench render
cargo bench --locked -p oven-desktop --bench render -- --language ja
```

The script creates a temporary home and workspace. It requests 24 redraws
100 ms apart for each scene. The `draft` scene keeps a 500-line multilingual
draft in the input. A separate GPUI test checks caret visibility.
In `reading`, a reply grows by 20 paragraphs
per update while the viewport stays at message index 400 of 1,000. The
check then jumps to the end of the 500-paragraph reply for `chat`, appends
one paragraph per update for `stream`, then appends one row per update to a
5,000-row, three-column Markdown table for `table`. Both scenes check that
the last item stays visible. The `notes` scene opens 1,000 workspace notes.
The GPUI pagination test separately verifies that appending 16 paragraphs
keeps an earlier render slice visible. The final `search` scene switches between the first and last of
5,000 matching sessions. It verifies both the selection and the scroll position.
These sessions exist only in the test window. Keep the window visible and avoid
mouse movement during the run.

Startup timings run from entry to Rust `main` to
the first GPUI paint and the first paint with an active workspace. They can
coincide when the session loads while the native window is being created.
The fixture supplies an explicit workspace and a saved UI language. Use
`--language en`, `--language ja` or `--language ko` to change the default
`zh-CN`. The message and note data stay the same across languages. The launch
breakdown separates setup, GPUI platform initialization, waiting for
preferences and setting bounds, and native window creation. Background
work overlaps these intervals. This includes font resolution and, on macOS,
Metal device discovery. The desktop loads recent workspaces and scans saved
session titles during window creation. The workspace list can appear before the
titles finish loading.

Frame timings run from desktop render through the final GPUI paint callback,
excluding GPU presentation. The layout measurement includes view construction,
layout and prepaint up to the probe. Paint covers the remaining time through
the probe’s paint callback. Each phase has its own median. The mode command
timer starts when the fixture requests a new mode and ends when a frame
with that mode reaches the paint callback, including the worker round trip.
The notes opening timer starts when the fixture selects Workspace memory
and stops at the first paint after the scan succeeds. This includes loading
the 1,000 files, unlike the subsequent steady-state `notes` redraws.

For each incremental update, `stream` measures
the redraw, `stream-work` adds the time to apply the update to the session, and
`stream-latency` includes the wait for the next frame. The `table`,
`table-work` and `table-latency` timings follow the same rules. For all seven scenes,
the median and p95 skip the first two frames. Total time includes every redraw.

For a headless comparison, run the following test in a release build.
It measures the update and redraw together in a virtual GPUI window for
500 paragraphs and a 5,000-row table. Each case reports the median and
maximum over 11 updates after two warmups. The virtual window omits native
font rendering and GPU presentation.

```sh
cargo test --locked --release -p oven-desktop --bin oven-desktop measure_streaming_frames -- --ignored --nocapture
```

To measure just the CPU cost of paginating a growing Markdown reply, run
the following test. It works without a visible window.

```sh
cargo test --locked --release -p oven-desktop --bin oven-desktop measure_streaming_slices -- --ignored --nocapture
```

The test compares parsing the entire reply with updating the existing render slices
after each character. It reports the mean per append for three starting sizes.
When a blank line separates the last two render slices from earlier blocks, the
update can resume there. An edit to earlier text or a new reference definition
triggers a full parse. These timings exclude text layout, painting and display.

The initial workspace view (`intro`), mode menu (`mode-enter`) and settings
panel (`settings-enter`) run without forced redraws. Each sample window
includes the transition and two additional 100 ms checks to let it settle.
The script reports the first frame, median and total rendering time,
including incidental redraws. The first workspace frame can also be the
first window frame and include one-time setup. These measurements exclude
scene-only sprite updates.
macOS also reports peak RSS for the entire window check.
Pass multiple instrumented binaries to run them sequentially.

The [interaction tests](../crates/desktop/app/src/desktop/gpui_tests.rs)
exercise the minimum 780 × 580 layout, including menu placement, nested
settings navigation, provider validation and focus restoration. They cover
multilingual message wrapping, folded activity, questions, explicit approval
and cancellation. The [input tests](../crates/desktop/app/src/ui/input/gpui_tests.rs)
use a virtual clipboard. The [shared fixtures](../crates/desktop/app/tests/common/sample_history.rs)
provide 1,000 messages and 5,000 search results without touching the session store.

On macOS run `crates/desktop/app/package/macos.sh` from the repository root.
The default output is `target/release/Oven.app` and
`Oven-macOS-arm64.zip`. Open the bundle from Finder. Local builds use an ad hoc
signature. For distribution, set `OVEN_SIGN_IDENTITY` to the Developer ID
Application identity and `OVEN_NOTARY_PROFILE` to the notarytool keychain
profile. Run `crates/desktop/app/package/macos.sh --distribution` to require
both. It builds a fresh bundle, signs, notarizes, staples and checks Gatekeeper
before replacing the local preview archive.

On Windows build with MSVC and the Windows SDK shader compiler on PATH.
Use Inno Setup 6 to produce a per-user installer with a Start menu shortcut.

```powershell
cargo xtask build --release
./crates/desktop/app/package/windows.ps1
```

The script uses `CARGO_TARGET_DIR` or the workspace target directory.
For distribution, put the Windows SDK's `signtool.exe` on PATH, set
`OVEN_WINDOWS_THUMBPRINT` to the certificate thumbprint in the current
user's certificate store and pass `-Distribution`. It signs both executables, the installer and
uninstaller and checks the executables and installer for valid signatures,
timestamps and expected signer. Keep the private key in the signing environment.

[Rust CI](../.github/workflows/ci.yml) selects [desktop smoke](../.github/workflows/desktop-smoke.yml)
jobs for pull requests. The full matrix tests `oven-desktop`, `oven-editor`,
`oven-ui` and `oven-icons` on Windows x64, Ubuntu x64 and macOS. Debug
assertions keep GPUI's element selectors available for layout and click tests.
Windows Clippy runs in parallel. The full matrix also compiles the render
benchmark on all three platforms without launching it. The default workspace
tests cover `oven-llm`.

Packaging is off by default. When running Desktop smoke manually, select
`check-package` to run the
[package test](../crates/desktop/app/tests/package/mod.rs) on macOS and
Windows x64. It launches the packaged application with `--window-check`
to verify startup and shutdown.

[Release CI](../.github/workflows/release.yml) builds the desktop preview
packages on version tags using the workspace release profile with ThinLTO.
The release workflow skips window tests. Each workflow configures its own
build environment and Cargo cache.

Each desktop job builds `oven-desktop` and `oven-cli` (including the TUI)
in one Cargo invocation. The macOS ARM64 and Windows x64 and ARM64 jobs
also archive that CLI for standalone downloads. Standalone Linux builds
use Zig to target glibc 2.28 or musl. Intel macOS has a separate CLI build.

Each [release target](../.github/workflows/release-target.yml) uploads its
CLI archive and any desktop package as soon as its own build succeeds.
The first upload opens a public prerelease on the tag page. If macOS times
out, Linux and Windows files remain available there. Rerun failed jobs to
fill in missing targets. The workflow promotes the release for automatic
updates once all nine CLI archives and three desktop packages are uploaded.

The [headless fixtures](../crates/desktop/app/tests/common/mod.rs)
check recent workspaces and trace records after exit and require the original
session to remain byte-for-byte intact. The native package check uses a
separate temporary home and a workspace path containing spaces and Chinese
characters. On macOS it verifies the signature, launches the bundle through
Launch Services with a minimal PATH and checks the worker shutdown marker.
On hosted Windows runners, set `OVEN_PREVIOUS_INSTALLER` to the absolute
path of a verified 0.4.4 installer to test a release upgrade. The check
requires both old server hosts to report protocol v4. Without that variable,
it uses the current package for both installs. The check restores the old
binaries before each upgrade, exercises both server hosts and a live Desktop
registration, checks busy and locked-file refusals, and verifies PATH cleanup
after uninstall. The smoke package passes `--window-check` and a unique
workspace to the normal update launch. Only a successful in-app update should
launch it once and save that workspace in Recents. For a local macOS package check,
run `cargo xtask ci package`.

Distribution signing, notarization,
clean installation, upgrades, real provider calls and interactive input
method checks remain release gates.

## Desktop prerequisites

Use the Rust version in [rust-toolchain.toml](../rust-toolchain.toml).
The desktop crate pins the GPUI packages in its [manifest](../crates/desktop/app/Cargo.toml).

- [macOS](https://gpui.rs/docs/platforms/macos/) needs Xcode and Metal.
  The client uses font-kit and runtime shaders so it can build without
  the offline metallib compiler. Test startup on a clean machine.
- [Windows](https://gpui.rs/docs/platforms/windows/) needs MSVC and the
  Windows SDK with fxc.exe for release builds. Test on a Direct3D 11
  capable machine.
- Ubuntu x64 builds from source need X11 or Wayland and a GPU driver supported by
  GPUI. Install the [build dependencies](../.github/workflows/desktop-smoke.yml),
  run `cargo xtask build`, then run
  `target/debug/oven desktop`. Ubuntu 20.04's Mesa 21.2 software renderer
  failed to create a window in our virtual display tests.

## Attaching a window

1. Use `oven_client::open` to start or join a local runtime. The server
   owns the App and its writer lock. The OS lock also protects saved
   sessions against concurrent deletion and older standalone writers.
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

## Desktop release acceptance checks

- Launch from Finder or Explorer, pick an explicit workspace root and verify
  shell and provider discovery without the launching terminal's environment.
- Test Chinese IME composition, paste, selection, Markdown, long diffs and
  scrolling while streaming in the desktop composer and transcript.
- Test long questions and options, approvals, Esc during generation, closing
  a window mid-turn, reopening a pending prompt and resuming saved history.
  Check that a second Desktop launch restores the same window with its draft
  and editor intact. Open the same chat from two TUIs and verify handoff.
  Run a scheduled task with the window closed and reopen the resulting chat.
  On Windows, confirm **Quit Oven**, reopen Oven and verify that **Ctrl Q**
  stops the idle server without repeating the scheduling warning.
- Edit a CRLF file while a question or approval arrives. Verify that typing
  stays in the file and that saving preserves the line endings. Shrink the
  window with the workbench open and verify that the hidden session cannot send.
- Package and test a signed, notarized macOS app and a signed Windows
  installer on clean hosts. Keep desktop artifacts separate from CLI archives.
