# Local session wire format

## Choices

| Option | Startup and streaming | Memory | Binary size | User steps |
| --- | --- | --- | --- | --- |
| JSON throughout | Small idle handshakes, repeated parsing of every delta and history field | Allocates decoded objects | Existing dependencies | No upgrade |
| Archive every protocol type | Requires adapters for dynamic plugin values, tool arguments and recursive message content | Direct reads require retaining frame buffers in both frontends | Adds generated codecs for all commands and events | Requires both peers to upgrade |
| Archive deltas and history | Targets frequent events and large restores, leaves empty startup unchanged | Borrow strings during encoding, construct the existing owned state on receipt | Adds rkyv and codecs for two payloads | Use the same build for both endpoints |

## Session protocol v5

The server sends a numeric greeting. Opening or resuming a session requires
an exact v5 match. Earlier services can ignore a project's requested
environment and join a session with broader access. The directory, commands
and environment handshake still use JSON. The update type selects the
frame format. Saved JSONL files need no migration.

`Open::SandboxStatus` asks the owner for its isolation check without sending
a directory or attaching to a session. A missing reply from an older v5
service leaves the status unknown. The `limited` environment requires support
on both ends. Never retry a rejected environment as a less restrictive one.

Optional features use the existing handshake. A client offers
`capabilities` in `Open::Session` and the server returns the intersection
in `Ready`. Missing flags are off and unknown flags are ignored. An empty
object enables no features. With a v5 peer that omits the entire object,
the legacy `supports_browser` advertisement in `Ready` still applies.
Desktop renegotiates on resume. The server sends browser requests only
after the controlling client opts in with `DesktopBrowser(true)`. A
capability never grants access or weakens an environment restriction.

## Service management v1

Installed and development builds use [separate endpoints](storage.md).
On the existing connection, a client can send `Open::Manage { version: 1 }`
after the numeric greeting. The server replies with `Unsupported` or a
`Status` containing both versions, activity counts and the `stop_if_idle`
flag. The caller may disconnect or send one `StopIfIdle` on that connection
if supported. No project, session or environment data crosses this channel.

The caller is excluded from the client count. The server checks again
when processing the stop request. Other clients, sessions or running
schedules produce `Busy`. Only `Stopped` confirms shutdown. An old service
that only sends its greeting has unknown activity.

Initial Desktop and interactive session launches serialize the greeting
and handoff. For known legacy protocols v2–v4 the client can ask the
original connection for an atomic `Open::Stop`. An explicit success
and release of the lifetime lock are both required before restarting.
Early v2 builds without a stop acknowledgement require a manual exit.
A refusal, timeout, malformed reply or newer protocol leaves the owner
in place. History lookup and reconnect never request a handoff.

For an explicit `oven stop-server`, a pre-management v5 service can close
the management request without sending any reply bytes. Only in this case
does the matching v5 client reconnect, verify the greeting again and use
the legacy atomic stop. A partial reply cannot trigger this fallback.

## Permission requests since version 3

Use the same protocol version on both ends. Each snapshot carries
`levels.permissions` with the current settings, sandbox availability,
controller epoch, grant origins and pending count. Desktop uses the startup
limits and probe status to disable unsupported choices. Missing capability
flags default to false. Only the controller receives the active request body,
grant origins and the live Full Access challenge in the permission snapshot.
The driver checks the one-use confirmation against its own 60-second deadline
and invalidates it when control changes. Observer events keep their sequence number
with a waiting notice. Replay omits request cards. The live snapshot
supplies the active card on connection.

Each `ApprovalRequested` carries an operation ID, principal, policy and
controller epochs, and a scope. The scope determines the available choices.
The client sends only `Respond` with the current request ID and one choice.
Host review issues a new ID before confirmation. A change of controller
invalidates prior IDs and origin grants. `ControllerChanged` is an internal
driver message and cannot be decoded from a client. `SubmitHeadless` disables
interaction for a single input, including when the input waits in the queue.

## Error compatibility

Each client that understands structured rejections sets `structured_errors: true`
on every `Open::Session`, including resume. This adds 25 bytes to the compact
JSON request and uses the existing handshake. The error flag does not relax the protocol version check.

| Failure | Client opted in | Missing or false flag |
| --- | --- | --- |
| Session attach before `Ready` | `Rejected({code, message})` | `Error(message)` |
| Outstanding command | `Rejected({code, message})` | `Reply(Err(message))` |

New clients accept both forms. A fatal transport failure can still arrive as
`Error(message)`. If the connection breaks before acknowledgement, check the
session for the result before submitting again. The client never replays the
pending command on reconnect.

`AgentError`, `Error` events and `ImagesRejected` events keep their message
and add an optional snake_case `code`. Older readers ignore the field. New
readers recognize the exact, redacted `CREDENTIAL_REJECTED` value sent by
older servers when `code` is absent. All other missing codes and all
unrecognized codes map to `Unknown`. Readers discard the unclassified
remote diagnostic and use a localized fallback for the operation.
This also applies to legacy string rejections. Authentication rejections
discard the provider response body. A typed `session_closing` rejection can
retry the opening handshake. Error text never triggers a retry.

## Frame layout

Every frame starts with a four-byte big-endian payload length. A single frame carries up to 64 MiB. An update starts with JSON or one of the following tags.

| First byte | Payload after the tag |
| --- | --- |
| `0x01` | An archived delta with sequence, agent, turn, timestamp, elapsed time, event kind and text. Tool stdout and stderr also carry the call ID. |
| `0x02` | A four-byte big-endian JSON length, the JSON update with an empty history, then an archived vector of history entries. |
| `0x03` | A four-byte big-endian count of history entries to reuse, then a snapshot containing the new entries. |
| `0x04` | A four-byte big-endian total payload size, followed outside the manifest frame by length-prefixed chunks. |

Each connection keeps its last full history. An append must match the session ID and the complete cached prefix length. Edits, rewinds and session replacements send a fresh snapshot. Updates larger than 64 MiB and up to 512 MiB use a manifest and 64 MiB chunks, with a shorter final chunk if needed. The receiver reassembles the update before decoding it. Draft bytes follow all chunks and have a separate 64 MiB limit.

Only `Ready` and `State` with a nonempty replacement history use the snapshot frame. Unchanged history, empty sessions, live replay metadata and control events keep their JSON representation. Text, thinking and single-text tool results are stored directly in the history archive. Complex blocks use JSON within the archive to preserve raw arguments, image references and nested content. Draft image bytes still follow the frame in metadata order.

The payload codecs live in [oven-proto](../crates/oven-proto/src/codec/mod.rs). The field order and enum variants of the archived structs are part of the format. `encode_update` appends to the transport buffer and `decode_update` takes a payload slice without the frame header. [oven-client](../crates/oven-client/src/wire.rs) handles the length prefix, asynchronous I/O and draft attachments for both endpoints.

The optional `turn_changes` map in the JSON state associates message
indices in the reconstructed history with saved workspace change summaries.
Its keys stay absolute in an append frame. The summary's `message_count`
includes the final message and any inputs delivered during the execution.
Subtracting this count from the exclusive end index locates the beginning
of the turn. Older records without the field use the previous display
boundaries. When a rewind or branch cuts through a measured turn, the
last retained message carries `truncated: true` and the retained message
count. This marker has no asset ID or file details. Clients can display
tool edits in that span but must disable undo for them.
A receiver reuses the existing map for `same_history` updates
and keeps it when a page replaces just the message bodies. Persistent sessions carry asset IDs, while ephemeral
sessions can include files inline. The history archive layout is unchanged.

Both endpoints use little-endian, unaligned rkyv archives with 32-bit relative pointers. The receiver checks the frame bounds, validates the archive with `rkyv::access` and builds owned application objects so the frontend can release the input buffer. No archive bytes are persisted.

## Measurement

Run the in-memory comparison with the release profile.

```sh
cargo test --offline --locked --release -p oven-client --lib measure_update_round_trip -- --ignored --nocapture
```

Each sample sends an update to an in-memory byte buffer and reads it back through the client. The timing includes cloning the update, framing, copying, validation and rebuilding owned values. It excludes socket scheduling, disk reads, model inference and UI rendering. The table reports median time per update over nine batches. Each batch sends 10,000 text deltas or 20 snapshots. The 1,000-message fixture repeats a user prompt, a tool call, its output and a text reply.

| Update | JSON frame | rkyv frame | JSON time | rkyv time | Speedup |
| --- | ---: | ---: | ---: | ---: | ---: |
| Text delta | 201 B | 74 B | 779 ns | 151 ns | 5.16× |
| 1,000-message snapshot | 518,658 B | 409,856 B | 1,152,064 ns | 336,283 ns | 3.43× |

On macOS arm64 with Rust 1.100.1 the release CLI grew from 41,207,904 bytes at `200f4f36` to 41,403,168 bytes (+0.47%). Empty sessions still use JSON. Measure [startup](startup.md) separately from these codec timings.

To exercise a running server, build the CLI and Desktop and run `python3 scripts/profile-stream.py target/release -n 5 --takeover`. This checks replay, cancellation of the previous interactive Workspace stream and a new turn from the promoted terminal. Use `--grace` to check the v5 greeting, stream cancellation and removal from the directory after the last controller disconnects.
