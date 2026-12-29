# Desktop and TUI end-to-end tests

Run `cargo xtask e2e` from the workspace. The Rust runner accepts a case name
prefix. By default it runs both clients, even if the first one fails. If a
selected client has no matching tests, the command fails. Use `--desktop`
or `--tui` for cases specific to one client.

```sh
cargo xtask e2e                          # both clients
cargo xtask e2e markdown                 # both Markdown paths on Desktop, one on TUI
cargo xtask e2e --desktop markdown_expanded
cargo xtask e2e --desktop bold           # partial selection, undo and redo
cargo xtask e2e --desktop suggestions    # @ and / popup placement
cargo xtask e2e auto_compact             # archive, summarize and continue
cargo xtask e2e --desktop outline_preview # open and dismiss a turn preview
cargo xtask e2e tool_error
cargo xtask e2e provider                 # 503 manual retry and 429 automatic retry
cargo xtask e2e --tui follow_up
cargo xtask e2e --help
```

Cargo also runs these tests directly. The ordinary CLI and Desktop CI jobs
already include them. Append a name to `e2e::` to narrow the filter.

```sh
cargo test --locked -p oven-desktop --bin oven-desktop e2e::
cargo test --locked -p oven-cli --test e2e e2e::
```

The first build needs the usual [Desktop build dependencies](desktop.md).
Once Cargo has cached dependencies, the tests need a writable temporary
directory, loopback TCP and a native PTY. They require no display, API
credentials, external model or additional test service.

## Write one case for both clients

Add a uniquely named scenario to [cases.rs](../tests/e2e/cases.rs). The
second argument scripts one step per expected provider request. Each
`Chat` pairs an expected user message with the assistant reply. The closure
is ordinary Rust. Use loops, helper functions or assertions as needed.

```rust
const QUESTION: &str = "# Notes\n> One quote\n\nBody";

scenario!(notes, &[Chat(QUESTION, "Notes received")], |ui| {
    ui.input("# Notes")?;
    ui.newline()?;
    ui.input("> One quote")?;
    ui.newline()?;
    ui.newline()?;
    ui.input("Body")?;
    ui.expect_draft(QUESTION)?;
    ui.send()?;
    ui.expect_reply("Notes received")
});
```

Use `input` for short lines of printable text, `newline` for a literal line
break and `send` for Enter in the default editor. Desktop uses Shift+Enter
for a break and TUI uses Alt+Enter. The TUI checks visible, unwrapped rows
in a 100 × 32 terminal and trims right padding. Keep replies distinct from
prompts and previous replies so visible text uniquely identifies a turn.
The fixture separately verifies exact text, including whitespace, on the
wire and on disk.

The shared `markdown` case sends exactly three lines. Markdown allows a
paragraph to [continue a quote without another marker](https://spec.commonmark.org/0.31.2/#block-quotes).
The rich draft styles only lines with explicit quote markers. Its Markdown
source is sent unchanged. The Desktop-only `markdown_expanded` case presses
Enter to continue a quote without a space after `>`, presses Enter on the
empty quote to exit, then inserts a blank line to start a separate paragraph.
It checks the rendered block types, relative heights and order, clicks Send and checks the cleared draft and reply.

The Desktop `bold_suffix` case selects 三四, applies bold, collapses the
selection to the right, types 五六 and toggles bold off on just 五六. It
checks selection, undo and redo before sending `一二**三四**五六`.
`bold_middle` splits and rejoins a run from the middle and both ends.

The `suggestions` case checks that the slash and file menus appear beside
the caret inside the expanded field in light and dark themes at 780 × 580
and 1080 × 760. It clicks a command, scrolls the draft by inserting lines,
verifies the file menu flips above the caret and accepts the temporary
project's README using Tab.

## Conversation and recovery scenarios

| Case | Client | What it checks |
| --- | --- | --- |
| `auto_compact` | Both | After eight exchanges the provider reports 90,005 tokens in a 100,000-token window. The app crosses its 80% threshold, requests a summary with tools disabled and archives the original turns. The next request uses the summary and the new question. |
| `outline_preview` | Desktop | Hover over a turn marker and move away 12 times. Check preview visibility, reading position, list length, answer and unsent draft on each pass, then submit the draft. |
| `tool_error` | Both | Ask the real `file_read` tool for a missing project file. Check the result matches the call ID and is saved as an error. Continue with another question. |
| `provider_error` | Both | After a successful exchange return HTTP 503 with retries disabled. Check the busy message, resubmit the restored Desktop draft or retype it on TUI and verify a single successful turn. |
| `provider_retry` | Both | Return HTTP 429 once with one automatic retry enabled. Send only once, verify both requests and confirm the next turn sees the message exactly once. |

`AtLimit` injects token usage into a normal streaming response. The client
decides when to compact. This keeps the test short and deterministic. It
does not simulate elapsed hours or measure performance under sustained load.

## Where to extend the framework

- [Desktop driver](../crates/desktop/app/tests/scenarios/e2e.rs) runs the
  real Desktop view and workers in a fresh GPUI test process. For client-only
  cases use `press`, `click` and `bounds`. GPUI debug selectors require a
  debug build. The checks cover layout and event delivery. Native OS input
  methods, window management and pixel rendering remain outside this suite.
- [TUI driver](../crates/oven-cli/tests/e2e.rs) launches `oven tui` through
  [portable-pty](https://docs.rs/portable-pty/latest/portable_pty/).
  The [terminal helper](../crates/oven-cli/tests/support/terminal.rs)
  reconstructs each screen with [vt100](https://docs.rs/vt100/latest/vt100/).
  A timeout reports the pending match, process status and last screen.
- [Local provider](../tests/e2e/fixture.rs) binds an ephemeral loopback port
  in each test and serves Chat Completions SSE. It verifies the number of
  requests, ordered non-system history on every turn and the single saved
  JSONL session, including the archived page after compaction.
  Use the existing [Desktop model fixture](../crates/desktop/app/tests/common/model.rs)
  for gated streaming and images.

## Design choices

[Playwright's testing guidance](https://playwright.dev/docs/best-practices)
motivates isolated state, checks on observable behavior and control over
third-party responses. [Textual's Pilot](https://textual.textualize.io/guide/testing/)
shows how small methods for keys and clicks keep headless scenarios readable.
Here each case gets a temporary home, project, configuration and model.
Inputs are sent once. Drivers wait for focus, screen updates or completed
turns with deadlines. Keep side effects out of polling predicates.

Rust lets both drivers use the repository's existing test infrastructure.
The [xtask runner](../xtask/src/e2e.rs) selects Cargo targets and checks
the outer test result. It is excluded from the default CLI build.
A separate UI automation service would need a process lifecycle and a new control interface. In this
design the model server and drivers live in test processes, the CLI additions
are dev dependencies and the extra Desktop selectors compile only in tests.
