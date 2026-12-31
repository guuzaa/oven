# Session titles

Open **Settings → Limits & permissions** in the desktop app, or search settings
for **Session title model**. Pick **Built-in titles only** or **First message**, choose a suggested model,
or enter the full `provider/model` ID from a configured connection. Save and
start a new session. The CLI and TUI read the same user configuration.

For manual configuration, put one value at the root of `~/.oven/config.toml`,
before any table headers. A workspace `.oven.toml` cannot select a title model.

```toml
title_model = "native"
# title_model = "off"
# title_model = "deepseek/deepseek-flash"
```

| Value | What happens on the first saved user message |
| --- | --- |
| Omitted or `native` | Request a title within a supported DeepSeek reply. Other providers keep the first-message preview. |
| `off` | Keep the preview until you rename the session. |
| `provider/model` | After a successful first turn, use the selected connection in the background. If it is the same native DeepSeek model, use the original reply. |

## Privacy, cost and fallback

A separate model receives up to 600 Unicode characters from the start of the
first user text and a fixed naming instruction. Text you paste can include
sensitive information. Oven sends no attachments, tools, previous turns,
assistant output or additional project files in this request. Choose a trusted
connection. It may charge for input, output and retries. The app reuses the
configured router, key, retry policy and timeout, capped at 15 seconds for the
whole job and 128 output tokens per request. Further turns can run while it waits.

Native title capture is limited to the built-in DeepSeek provider on
`https://api.deepseek.com` or its `/v1` endpoint. The transport recognizes
Chat Completions and Responses metadata in both streaming and complete replies.
The server may hold its final response event for up to five seconds. DeepSeek
lists no separate charge for this title. [DeepSeek conversation titles](https://api-docs.deepseek.com/zh-cn/guides/conversation_title/)

The title is saved as session metadata. Missing, malformed, overly long or
multiline output keeps the preview. Failed title generation does not change
the conversation or automatically send it elsewhere. Renaming a session,
including removing a title, wins over a pending suggestion. Clearing, rewinding
or closing a session cancels the outstanding job. Results are bound to the
original session ID, so switching to a different chat cannot rename that chat.
Existing sessions are not backfilled.

## Design and verification

The alternatives for automatic naming were a second model request on every chat, a local
heuristic and provider metadata with an optional background request. The first adds cost
and sends the user's message again. The second has no network cost and gives predictable
fallback text. Combining the existing first-message preview with optional generation
keeps that fallback and requires no startup task. A single bounded job per enabled new
session uses the existing router, Tokio runtime and session writer. It requires no new
dependency or on-disk index. A provider title arrives on the original request.

An initial local debug build of `oven --version` was 152,706,376 bytes on macOS arm64.
The median of 21 launches with an empty HOME was 8.33 ms and the peak child RSS was
11,304,960 bytes. This measures process startup only. It excludes session opening and
provider latency. A subsequent local debug build measured 149,466,664 bytes,
10.93 ms and 11,239,424 bytes under the same command. These measurements include
other workspace changes and concurrent builds. They cannot isolate the cost
of the title feature.

Regression tests use a controlled mock provider to keep title generation
pending while another prompt completes. They verify cancellation on a rename,
manual removal, clear and shutdown. Transport tests cover both wire formats
and the refusal to add native metadata to custom gateways. Desktop settings
tests edit the field by keyboard and preserve unrelated configuration content.
