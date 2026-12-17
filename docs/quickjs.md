# Try JavaScript in Oven

Both clients embed QuickJS. JavaScript is the only bundled scripting language. Plugins work without a runtime configuration. The optional `runtime.js` profile belongs in the user file `~/.oven/config.toml`. Workspace configuration cannot supply executable code. `OVEN_NO_PLUGINS=1` skips user scripts and external plugins. It leaves the selected built-ins enabled.

## Try a plugin

Copy [review.js](../examples/plugins/review.js) into `~/.oven/plugins/` or `.oven/plugins/` in a workspace. Run `/plugins reload`, inspect the source, then use `/plugins enable review <digest-prefix>` with the first 12 characters of the displayed digest. Try `/review main.rs`. Changes to the source require a new approval. JS approvals and persistent data have a separate runtime namespace.

The JS backend discovers single `.js` files up to 256 KiB. It also supports [directory packages and Markdown prompts](plugins.md#packages-and-changes). Bundle dependencies yourself into one script. There is no Node.js environment, package installer, ES module loader or TypeScript transpiler.

Follow the [plugin protocol](plugins.md) for capabilities and [hook timing](hooks.md). Declare permissions in leading `//` comments. Registration runs synchronously. Tool callbacks receive `(args, ctx)`. Commands and hooks receive `(ctx, args)`. The JS names are `registerTool`, `registerCommand`, `registerPrompt`, `callTool` and `on`. See [the plugin declarations](../runtime/types/oven.d.ts) and [the bundled loop](../runtime/commands/loop.js).

```js
// @plugin preview
// @api 1
// @capabilities tool, fs
oven.registerTool({
  name: "preview",
  parameters: {type:"object",properties:{path:{type:"string"}},required:["path"]},
  async execute({path}) {
    return (await oven.fs.read(path, {limit: 10})).lines.join("");
  }
});
```

Await every host request. The worker blocks until the Rust caller replies, so requests from the same instance are sequential. Pending jobs after the callback can disable the instance. An unresolved Promise without runnable jobs fails. Use JSON-compatible values and strings for integers beyond the safe JS range. The bridge uses JSON serialization, including its handling of undefined values, non-finite numbers and cyclic objects.

## Customize the profile

Add the following section to your user configuration. Profile scripts and external plugins have different APIs. Use [profile.d.ts](../runtime/types/profile.d.ts) separately from the plugin declarations in your editor.

```toml
[runtime]
js = '''
oven.registerTool({
  name: "head",
  description: "Read the first ten lines.",
  parameters: {
    type: "object",
    properties: {path: {type: "string"}},
    required: ["path"]
  },
  operations: ["fs.read"],
  async execute({path}) {
    return (await oven.fs.read(path, {limit: 10})).lines.join("");
  }
});
'''
```

Profile tools declare operations in advance. The existing Rust checks for disabled tools, operation permissions and workspace access apply. A profile callback starts in a fresh VM, so keep top-level declarations deterministic. Direct bindings such as `execute: oven.fs.read` inherit their schema and permissions and can customize output with `render(data)`.

## Limits and compatibility

The CLI and desktop client launch one child process per external plugin. Each child owns a dedicated thread and QuickJS runtime with an 8 MiB engine heap limit, a 512 KiB JS stack limit and a queue of 16 calls. The external callback timeout is two seconds including host waits. A profile execution excludes time waiting for host replies. The maximum is 32 requests per invocation. The interrupt handler checks time and cancellation. The parent enforces the deadline independently and terminates an unresponsive child. Cancelling a running callback can also stop its worker. In library hosts, call `oven_app::init_plugin_processes()` before parsing arguments or starting the runtime to enable the same worker protocol. Without this entry point the library uses in-process threads. Profile scripts run in process. Rust buffers and thread stacks are additional memory costs. Review plugins before approval.

Only bundled scripts reuse a trusted VM per blocking worker, with a 256 MiB engine limit for large snapshots.
