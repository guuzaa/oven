# Local storage

Oven links SQLite through `rusqlite` with the bundled engine. The CLI, server
and Desktop use the same schema. No database daemon or setup command is needed.

## What to back up

| Location under `~/.oven` | Contents |
| --- | --- |
| `state.db` | Recent sessions by project, Desktop projects, pins and [chat links](chat-links.md), memory statistics, session plugin versions, schedules, run history and plugin values |
| `dev/state.db` | Development schedules and their run history |
| `index.db` | Rebuildable session previews, trace run summaries and usage events |
| `sessions/` | Authoritative conversation JSONL, attachments, turn changes and writer locks |
| `traces/` | Authoritative session traces and temporary runs |
| `memory/`, `skills/`, `plugins/` | Editable notes and extensions |
| `plugin-grants/`, `plugin-descriptions/` | Local authorization and review data |

Installed builds use `~/.oven/run` for the session endpoint, Desktop forwarding,
PID and locks. Debug builds use `~/.oven/dev`. Each service recovers and runs
only its own schedules. The Desktop also tracks missed runs separately. Keep
`dev/state.db` when backing up development tasks. Both builds use the existing
settings, project choices and session files, including the per-session writer
lock. Close a conversation in one build before editing it in the other.

For optimized development builds use
`cargo build --release -p oven-cli -p oven-desktop --features oven-client/dev-runtime`.
Build the CLI and Desktop together so they use the same service. A normal
`--release` build uses the installed channel. No existing schedule is copied
between channels.

Keep each session's `.assets` directory with its JSONL file. The optional
`turn_changes` record stores counts for the preceding message. Files under
`.assets/changes/` hold relative paths, change counts and optional diff
previews. Previews can contain private source code. For verified edits,
Oven also stores a fingerprint of the final file and undo draft.
Archived segments, branches and sessions created by adding the first image
to an older session keep independent references to the change details.
Restoring only the JSONL preserves the counts but loses the file list,
previews and undo fingerprints.

Keep the TOML files, workspace memory and other project files with their
respective projects or user settings. Both databases can contain private
information, including prompts, paths, selected answer text or snippets of the first user message.
They use WAL mode and Unix creation mode 0600. Back up the entire home with
Oven and its server stopped. Preserve any WAL files alongside the databases.

## Upgrade and recovery

1. Stop older clients and the server before upgrading. Save a copy of
   `~/.oven` if you may need to downgrade.
2. Use Oven normally. The first access to each feature imports the relevant
   files below. The data and its import marker commit together. Import of
   one workspace or plugin does not require opening unrelated ones.
3. Verify recent projects, pinned chats, `oven --continue`, memory statistics,
   scheduled tasks and plugin keys. Existing files remain as backups. The
   new version only updates SQLite after migration.

| Legacy file | Import unit |
| --- | --- |
| `sessions/cwd_latest.json` | All recent project mappings |
| `desktop-projects.json`, `desktop-pins.json` | Each list independently |
| `memory-stats/` and older `memory/.stats/` | User or workspace scope, preferring newer counts and retaining pins from either location |
| `sessions/<id>.plugins.json` | One session, for version warnings only |
| `schedules.json` | Tasks and the last known run for each task |
| `plugin-data/*.json` | One workspace or global namespace |

A failed import rolls back its marker. Repair the source file and retry.
After a successful import, editing or clearing old files has no effect.
Running old and new versions against one home can diverge, including
running a scheduled task twice. Downgrading requires restoring the backup
and loses newer SQLite changes. Check outstanding tasks before restarting.

Do not delete `state.db` to recover a cache. A missing state database can
cause stale files to be imported again. Newer schema versions are refused.
For an unreadable index, queries can still scan JSONL. With Oven stopped,
move `index.db` and its WAL and SHM files aside together to force a rebuild.

## Consistency and cost

File metadata is checked on each indexed query. Unchanged files skip JSON
decoding. A modified file replaces all of its derived rows in one transaction.
Deleting or pruning a trace removes its usage from the next report. The time
windows roll at query time. A title edit preserves the activity timestamp
and also invalidates the cached preview. Project deletion always checks the
source headers and writer locks. Filesystem operations and SQLite commits
have separate crash boundaries.

The first query pays the cost of building the index. Subsequent queries still
enumerate the directory, which lets externally copied files appear. An
all-SQLite design could skip those checks but would require migrating
conversation formats, recovery and attachment handling. Retaining the old
file scans would avoid the SQLite dependency and its binary size cost.

Run `cargo test --offline -p oven-app --lib compare_scans -- --ignored --nocapture`
to compare the original scan with indexed lookups using temporary sessions.
See [startup measurements](startup.md) for the CLI and server harnesses.

### Local measurements

On macOS with Rust 1.100.1, the release CLI built from `14b849a5` and the
SQLite build used the same release profile. The PTY harness
`python3 scripts/profile-sessions.py <release-dir> -n 20` uses a fresh home
and an empty conversation per sample. It measures ordinary startup without
a legacy import. Latency and RSS cells show p50 / p95.

| Measurement | Before | SQLite |
| --- | ---: | ---: |
| Cold terminal, ms | 19.54 / 21.90 | 20.67 / 24.68 |
| Warm second terminal, ms | 7.78 / 8.93 | 7.98 / 9.08 |
| Single terminal and server RSS, MiB | 30.03 / 30.09 | 30.20 / 30.30 |
| CLI bytes | 43,042,512 | 44,867,472 |

The separate session benchmark used a debug build, one temporary workspace,
a metadata line and a short prompt per file. It returned every row. The
first build is a single observation. The scan and repeated queries report
medians of 11 runs with the OS cache left intact.

| Sessions | First index build | Original scan | Repeated indexed query |
| ---: | ---: | ---: | ---: |
| 1,000 | 82 ms | 53 ms | 11 ms |
| 10,000 | 1,157 ms | 659 ms | 131 ms |

The timings exclude Desktop rendering. The first build can be slower than
a scan. Subsequent queries benefit from reusing previews, especially for
large directories. Results vary with filesystem and workload.

## Desktop disk usage

Open **Settings → Disk usage** to see the total file size under `~/.oven`
and each category's share. Refresh to include recent changes. Sizes are
logical file lengths, so compression, hard links and filesystem allocation
can make free-space changes differ. Linked directories and files are skipped.
Workspace files outside this directory are excluded.

**Configuration** counts `config.toml`, `desktop-layout.toml` and
`keybindings.toml` at the root of `~/.oven`. **Command-line tools** counts
files under `~/.oven/bin/`. Cleanup preserves both categories.

Choose **Clean up** beside the model catalog cache and rotated logs, or
separately beside completed temporary runs. Review the size and confirm.
Deleting temporary runs also removes their contributions to future usage
reports. Sessions, attachments, session traces, databases, settings, notes,
extensions, active logs and update packages are preserved.

A background scan on entry avoids a startup walk and a persistent inventory.
It keeps category totals and metadata for cleanup candidates. This trades
a short wait on opening the page for fresh results without a file watcher.
Native GPUI bars reuse the theme and controls without adding a chart library
to the desktop binary.
