# oven-tui

`oven-tui` is the terminal presentation layer. It renders state and events, owns
keyboard/mouse handling, and sends commands back to `oven-app`. It makes no
business decisions: the runtime still classifies composer text, manages turns,
and owns persistence.

[oven-cli](oven-cli.md) opens the session and calls the library’s only public
function, `oven_tui::run(app)`, to start the terminal event loop.

## Error messages

Shared error messages use the first nonempty locale in `LC_ALL`, `LC_MESSAGES`
and `LANG`. Chinese, English, Japanese and Korean are supported. Other locales
use English. Expand an error in the transcript to inspect available diagnostic
details. If a connection drops, check whether the operation completed before
sending it again.

## Keyboard shortcuts

In Oven Desktop, go to **Settings → Keyboard shortcuts → TUI** to change
send, newline, mode switching, image paste and preview, or the plugin review
shortcut. The TUI loads the `[tui]` overrides from `~/.oven/keybindings.toml`
at startup. Enter `/reload-keys` to apply edits without restarting.
If validation fails, the previous bindings stay active. Approval, question
and exit controls keep their original behavior. See the
[shortcut reference](keybindings.md) for defaults and examples.

## JavaScript commands and plugins

Use `/plugins` to list installed plugins and `/plugins inspect <id>` to review the source or diff and requested capabilities. With an empty composer, Ctrl+Y fills in the action for the displayed snapshot. Check the command and press Enter to submit it. Use `/plugins close` to dismiss the review.

Run `/plugins reload` after changing plugin files. Use `/plugins disable <id>` to revoke approval. The [plugin guide](plugins.md) walks through adding `/review`. The [default profile](runtime.md#bundled-commands) also supplies `/loop <goal>` without any plugin installation.

## Images

Use `/attach <path>` for a PNG or JPEG. Press Ctrl+V or enter `/paste-image`
to paste a screenshot or copied PNG or JPEG files from the clipboard of
the machine running Oven. Each message can contain up to four images.
Each attachment appears as a highlighted `[image]` in the
composer. The arrow keys skip the whole tag. Backspace or Delete removes
the corresponding attachment in one keystroke. Manually typed tags remain
plain text. Press Alt+P to preview the image before the cursor, or the first
image if the cursor precedes them all. Press any key to close the preview.
Removing a draft image leaves no attachment on disk and keeps the original
file intact. Press Enter with or without a caption. Use `/detach N`
to remove an attachment and `/preview N` to inspect the draft or the most
recent image message. Numbering starts at 1. Images queued during a turn
start a separate turn. See [image storage](image-input.md) for limits and backup.

## Layers

`oven-tui` is layered; a layer reaches only into the ones below it.

```text
runtime     the Ui actor: the event loop, the projection of app events onto
            the screen, and the keys that reach the widgets
widgets     one component per screen region
core        the vocabulary the widgets share and the pure rules between them
platform    the OS the screens draw on
```

| Layer | Path | Owns |
| --- | --- | --- |
| `runtime` | `runtime/ui/mod.rs` | the `Ui` handle: the event loop, the command outbox, quitting |
| | `runtime/ui/event.rs` | app events onto the screen: routing, overlay prompts, a submitted prompt |
| | `runtime/ui/keys.rs` | terminal input: paste bursts, mouse, the key router, the `Esc` decision |
| | `runtime/ui/prompt.rs` | the overlay prompts: tool approval, loop limit, a question, and the separate reply editor |
| | `runtime/ui/views.rs` | one transcript per subagent, the strip's selection and hold, and the viewer |
| | `runtime/ui/draw.rs` | the frame: layout, the bands, the composer hint |
| `widgets` | `widgets/transcript/` | the scrolling conversation: rows, wrapping, selection, tool bursts |
| | `widgets/input.rs` | the composer and its overlays |
| | `widgets/status.rs`, `todos.rs`, `agents.rs`, `queue.rs` | the bands |
| | `widgets/*_popup.rs`, `model_picker.rs`, `setup_wizard.rs`, `question_prompt.rs`, `choice_popup.rs` | the modals |
| | `widgets/list.rs` | the shared list primitive |
| `core` | `core/component.rs` | the `Component` contract and the shared `State` |
| | `core/theme.rs` | one style per line kind, border state and status segment |
| | `core/layout.rs` | the screen geometry |
| | `core/keys.rs`, `core/paste.rs` | key classification and paste reconstruction |
| | `core/hint.rs` | the composer hints |
| | `core/esc.rs` | which action `Esc` offers, and whether it waits for a confirm |
| | `core/shell.rs` | which prompt the composer shows |
| `platform` | `platform/terminal.rs` | raw mode, alternate screen, mouse capture, bracketed paste |
| | `platform/clipboard.rs` | `arboard`, then OSC52 |

A rule the widgets would otherwise apply twice lives in `core`: `core/esc.rs`
decides what `Esc` does and `core/hint.rs` says which keys apply, so the status
bar and the composer border cannot disagree. `platform` is where a side effect
happens; `core` performs none.

## Event loop

`Ui` owns the `App`, an `mpsc::UnboundedReceiver<AppEvent>`, and one widget per
screen region. The loop is a `tokio::select!` over three branches:

| Branch | Purpose |
| --- | --- |
| 80 ms tick, enabled only while `busy` or a reply is showing | drives the spinner and expires the reply toast |
| crossterm `EventStream` | keys, pastes, mouse |
| `AppEvent` receiver | backend facts |

Terminal events are converted first: a bracketed paste arrives as one
`Event::Paste`, but Windows console input has no bracketed paste, so
`paste_burst::coalesce` re-assembles a run of printable keys into a single paste
(one `Enter` per pasted line would otherwise submit once per line).

After an app event is applied, `drain_events` repeatedly `try_recv`s until the
channel is empty, so a burst of deltas costs one draw instead of one draw per
delta. A disconnected channel settles the live transcript response and clears
`busy`.

The levels come from the app's `watch` instead: on every change `sync_state`
reads `busy` from `phase.is_active()` and takes `mode`, the subagent strip, the
status bar's model and window, the input's providers and models, and — only
between turns — the checklist and the usage readout, since a running turn
reports those itself.

`apply_event` maps each event onto four things:

- `Ui`'s own `state.agents` / `rewinding` / `quit` / `esc_confirm`, the
  viewer (`focus`), and the strip's copy of the registry
- transcript, status and todos widgets via `on_event` — and, for an
  event whose `agent_id` is not the driver's, only that subagent's transcript
- overlay prompts (`OverlayPrompt`) for tool approval, loop limit, and a
  question from the `answer` tool that is answered either by picking an offered
  option or by typing into a separate reply editor. The prompt closes when
  `RequestResolved` names the request it was opened for. A local answer closes
  it immediately; the event covers a reply or a drop that happened elsewhere,
  including the turn ending while the request was still open

### Queueing

The key handler stages commands until the end of the key event.
`flush_outbox` submits them once. The queue band reads deferred rows from
`AppState.queued_inputs`. Confirming Esc withdraws the selected input by ID.
Only a successful withdrawal restores the draft. State refreshes never resend it.

### Esc behaviour

`EscAction::new` resolves the overloaded Esc key in a fixed order: pop the queue
into the composer → cancel a running turn → rewind the last user message →
ignore. The rewind text comes from the latest User or Shell row in the
transcript; shell prompts come back in their bang form. During a rewind the
`rewinding` flag blocks a plain Enter until `HistoryChanged` arrives, so the
user cannot submit before the backend has truncated history; that event then
rebuilds the transcript from the truncated history.

Withdrawal, cancellation and rewind require two presses within
`ESC_CONFIRM_WINDOW` (1 s). The first press names the pending action.
The second only confirms the same action and, for withdrawal, the same
queued input ID. Another key or a paste clears the confirmation.
With no queued input, Esc leaves the subagent viewer immediately. It can also
dismiss a finished strip if there is no other action. Rewinding restores the
prompt to the composer and leaves the strip open.

### Component contract

`core/component.rs` defines the shared surface:

```rust
pub trait Component {
    fn handle_key(&mut self, key: KeyEvent, state: &State) -> KeyResult;
    fn handle_mouse(&mut self, mouse: MouseEvent, state: &State) -> KeyResult;
    fn on_event(&mut self, ev: &AppEvent) {}
    fn draw(&mut self, f: &mut Frame<'_>, area: Rect, state: &State);
}

pub enum KeyResult { Ignored, Handled, Action(Action) }
pub enum Action {
    Quit, Cancel,
    Submit(String), Queue(String),
    QuietSubmit(String),  // slash command that must not touch the transcript
    Notify(String),
}
```

`Ignored` bubbles to the next component (transcript, then input). `Handled`
stops. `Action` is executed by `Ui`, never by a widget.

`State` is the only shared render state: `busy`, `mode`, and `frame` (a tick
counter used for animations).

## Layout

`core/layout.rs` splits the screen into named rows, top-down:

```text
┌──────────────────────────┐
│ transcript (Min 1 row)   │
├──────────────────────────┤
│ queue       (0 or 1)     │
├──────────────────────────┤
│ agents      (0..=3)      │
├──────────────────────────┤
│ todos       (0..=6)      │
├──────────────────────────┤
│ request      (0..=n)     │
├──────────────────────────┤
│ input        (1..=10)    │
├──────────────────────────┤
│ completions  (0..=n)     │
├──────────────────────────┤
│ status       (1)         │
└──────────────────────────┘
```

Questions and approvals temporarily replace the composer with choices and
keyboard hints. Select `Answer…` or `Other…` to type in a separate editor.
Esc returns to the options and keeps the unfinished answer for that question.
The original draft, attachments and any open picker stay intact. A request also
takes focus while a subagent transcript is open. Scroll the text with the
wheel or PgUp/PgDn. The choices stay below the text. Space toggles automatic
scrolling for a question until you start typing. Long selected options scroll
horizontally and the left and right arrows move them manually. After a reply,
the transcript shows the question and answer together, including on resume.
The reply stays part of the current turn, so rewinding still targets its original prompt.

A submitted prompt is appended to `Transcript` before any turn events arrive.
It is therefore the first row of its turn and shares scrolling, selection, and
mouse coordinates with thinking, tool, and response rows. The prompt of whichever
turn occupies the top of the viewport stays pinned there, including after the
turn ends. Scrolling into another turn swaps that pin to the other prompt. The
row itself also remains at its place in the transcript.

`App::classify` classifies the text into an `oven_app::Input`, and
`push_submitted` draws it: `Chat` starts a User turn, `Shell` starts a Shell
turn, and registered control commands (`/model`, `/setup`, `/clear`, …) and
`Rewind` stay out of the transcript. Queue entries create their row only
when they are actually sent.

Startup and every `AppEventKind::HistoryChanged` rebuild the transcript directly
from `App::history`; no user row is promoted out of history. On a short terminal
the transcript keeps one row whenever possible, then status; optional bands are
clamped to the remaining height.

`platform/terminal.rs` owns the raw-mode lifecycle: raw mode, alternate
screen, mouse capture, bracketed paste on `setup()`, and the inverse on
`restore()`. `core/theme.rs` is a flat list of style functions — one per
line kind, border state, and status segment.

## Components

| Module | Role |
| --- | --- |
| `widgets/input.rs` | multi-line composer; dispatches to the four overlays; dynamic height; border colour encodes mode |
| `widgets/question_prompt.rs` | question options and a private reply editor |
| `widgets/status.rs` | bottom status row plus the transient reply toast |
| `widgets/transcript/` | scrolling conversation, streaming, selection, tool grouping |
| `widgets/setup_wizard.rs` | staged provider configuration |
| `widgets/model_picker.rs` | two-stage model + reasoning-effort picker |
| `widgets/slash_command_popup.rs` | `/` command completion |
| `widgets/file_mention_popup.rs` | `@` file completion |
| `widgets/choice_popup.rs` | the approve/reject and continue/exit modals |
| `widgets/queue.rs` | the queued-message row |
| `widgets/agents.rs` | the agent strip — the driver row, the ↑↓ highlight and its selected style — and the viewer's hint row |
| `widgets/todos.rs` | read-only checklist |
| `widgets/list.rs` | shared list primitive (cycling, `▸` marker, titled header) |
| `core/shell.rs` | `!` shell-mode detection and prompt styling |
| `widgets/transcript/collapsible.rs` | expand/collapse state with pinning, nested under `transcript/` |
| `core/paste.rs` | Windows paste reconstruction |

### Input

`InputView` wraps `tui-textarea` and grows from 1 to 8 rows. Height is computed
before drawing (`height(area_width)`) and fed back into `layout::split`. Below a
minimum width the rounded border is dropped rather than overlapping the prompt.

Any single overlay is active at a time, in priority order
(`overlay()`): `Setup` > `Model` > `Slash` > `Mention`. While one is open it
receives every key. The model picker also writes back to the composer, mirroring
the line it is editing (`/model <filter>`, then `/model <id> <effort>`) so the
typed text stays in the input box; the setup wizard draws its own prompt in the
box, and the popups leave the frozen line alone.

The status line shows the active mode and policies. Use `/mode ptc` for [programmatic reads](ptc-mode.md), `/plan on` for planning and `/ask on` for restricted access.

Mouse wheel over the input scrolls a multi-line draft. It moves the cursor with
`CursorMove` rather than `TextArea::scroll`, because the latter can scroll the
top row past the content and leave the box mostly blank.

### Slash and mention popups

Both are prefix filters over a `Vec<(name, description)>` and share `list.rs`.
Tab fills the completion; Enter fills when the token is only a prefix and
submits when it is an exact match; Esc closes. At most `MAX_LIST_ROWS` (6) rows
are shown.

The mention popup parses the `@token` under the cursor. The `@` must follow a
whitespace boundary (so an email address is not a mention), a trailing `/` means
the entry is a directory and stays open for drill-down, and insertion is
splic-aware so text after the token is preserved.

### Completion rule

Slash names, model ids and provider names all select through `oven_app::complete`:
an ASCII-case-insensitive prefix, where an empty query keeps the whole list.
`matches_model` also tries the wire id a slug resolves to, so `gpt` finds
`openai/gpt-4o`. The TUI only renders the indices the app selected.

### Model picker

`/model` and `/model <fragment>` open a modal instead of submitting. Stage one
filters the model list by the characters typed, which are drawn in the composer
instead of a popup header; Tab completes the highlighted id into that line and
Enter opens the supported reasoning choices. Models with fixed reasoning or
no reasoning skip this step. The first option restores the target model's saved
setting. Choose `default` to remove that override and use the provider's default.
Choose `none` to disable reasoning on models that allow it.

Use `/effort` to change the current model directly. The picker highlights the
effective level. Use the arrow keys and Enter to apply a change, or Esc to
cancel. A direct command such as `/effort high` or `/effort default` keeps the
full model ID, including its protocol suffix. This shortcut is available only
for adjustable models and leaves an existing plugin command of the same name
untouched. The status bar shows the effective level after compatibility mapping.

`/model <id> <effort>` also works without the picker. For example,
`/model deepseek/deepseek-v4-flash medium` resolves to `high`. In the absence of
a vendor mapping, Oven selects the highest supported level at or below the
request, falling back to the lowest enabled level. An enabled request never
maps to off. A switch-only model uses `on` and `none`.

Custom providers can set `reasoning` in the provider table or per model in
[the configuration file](../crates/oven-app/config.example.toml). Explicit
model settings take priority over provider settings and discovered metadata.
Ollama discovery uses `/api/show` and keeps the model list available if a
probe fails. For Chat Completions gateways that support `thinking.budget_tokens`,
set `reasoning = { min = 1024, max = 15000 }`. Presets from `minimal` to `max`
use 5%, 10%, 25%, 50%, 75% and 95% of the available budget ceiling, respectively.
Oven reserves at least one output token and clamps the budget to the configured
range. Use `/effort 4096` for a numeric request. Other models ignore numeric
budgets with a compatibility notice.

### Setup wizard

`/setup` with no arguments walks five stages: provider name (with `keep
current` and `custom`) → custom gateway id → base URL → protocol → api key. The
provider and protocol stages are lists narrowed by typed characters, shown in the
input box, with Tab completing the highlighted id into it. Text stages echo what
is typed. The API key stage shows one `*` per character and names the target
provider. A blank value keeps a configured key. A preselected provider without
a key still requires one. Esc goes back to the previous step, restoring a
gateway ID, URL or protocol selection. Closing the automatic startup wizard
returns to a blank composer.
The wizard never stores anything itself — it composes `/setup name=… api_key=…`
and submits it as a command. `display_user_input` redacts `api_key=…` before the
line reaches the transcript or the persisted history.

### Status bar

Type `/usage ` to choose `week`, `month`, `year` or `all`. The [usage report](../README.md#token-usage) includes retained traces across projects.

The bottom row shows `model [effort] · mode · root · ctx · cache` when
available. On narrow terminals, the rightmost segments disappear first.
The model label can drop its provider prefix and end in `…` to keep the
current mode visible.

The top composer border shows activity, including `cancelling…` while a
cancellation is pending. The bottom border shows whole key and action pairs.
If the terminal is too short for a border, the status row can carry the
active picker, reply or confirmation keys.

| Context | Available keys |
| --- | --- |
| Idle | Enter sends, Alt+Enter adds a line, Shift+Tab changes mode. Esc offers undo when a prompt can be rewound. |
| Busy | Esc cancels, Enter queues. A queued message takes priority on Esc. |
| Completion | Arrows move, Tab fills, Esc closes. The Enter hint changes from fill to run for a complete command. |
| Approval | Y approves, N or Esc rejects. Enter confirms the highlighted choice. |
| Loop limit | Y continues, N or Esc exits. Enter confirms the highlighted choice. |
| Question | Enter picks or sends an answer. Esc backs out of editing or skips the question. |
| Confirmation | `esc again to undo`, `esc again to cancel` or `esc again to withdraw` |

Notifications appear in the bottom-right corner of the transcript. A short
message stays for three seconds. Each extra wrapped line adds one second,
up to twelve seconds. A repeated message updates its count and restarts the
timer. A different message replaces it immediately.

Hover to pause dismissal. Scroll over the notification to read additional
lines, or click `×` to close it. When the transcript has fewer than three
rows, the message appears without a frame and clicking it dismisses it.

## Transcript

The transcript is a row model, not a growing list of wrapped lines:

```rust
struct Row { kind: LineKind, text: String, collapsible: Option<Collapsible>, headers: Vec<Header> }
```

`transcript/widget.rs` keeps two wrap buffers: `wrapped` for committed rows and
`wrapped_stream` for the in-flight delta. Streaming text is appended to
`wrapped_stream` only, so an in-progress answer never rewraps history and never
yanks a view the user has scrolled away. A row that changes where it stands —
a retitled burst, an appended thinking delta, a body a new row closes — is
rewrapped in place by `rewrap_row`: the wrapped lines above it stay as they
are, the rows after it move as a block, and a drag on them follows. Only a
width change rewraps the whole transcript.

Row kinds (`transcript/kinds.rs`) each carry a two-column gutter and a style:

| Kind | Gutter | Notes |
| --- | --- | --- |
| `User` | `› ` | framed in the composer's rounded border, gutter inside the frame; selection copies only the text |
| `Shell` | `$ ` | framed like `User`, in shell colors, with `$ ` inside the frame |
| `Text` | `∙ ` | assistant prose; gutter drawn on the first line only |
| `Thinking` | `  ` | header holds the duration, body is collapsed |
| `Tool` | `  ` | burst summary row |
| `Diff` | `  ` | `+`/`-` lines get add/remove backgrounds |
| `ToolResult(bool)` | `  ` | header is `Result`; body is collapsed output |
| `ShellResult(bool)` | `  ` | last 100 lines of output |
| `Error` | `  ` | a failure: the reason, in the words of whoever said it |
| `Failed` | `✗ ` | the turn-end line of a failed turn, in red; the mark opens the row |
| `System` | `  ` | approvals, cancellations, compaction |
| `Separator` | `  ` | turn end: `Worked for 1.2s`, or a blank line when the
duration is unknown |

`User` and `Shell` span the full width inside their frames; every other kind is pushed right by a one-column
message indent, so all row bodies start at the same column. A collapsible row
draws its expand/collapse marker (`▸ ` / `▾ `) in that gutter slot instead of the
blank gutter, and its body lines render at the same column as any other row.

Collapsible rows auto-collapse when a new row arrives, unless the user expanded
them manually — `Collapsible` tracks that as `pinned`. Double-click (500 ms) on
a header toggles expansion; hover paints a background so headers read as
clickable.

A collapsible body that is still receiving content — live thinking deltas and
an open tool burst — renders its newest section, so a growing row cannot scroll
older rows out of the view. A thought shows the line it is on, one row wide: a
line too wide for the terminal is cut at the front and marked with an ellipsis,
and the next line the model writes replaces it. A call shows its label and the
failure under it, so a failed call still names the command it ran. Its label is
one row wide as well: the arguments of a call are one long line as often as
not, so a label too wide for the terminal is cut at the end and marked with an
ellipsis, and the failure still shows under it. The whole label waits for the
turn to end: opening the row afterwards shows the command in full. A thought is
never released in full while the turn runs — not in the newest section, not in
a section the user opened, not in a row the user opened; it shows the line it
is on and waits for the turn to end for the rest. A diff waits folded: the
title says what changed, and the reader opens the diff when they want to read
it. Everything else waits for the turn to end. The marker of that newest
section opens it for good, and folds it away again when it is already open. On
a thought the marker says whether the section stays when the next one arrives,
since a thought that is still streaming keeps its line either way. A section
the user opened is theirs: it keeps its place as more arrives, so a call that
lands after it does not push it out of the row. A row the user opened shows
every section again — the live view yields to a pinned row — but every body
still follows its own rule: a diff the reader opened whole, a thought one
line, a call its label. The view keeps following the tail while the row grows,
so opening a section does not freeze the screen. When the row stops streaming
it collapses at once (the thinking row as soon as its duration is reported, the
burst as soon as it closes) so no expanded body is left waiting for the next
row — unless the user opened something inside it, which keeps the row open;
once it stops streaming the full body renders again on expand, and an opened
thought shows its whole text.

Tool calls that declare `view.collapse` are grouped into one `ToolBurst` row
(`transcript/tools.rs`) whose title counts by kind — `Searched 3 patterns, Read
1 file, 1 failed` — with the individual call summaries as the collapsed body.
The row is upserted in place as calls finish, so a burst does not spam the log.
Non-collapsing tools get their own row, plus a `Result` row on failure.
While a call is in flight its row shimmers the same way: `live_tool_lines`
reports the wrapped line of the burst row while any of its calls has yet to
answer, and of each own-row call until its result lands, so `draw` waves those
lines through the same grey gradient the thinking row uses.

Thinking content is streamed into the activity row, one line at a time: the
row shows `Thinking...` with a per-character shimmer, and the line the thought
is on replaces the one before it. It is retitled to `Thought for 1.2s` when the
agent reports its duration, or to the bare `Thought` label if the turn ends
without one. Resuming a session replays the same rows from
`App::state().history`, including reordering reasoning ahead of the answer
for providers that persist it after the text. Every question is a `User` row
there, because nothing is running yet to pin one. A restored turn ends with its
own `Separator` computed from the user prompt's timestamp to the answer's, so the
`Worked for 1.2s` line survives a resume; a message that ended in a tool call
has none, because the answer it led to is still to come.

An interrupted turn ends with a single muted line such as `Cancelled after 1.2s`.
When no duration is available it reads `Cancelled`. The transcript keeps any
partial response and marks its end with `…`. A failed turn shows the error
followed by `✗ Failed after 1.2s`.

### Subagents

Design and rationale: [`subagents.md`](./subagents.md).

The driver's conversation is not the only one on screen. Every `AgentEvent`
arrives with an `agent_id`; events from the driver (`AppState.agent_id`) feed
`Ui::transcript`, and every other agent's feed their own `Transcript` in
`Ui::views`, created on first event and dropped when the registry stops
listing them.

Three surfaces, in increasing order of commitment:

| Surface | Shows | Entered by |
| --- | --- | --- |
| the strip | the driver (`◇ main`, or `◆ main` while its turn is running), then one row per subagent — `◆ explore#1 · running 12.0s · 3 tools · label` — active ones first, newest finished next, `+N` when the subagents are capped at three rows. The reversed row is the one ↑↓ has selected, and it starts on the driver. That row is the only accented one: a running row is otherwise unstyled, and ◆/◇ is what marks it running or settled. A finished row is dim, a failed one red | while any subagent is still working. After one has been opened or highlighted it stays, so Esc can return to the driver and arrows can move on, until an Esc that has nothing else to do, or the next message |
| the driver's transcript | the `task` call as an ordinary tool row, its report as the collapsible body | always |
| the viewer | one subagent's whole transcript, replacing the driver's, with the composer's row turned into a hint | `/agents <n>`, clicking a strip row, or ↑↓ then Enter while the composer is empty |

While the composer is empty, `↑` and `↓` move a highlight through the driver and the subagents. The driver starts highlighted, which is the transcript on screen. `Enter` opens a highlighted subagent; on the driver it does nothing, and the border only offers select. `Esc` leaves the viewer and highlights the driver again, so arrows can move on. Once nothing is still running, `Esc` hides the strip only when it would otherwise do nothing. A message that can be rewound still takes the two-press confirm and comes back into the composer, and that `Esc` leaves the strip up. Text already in the composer, and an open completion popup, keep `↑↓` and `Enter`.

Opening a view builds it if it does not exist yet, and it opens with the
question: the runtime raises the task the subagent was spawned under as its
first user message, and the subagent's events fill in under it — so a
subagent that is still queued, or that has not spoken yet, still opens with
what it was asked. `/agents` applies mid-turn for the same reason: a view
command that waited for the reply would be useless by the time it ran.

While the viewer is open it owns the keyboard: `↑` and `↓` move to the
previous or next strip row and show that agent, including the driver, so
leaving does not depend on `Esc`. An arrow with a modifier (`Shift+↑`)
scrolls the transcript one line. `PgUp`/`PgDn` and the mouse scroll the
transcript, `x` stops that subagent, `Ctrl-C` still quits, and `Esc` still
jumps straight back to the driver. That `Esc` is the one that acts on a single press —
`EscAction::acts_immediately` — because it throws nothing away (the transcript
is still there to reopen) and a screen that ignores the first `Esc` reads as one
you are stuck on. Every other `Esc` still waits for a confirmation. The row that
replaces the composer says so: `explore#1 · running · esc back · ↑↓ switch ·
pgup/pgdn scroll · x stop`. `state.agents` counts the ones still working, which is what keeps
the frame ticking so their clocks move while the driver is idle — `state.busy`,
the driver's own turn, stays false so the composer is still free to send.

`Esc` priority is therefore: pop a queued message → leave the viewer → cancel
the driver's turn → rewind. Hiding a finished strip is what `Ignore` does,
below rewind, so a rewindable message is never thrown away to close the strip.
Cancelling a turn cancels the subagents it spawned;
one that outlives its turn is stopped with `/agents stop <n>` or `x`.

### Scrolling and selection

`top` is `None` to follow the tail and `Some(index)` to anchor. Streaming never
changes `top`; only PageUp/PageDown, the mouse wheel, and a new turn do. A new
turn appends its User or Shell row and snaps straight back to the tail. The
prompt of the turn under the viewport is an internal sticky header: following
the tail keeps the latest one, and scrolling into an earlier turn swaps in that
turn's prompt. Ending the turn does not remove it.

The pinned band is the only part of the screen outside that model: it cannot be
reached by scrolling, and the wheel over it scrolls nothing, because the
transcript hit-tests its own band. A wheel step moves the body under the header
and skips the header's own lines, so crossing into the next turn replaces the
pin in one step.

Expanding or collapsing a row re-anchors `top` afterwards, so the clicked header
stays on its screen row instead of being scrolled away by the rewrap.

Double-click a word in a reply to select it, including across soft wraps.
Keep the button down and drag to extend the selection by whole words.
Double-clicking a tool or thinking header still toggles its details.

Drag-selecting with the mouse highlights by display width (`transcript/
selection.rs` slices spans at column boundaries, so double-width glyphs copy
correctly) and copies on release — via `arboard`, falling back to an OSC52 escape
sequence for terminals without clipboard access. The transcript hit-tests the
whole conversation area, including user messages; a drag that starts there still
owns the pointer while it runs, including a release outside the area.

### Quitting

`Ctrl-C` stops what is still running before the process goes away, in the order
the work was created: the driver's turn is cancelled, then the subagents it
spawned are stopped (`App::stop_subagents`), and `App::shutdown`
cancels the supervisor's root token as a backstop for anything that slipped
through. The exit is immediate — no frame is held for the stopped subagents,
because they are not persisted and the process is going away either way.

Anything the user queued and never sent is dropped, and said out loud on the
way out: the count is printed where the session hint goes, so it is readable in
the scrollback rather than in a frame that is already gone. `App::shutdown` returns the number of unclaimed prompts.

```text
dropped 2 queued messages (never sent)
oven -s 0192f0c1-…
```

A subagent's clock stops when it does: `NodeInfo::elapsed_ms` counts up while
it runs and freezes at `finished_at` once it is done, failed or cancelled, so a
stopped subagent on the strip shows the time it took rather than the time since
it started.

## Rendering notes

- `paint_visible` marks cells `AlwaysUpdate` for the transcript region, and the
  composer does the same for its text area: wide CJK glyphs leave a stale
  trailing cell under diff-based painting, which shows up as a white block
  when those characters are deleted.
- The composer parks the hardware cursor on the caret
  (`TextArea::rendered_cursor_position` + `Frame::set_cursor_position`), and
  `Ui` hides it again after each frame: terminals place the IME composition
  window there, and without the park the per-frame repaint leaves the cursor on
  the right edge of the box, so the pinyin is written past the screen edge and
  the terminal scrolls the whole UI sideways.
- `draw` order in `runtime/ui/draw.rs` is user prompt, transcript, queue, todos, input,
  overlay, status, then the reply toast above the transcript.
- Ticks are only scheduled while something animates (`wants_tick`), so an idle
  TUI does not wake up 12 times a second.

## Tests

Every component is unit-tested in-file, and rendering tests use
`ratatui::TestBackend` to assert on the real buffer (border glyphs, gutters,
`…` truncation, hover backgrounds) instead of mocking a frame. `transcript/
tests.rs` additionally asserts that resumed history renders the same row kinds
as the live event stream, and that collapsing, thinking clocks, and tool bursts
behave identically in both paths. No test relies on sleeps; animation is driven
by passing an explicit `frame` counter.
