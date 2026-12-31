# Desktop Markdown editing

## Session pages

A [session page](../crates/desktop/app/src/model/page.rs) is an ordered list of [blocks](../crates/desktop/app/src/model/history.rs). Each user submission starts an input page. Text blocks from the same user message stay together. The following response page includes thinking, tool calls, questions, replies and assistant output up to the next submission. A stopped reply stays in its response. Unsent edits stay in the composer.

The model borrows blocks from history and live output. It can join a response across the two buffers and reconstruct the same pages on replay. Copy, export and branch use original message indices and source blocks. For example, a prompt followed by a long table and a code sample occupies two logical pages even when the table spans many [render slices](../crates/desktop/app/src/desktop/session/activity/slices.rs). A repeated table heading only appears once in an export.

Long answers stay open as you scroll. Hover over a turn marker to see the
question and a short Markdown preview of the answer. The preview uses the
text already loaded in the session and leaves your reading position and
selection in place. It shows image descriptions and up to three rows and
four columns of a table. Click the marker to read the full turn.

### Images in tables

In an answer, each cell with an image gets a **View** button. The
[Markdown parser](../crates/desktop/app/src/desktop/view/markdown.rs) keeps
the descriptions in the cell text and records the image sources and text
ranges for rows containing images. This preserves selection offsets for
surrounding text and links. The [preview](../crates/desktop/app/src/desktop/session/images/row.rs)
loads the selected image on demand. Its arrows follow the images in that row
from left to right, including multiple images in one cell. A repeated header
is a separate row. See [visual results](visual-results/README.md) for examples.

## Quoting answers and asking on the side

Select text in a saved answer. The yellow selection offers **Quote**, **Ask on
the side** and **Copy**. Quote inserts a chip at the caret. Sending it preserves
a blue mark on the source and the quoted passage in the submitted message.

Ask on the side opens a separate conversation in the same workspace. The
first submission includes the selected excerpt. The parent draft and transcript
stay unchanged. Use **Back to parent chat** to return to the passage. Narrow
windows place the excerpt above the chat. After sending, the workspace tree
keeps the child under its parent. A child can quote its own answers and cannot
start another side chat. If link loading times out, you can still read and
send messages. The side chat action stays hidden until Oven can verify the
parent relationship. Switch away and back to retry. See [chat link storage](chat-links.md)
for timing, recovery and deletion behavior.

## Editing and rendering

The editable document is a Markdown string plus indexed attachments. The
editor builds an `oven_editor::MarkdownIndex` of nested source ranges as it parses Markdown, then
splits that index into non-overlapping sections for GPUI. The same block
index supplies list boundaries for indentation and top-level boundaries
for paginating long replies. The transcript uses `RenderBlock` for read-only styles
and table selection logic.

A single styled string would minimize allocations but limit independent
block layout. A second mutable document tree would need synchronization
with the draft, inline items and undo stack. Using Quiet's full editor would
also require adapting its GPUI patches and note storage.

The index is transient and adds no startup initialization or dependencies.
Each indexed block stores its source range, kind and depth. Plain prose
shares a text layout. Headings, list items, quotes and code can each use
their own layout. Only the display projection contains the space reserved
for attachment cards. Text edits, selection, undo and sending use the
original byte offsets.

## Local measurement

On Apple Silicon, a release build took a median of 0.55 ms over 51 runs
to clone a 45,500-byte draft, build its presentation and split it into
sections. The sample repeated a Chinese heading, a paragraph with bold
and inline code, a task, a bullet and a Rust fence 500 times. The block
vector reserved 128 KiB for 3,000 entries. These measurements exclude GPUI
layout and painting. The editor still parses the whole draft on edits.

## Walkthrough

- In the compact composer, paste a long log and open its preview. Expand the composer and paste the same text to edit it directly.
- In rich mode type `[]` and a space. Undo the conversion, redo it, type a task, and press Enter in expanded mode to continue. Tab and Shift+Tab change list depth. Backspace at the start of the content removes formatting.
- In expanded mode type three backticks followed by a language and press Enter. Edit inside the fence. Switch to source and check the delimiters. Source mode keeps typed characters literal.
- Select across a heading, a list, code and an attachment. Check copying, undo, and sending with Cmd/Ctrl+Enter. Compact Enter still sends, and Shift+Enter inserts a literal line break.
