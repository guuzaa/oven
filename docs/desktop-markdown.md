# Desktop Markdown editing

The editable document is a Markdown string plus indexed attachments. The
editor collects a page of nested source ranges as it parses Markdown, then
splits the page into non-overlapping sections for GPUI. The same block
index supplies list boundaries for indentation and top-level boundaries
for paginating long replies. The transcript keeps its own read-only styles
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

- In compact chat, paste a long log and open its preview. Expand the composer and paste the same text to edit it directly.
- In rich mode type `[]` and a space. Undo the conversion, redo it, type a task, and press Enter in expanded mode to continue. Tab and Shift+Tab change list depth. Backspace at the start of the content removes formatting.
- In expanded mode type three backticks followed by a language and press Enter. Edit inside the fence. Switch to source and check the delimiters. Source mode keeps typed characters literal.
- Select across a heading, a list, code and an attachment. Check copying, undo, and sending with Cmd/Ctrl+Enter. Compact Enter still sends, and Shift+Enter inserts a literal line break.
