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
