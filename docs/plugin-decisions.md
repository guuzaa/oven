# Oven plugin decisions

## D30. Use QuickJS for the first plugin release

On December 17, 2026, we chose QuickJS as the only scripting engine for Oven v0.3.0. Plugins, runtime profiles, commands and built-in tools use JavaScript through `rquickjs 0.15.0`. The Rust host handles permissions and cancellation. Anyone who tried the Lua prototype needs to [port their scripts to JavaScript](quickjs.md).

Supporting both engines would have required maintaining two sets of APIs, scripts and tests. QuickJS also produced the smallest executables in our comparison. Workflows that call the host frequently took longer with QuickJS. The CLI and desktop app launch a separate worker process for each enabled external plugin.

### Measurements

In the [dual-engine experiment](https://github.com/guuzaa/oven/blob/401731b8d7b562fc8fb06d6ae61a2adabc3c7f45/docs/quickjs-samples.json), a workflow with 15 host requests took 1.81 ms with QuickJS and 1.56 ms with Lua at the median, a 16% increase. With 32 instances loaded, the QuickJS process used about 6 MiB more resident memory. Track both host call latency and resident memory after repeated load and unload cycles.

We built the CLI and desktop app on macOS arm64 with Rust 1.100.1 using `cargo build --offline --locked --release -p oven-cli -p oven-desktop`. The size differences include changes to scripts, dependencies and host code.

| Build | CLI (bytes) | Desktop (bytes) |
| --- | ---: | ---: |
| Lua (`30dff497`) | 36,660,816 | 46,410,720 |
| Lua and QuickJS | 38,139,280 | 47,872,736 |
| QuickJS | 36,096,832 | 45,798,432 |

After removing Lua, we ran `cargo bench --offline --locked -p oven-app --bench profile_js`. This run had no Lua control.

| QuickJS workload | p50 | p95 |
| --- | ---: | ---: |
| 15 host requests | 2.48 ms | 2.71 ms |
| Three plugin review cycles | 0.28 ms | 0.40 ms |

### Repeating the checks

The `compare` example runs QuickJS in process with a dedicated thread per instance. Run `cargo run --release -p oven-js --example compare -- js 32` to measure loading and invocation costs for 32 instances. Replace `32` with `recovery` to time cancellation through the first successful reply from a fresh worker. This mode also reports memory use across repeated load and unload cycles.

For a macOS startup comparison, build the release binaries in each checkout and run the following command in both.

```sh
cargo build --release --locked -p oven-app --bench profile_session \
  --message-format=json-render-diagnostics > target/release/profile_session.jsonl
```

Then run `python3 scripts/profile-plugins.py BASE_RELEASE target/release`, replacing `BASE_RELEASE` with the other checkout’s release directory.

## Lua prototype (D01–D29)

The [original decisions](https://github.com/guuzaa/oven/blob/30dff4977ba297da8994f4da720dd71f7debc14a/docs/plugin-decisions.md) and [development report](https://github.com/guuzaa/oven/blob/30dff4977ba297da8994f4da720dd71f7debc14a/docs/plugin-work-report.md) are archived with the corresponding source and tests in commit `30dff497`.
