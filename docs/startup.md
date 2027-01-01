# Local session startup

The CLI and desktop app start the same local server on demand. Measure through the first usable session snapshot, including config, memory, plugins and the model limits used by the router. A listening socket alone does not make a session ready.

## Options and expected costs

| Change | Startup | Resident memory | Binary size | User steps |
| --- | --- | --- | --- | --- |
| Keep a server resident | Saves process launch on subsequent opens only | Keeps a runtime and catalog after exit | Needs idle lifetime management | Changes shutdown and upgrade behavior |
| Decode the current cache directly and overlap it with session setup | Reduces JSON work and lets directory clients connect immediately | Replaces the intermediate JSON tree with a bounded input buffer | Reuses serde_json and Tokio | Same cache and commands |
| Overlap catalog reads with desktop connection and TUI rendering, and omit the unused desktop agent builder | Removes serial work in both frontends | Avoids a second set of desktop tool declarations | No new libraries | Same model picker and workspace |
| Generate bundled tool metadata with QuickJS during the build | Avoid compiling the tool bundle on every session thread before its first turn | Defers the preview VM until first use | Adds embedded JSON and a build-time QuickJS dependency | Custom roles still run the original configuration callback |
| Detach the Unix server at the start of its own entry point | Allows the standard library to use posix_spawn | Avoids forking a populated GUI process | Reuses libc | Same on-demand launch and exit |

Keep the on-demand lifetime. A session must wait for its server catalog before creating the router. Directory subscriptions need no model metadata.

## Reproduction

Run both commands on the same machine and revision pair with the same model snapshot. The second command needs a previously downloaded snapshot.

```sh
cargo bench --offline --locked -p oven-server --bench startup
OVEN_BENCH_CACHE="$HOME/.oven/cache/models-v1.json" cargo bench --offline --locked -p oven-server --bench startup
```

Each of 21 samples creates a private home and project with a loopback provider. The first measurement starts the server and receives its directory. A new session then opens on that server, and a second client joins it read-only. After shutdown, the cold open measurement starts at entry to `oven_client::open` with no running server and ends with a writable session. It includes server process launch and excludes frontend process launch, drawing and model requests. The OS file cache is left intact.

### End-to-end checks

On macOS or Linux, measure TUI startup and process memory with
`profile-sessions.py` and streaming latency with `profile-stream.py`.
Run `profile-window.py` in a graphical session to time a full Desktop
`--window-check` cycle, including shutdown.

```sh
cargo build --release --locked -p oven-cli -p oven-desktop
python3 scripts/profile-sessions.py target/release
python3 scripts/profile-stream.py target/release
python3 scripts/profile-window.py target/release
```

For shared sessions, add `--handoff` to `profile-sessions.py` to check promotion
after a client crashes. With `--takeover`, `profile-stream.py` checks replay,
cancellation of the original Workspace stream and a fresh request from the
promoted terminal. With `--grace`, it checks that the interactive stream closes
and the session leaves the directory promptly after the last client disconnects.
The 60-second grace period applies to work that remains active after disconnect,
such as explicitly unattended turns.

## macOS arm64 measurements

The control used commit `23b1eb75` with the same benchmark added. Both builds used Rust 1.100.1 and the workspace release profile. Each pair gives p50 and p95 in milliseconds. The cached runs used the same 2,094,792-byte local snapshot.

| Measurement | Cache | Before (p50 / p95) | After (p50 / p95) |
| --- | --- | ---: | ---: |
| Server launch to first directory | Present | 18.487 / 20.149 | 6.553 / 7.311 |
| First session immediately after directory | Present | 4.073 / 4.433 | 5.475 / 5.735 |
| Join a live session | Present | 0.114 / 0.135 | 0.120 / 0.139 |
| Cold open to writable session | Present | 23.735 / 25.517 | 12.532 / 13.864 |
| Server launch to first directory | Absent | 7.780 / 8.715 | 6.804 / 8.322 |
| First session immediately after directory | Absent | 4.438 / 4.738 | 2.990 / 3.328 |
| Join a live session | Absent | 0.115 / 0.124 | 0.113 / 0.150 |
| Cold open to writable session | Absent | 12.902 / 14.062 | 10.169 / 10.757 |

The directory now arrives while the disk cache is loading. Opening a session immediately after that response can spend part of its own interval waiting for the catalog. The independent cold open includes both stages and is the primary comparison. A 100× improvement on the cached control would require 0.237 ms, well below the measured 6.553 ms to launch and reach the directory alone.

To check the terminal, build `cargo build --release --locked --offline -p oven-cli` in each checkout. Start `oven` in a 100-column, 32-row pseudo-terminal using the same isolated home, project and provider configuration as the benchmark. Measure from spawning the process until `gpt-4.1` appears in its status bar. Send Ctrl+C and wait for the server PID file to disappear between launches. These timings include frontend startup. They exclude terminal emulator rendering and GPU presentation.

| Terminal startup | Before (p50 / p95) | After (p50 / p95) |
| --- | ---: | ---: |
| With model cache | 54.154 / 58.308 | 30.526 / 33.682 |
| Without model cache | 31.245 / 34.853 | 28.126 / 34.871 |

The release CLI measured 41,209,008 bytes before and 41,207,904 bytes after. The terminal harness reported peak child RSS of 24,035,328 and 17,711,104 bytes respectively across its runs, using macOS `getrusage(RUSAGE_CHILDREN)`. That statistic does not sum the memory used by both processes. Desktop startup runs the connection in parallel with the frontend cache load. These timings do not include a native desktop window.

## Desktop comparison on the landing page

By default the script uses both macOS app bundles in `/Applications`. Set
`OVEN_APP` to the absolute path of a local release build to test that bundle.
The standalone `dsh` launcher has its own version. The comparison reads each app's
`CFBundleShortVersionString` and measures desktop launches only.

The 2027-01-01 run used the [Oven v0.4.6 macOS arm64 release](https://github.com/guuzaa/oven/releases/download/v0.4.6/Oven-macOS-arm64.zip)
and DeepSeek Harness 0.4.0-rc.2 from `/Applications` on an Apple M3 Max with
36 GiB of RAM and macOS 27.2. `OVEN_APP` pointed to the unmodified, extracted
`Oven.app`. Each snapshot included two Oven processes (Desktop and its server)
or six DeepSeek Harness processes.

| Approach | Startup | Resident memory | Artifact size | User steps |
| --- | --- | --- | --- | --- |
| App-specific timing hooks | Can identify internal readiness in Oven only | Instrumentation runs inside the app | Requires a custom build | Rebuild before testing |
| External window polling and process snapshot | Adds polling uncertainty but uses one endpoint for both apps | Includes helpers, shared pages may count twice | No change to either binary | Run one Swift script on a logged-in Mac |

Quit both apps, leave the display awake and avoid other work during the test.
Use the macOS command line tools from the repository root. The test opens real
windows and leaves normal startup work, including update checks, enabled.

```sh
report=$(mktemp) &&
  swift scripts/benchmark-desktop.swift > "$report" &&
  cp "$report" web/src/data/desktop.json &&
  (cd web && pnpm test && pnpm build)
```

The script runs each bundle executable directly with a separate temporary
home and no account, project or prompt. One unmeasured launch per app initializes
its profile. Twelve paired rounds alternate which app goes first, with only
one app running at a time. Profiles and OS file caches persist between runs.
Each profile uses a short path under `/private/tmp` so the local socket fits
within the macOS path limit. After each Oven snapshot the script stops the
desktop process and runs the bundled `oven stop-server` with the test profile.
Both the UI and the server start fresh each time. The script waits for all
sampled processes to exit before launching the next app. A timeout invalidates
the run. No measured samples are discarded.

- **Process cold start** runs from just before launching the executable until
  WindowServer reports a visible, nontransparent, normal-layer window owned
  by the new PID, at least 400 × 300 points. Polls sleep 5 ms between checks.
  This includes welcome screens and does not verify painted content, an
  interactive composer or a model response.
- **Idle RSS** is a single snapshot five seconds after window detection.
  Sum `ps` RSS in KiB across the main PID, its descendants and any Oven server
  identified by the isolated profile's PID file, counting each PID once.
  It is neither peak usage nor unique physical memory. Shared pages can appear
  in several processes and unrelated system services are excluded.

Astro derives the medians and relative changes from the
[ordered samples](../web/src/data/desktop.json). The startup change is
`100 × (Oven median / DeepSeek Harness median − 1)`, rounded after division.
One MiB is 1,024 KiB. The startup animation lasts the displayed number of
milliseconds. The memory chart divides the DeepSeek Harness median RSS by
the Oven median RSS using the unrounded values. Each full block represents
one Oven median. The last block shows the fractional remainder.
The blocks appear one by one to illustrate the ratio. No allocation timeline is sampled.
