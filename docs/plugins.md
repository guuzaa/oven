# JavaScript plugins in Oven

Oven v0.3.0 embeds QuickJS in the CLI and desktop app. Plugins are optional and need no separate runtime.

See [JavaScript types and offline tests](runtime.md#test-javascript-tools) for editor completion and fixture-based testing. See [runtime profiles](runtime.md) to change the built-in tools, modes, roles and prompt.

## Try a review command

1. Copy [review.js](../examples/plugins/review.js) into `~/.oven/plugins/`. For a project, use `.oven/plugins/` at the workspace root. If Oven is running, enter `/plugins reload`.
2. Run `/plugins inspect review`. Check the file path, requested capabilities and source. On desktop select **Approve and enable**. In the terminal, leave the composer empty and press **Ctrl+Y** to fill in the displayed `/plugins enable review <digest>` command. Press **Enter** to confirm.
3. Run `/review focus on error handling`. The command adds review guidance for this turn. The user input stays in history. Future turns omit the extra guidance.
4. Run `/plugins disable review` to stop the plugin and revoke local approval for this version.

To test the [review command](../examples/js-tests/commands.json) with and without arguments before installing it, run this from the repository root. The runner uses the embedded JavaScript VM and needs no model or API key.

```sh
cargo run --locked -p oven-js --example js_test -- examples/js-tests/commands.json
```

Use `/plugins` to list plugins and `/plugins close` to dismiss the inspector. Set `OVEN_NO_PLUGINS=1` **before launch** to skip external plugins and the user profile JavaScript script. The bundled `/loop` remains available with the default profile. To uninstall a plugin, disable it, remove its files and reload. Each running client owns its own session. Run `/plugins reload` in other open clients to apply revocations. A reload checks existing approvals even if another plugin fails discovery.

Only approve code you trust. A plugin can influence model requests and tool choices. A hook can receive a candidate answer or tool arguments. Each plugin worker runs with the same OS privileges as Oven. Process separation limits the impact of crashes but provides no permission sandbox. The host exposes no general file, shell or network library to JavaScript. Agent tools still use Oven’s normal permissions.

## Moving from the Lua prototype

The development builds that used Lua loaded `.lua` files. Oven v0.3.0 loads JavaScript instead. Port callbacks to [API 1](#api-1) and use [review.js](../examples/plugins/review.js) or the [directory example](../examples/plugins/review/) as a starting point. Move the old package out of the plugin directory before installing its replacement. Run `/plugins reload`, inspect the new source and approve it again. Lua approvals do not transfer.

## Recover from a stopped plugin

The CLI and desktop client start a separate process for each enabled JavaScript plugin. If a worker exits or a callback exceeds two seconds, Oven ends outstanding calls to that worker. A failed request hook stops the current turn. A failed tool gate rejects that call. Other plugins and the conversation remain available. A normal JavaScript exception can fail a callback while leaving its worker running.

When Oven detects a stopped worker, it removes the plugin’s commands, tools and hooks at the next input or turn boundary. Check `/plugins` for **worker stopped**. Run `/plugins inspect <id>` and enable the reviewed version to start a fresh instance. If you edited the files, run `/plugins reload` first. Oven keeps the existing approval across restarts unless you run `/plugins disable <id>`.

## Loop over a change goal

The default profile includes [loop.js](../runtime/commands/loop.js). Run it directly with a concrete goal and a way to verify it.

```text
/loop Fix duplicate submissions on Enter and add a regression test for repeated key events.
```

Desktop shows the round number and highlights the current stage above the composer. Text clients receive a label such as `loop · Review 4`. Subscribers receive a `phase` event with `phase` and `round` on each transition. Each cycle starts with implementation and checks. The same model then reviews the evidence in the same conversation. If a phase callback fails, the command stops. The reviewer can inspect the workspace with `glob`, `grep` and `file_read`, subject to mode and plugin restrictions.

To request another implementation cycle, the reviewer calls `loop_retry` with a concrete next action. This tool is available only during review and respects the same tool filters. A plain review answer ends the loop. Text in a reply never triggers a retry.

There is no fixed cycle count. If a retry has no successful tool calls or two consecutive reviews request the same action, the model gets a final step with tools disabled to explain the blocker. Action matching ignores differences in ASCII case and whitespace. All phases share the turn's `max_iters` budget (default 200 steps), cancellation and approval rules. At the step limit interactive users can choose to continue. Headless runs stop.

Cancel the current turn to interrupt execution. Ordinary prompts never start this workflow. Use the [runtime profile](runtime.md#bundled-commands) to disable the command or manage an older copy.

## Forge

[Forge](../examples/plugins/forge/README.md) is an installable example package for planning, implementing, verifying and reviewing multi-step changes. It registers a single `/forge` command. Use `/forge help` to discover its local and model-backed actions.

## API 1

A single JavaScript file begins with three comment lines. Names use letters, digits, hyphens and underscores.

```js
// @plugin greeting
// @api 1
// @capabilities session_start, notify

oven.on("session_start", function() {
    oven.notify("Greeting plugin ready")
})
```

Each declared capability enables the matching API. Register callbacks at load time. A duplicate name or invalid declaration fails the registration batch. Commands and templates share one namespace. Tool names must also be distinct from built-in and mounted MCP tools.

| Capability | Callback or registration |
| --- | --- |
| `command` | `oven.registerCommand` receives a name, description and `run(ctx, args)`. Return `{user_input: "..."}`. Adding `instructions: ["..."]` also requires `prompt`. |
| `prompt` | `oven.registerPrompt` takes a name and a template containing `$ARGUMENTS`. A standalone `name.md` in the plugins folder provides the same command. |
| `tool` | `oven.registerTool` takes a name, description, object schema in `parameters` and `execute(args, ctx)`. Oven checks required keys, simple property types and `additionalProperties = false`. Check other constraints in the callback. Return text or a JSON-compatible value. |
| `notify` | `oven.notify(text)` displays a brief notice. |
| `fs` | `oven.fs.read`, `oven.fs.stat` and `oven.fs.list` read through the workspace host without requiring a mounted tool. |
| `search` | `oven.search.glob` and `oven.search.grep` return structured matches. |
| `call_tool` | `oven.callTool(name, args)` requests a mounted read tool for this step. |
| `kv` | [Workspace storage](#plugin-storage) via `oven.kv`. |
| `kv_global` | Cross-workspace storage via `oven.kv.global`. Independent of workspace access. |
| `emit` | `oven.emit(name, data)` sends structured JSON to app event subscribers. |
| `status` | `oven.status(text)` sets a live workflow label above the composer. Pass a progress object for a meter or `null` to clear it. |
| Hook name | Declare each hook separately and use `oven.on(name, callback)` once per hook. |

Register synchronously. Await all host operations except synchronous notifications. Use JSON-compatible objects, arrays and null. Tool output follows the standard host truncation policy.

### Composer progress

In an active workflow with the `status` capability, update the same row as
work advances. Desktop renders the text, optional detail and current step
using native controls in the main and side conversations. The bundled
`/loop` command reports implementation as step 1 of 2 and review as step 2
of 2 within each round. Desktop displays these as two named stages alongside
the round number. A retry starts a new round at **Implement**. Other plugins
keep the numeric meter when they report a count.

```js
await oven.status({ text: "Checking files", detail: "README.md", current: 1, total: 3 });
// Continue the workflow and update the count after each step.
await oven.status(null);
```

Use single lines up to 160 UTF-8 bytes each. Counts are unsigned integers
with `0 <= current <= total` and a positive total. Sending a string again
removes the meter. Oven clears the row on cancellation, completion or
plugin disablement. Clients that only display text still receive the label.

### Command completion and local output

A command can declare completion hints. The terminal and desktop show them after the command name and a space. The plugin receives the original argument string and decides how to parse it. Each subcommand name must be unique within its command and follow the same naming rules.

```js
// @plugin notes
// @api 1
// @capabilities command
oven.registerCommand({
  name: "notes",
  description: "Review your notes",
  subcommands: [{name: "help", description: "Show usage"}],
  run(ctx, args) {
    if (!args || args === "help")
      return {type: "display", content: "Use /notes <topic> to review a topic."};
    return {user_input: "Review notes about " + args};
  }
});
```

A `display` result needs nonblank text up to 64 KiB. Oven shows it locally and returns it to headless callers without making a model request or appending session history. A plugin tool with `commandOnly: true` is mounted only for turns started by that plugin’s commands. Mode restrictions and tool gates still apply. Hooks still run on ordinary prompts, so guard any workflow logic with `ctx.turn.state`.

### Desktop workbench panels

An approved plugin with the `command` capability can opt a command into
the Desktop workbench launcher. Set `panel` to a nonempty title of at most
48 characters without control characters. See the [review package](../examples/plugins/review/init.js).

```js
oven.registerCommand({
  name: "review",
  panel: "Code review",
  description: "Review current changes",
  subcommands: [{ name: "tests", description: "Focus on test coverage" }],
  run: (_, args) => ({ user_input: "Review current changes. Focus on " + (args || "correctness") }),
});
```

Desktop displays the title, plugin ID, command, subcommands and current
`oven.status` label when supplied. Select **+** beside a command to fill
an empty draft. You can edit it before sending. Opening a panel runs no
plugin code. The host renders the panel from registration metadata. A panel
has no direct file, terminal, web view or custom UI access. Disabling the
plugin removes its launcher entries and open tabs.

### Tool discovery

Oven keeps a stable set of tool declarations until compaction or a change that requires a new snapshot. Small sets normally use direct calls. For larger sets, the model can find a tool with `tool_search` and call it with `tool_invoke`. These two names are reserved.

- Set `exposure = "inline"` to request priority for direct calls, `"deferred"` to request discovery, or omit the field for `"auto"`. Provider limits and permissions still apply.
- Add `keywords: ["commit history", "提交记录"]` to help a query in another language match the tool. Search uses exact names, groups such as `js:review` and `mcp:desk`, and BM25 over names, descriptions, parameters and keywords. Pages start at 1. Results include up to five complete schemas. A single result larger than the 64 KiB output limit returns an error and cannot unlock an indirect call.
- A command, `before_step` or `build_context` can return `prefer_tools: ["git_log"]`. Preferences affect initial selection, ranking and temporary hints. They cannot widen a `tools` allowlist.
- A call such as `{"name":"git_log","arguments":{"limit":5}}` goes through the target's hooks, approval, execution and result handling. The host checks object arguments, single JSON types, required keys, properties, additional properties, array items, enum, const and false schemas. It performs no type coercion. Keep validation of ranges, patterns, references, schema combinations and domain rules in the tool or MCP server. A changed schema requires a new search when discovery is active.

In the TOML configuration, set `discovery` under `[runtime]` to `"auto"` (default), `"off"` for native calls only, or `"always"` to exercise search even with a small tool set. The optional `max_declared_tools` provider or model setting counts both discovery tools. A limit below two leaves room for native calls only.

### Host services

The [find_context example](../examples/plugins/find-context.js) implements an entire read tool in JavaScript. Its callback checks the file, searches for the first match, computes a window and reads just those lines. It uses the `fs` and `search` capabilities and works even with `runtime.defaults = false`.

These APIs are available inside registered callbacks. They share a budget of 32 host requests per callback and the callback's two-second deadline. The app verifies each requested capability. Add capabilities to the header and approve the changed source before using them.

This example registers a tool that checks for a README. The count survives restarts. Save it as `readme-check.js`, inspect and enable it, then ask the agent to use `readme_check`.

```js
// @plugin readme-check
// @api 1
// @capabilities tool, call_tool, kv, emit, status
oven.registerTool({
  name: "readme_check",
  description: "Check whether the project README is readable.",
  parameters: {type:"object"},
  async execute() {
    await oven.status("Checking README");
    try {
      const result = await oven.callTool("file_read", {path:"README.md", limit:1});
      const count = await oven.kv.increment("checks");
      await oven.emit("checked", {count, readable:result.ok});
      return result.ok ? result.output : result.error;
    } finally {
      await oven.status(null);
    }
  }
});
```

- **Reads** are available in tool execution, `after_tool_call`, `after_step` and `before_finish`. The host allows `file_read`, `glob` and `grep` when mounted and allowed by this step, the mode and tool gates. A successful call returns `{ok:true, output:...}`. A refused or failed read returns `{ok:false, error:...}`. Output uses the normal 64 KiB limit. Reads run inside the callback and do not add model tool messages to history. Put a `before_tool_call` gate in a separate plugin from the caller to avoid a plugin waiting on itself. Calling from an unsupported context raises a callback error.
- **Structured reads** call the workspace host directly. They use the same callback scope and respect mode and step filters, disabled tools and `before_tool_call` gates under the corresponding read tool name. Only `oven.callTool` requires the model tool to be mounted. `oven.fs.read(path, {offset:1, limit:20})` returns `{path, offset, lines}` with line endings preserved. `oven.fs.stat(path)` returns `{is_file, is_dir, bytes}`. `oven.fs.list(path, {limit:100})` returns entry names. `oven.search.glob(pattern, options)` and `oven.search.grep(pattern, options)` accept the corresponding tool options and return `{matches, limit}`. Glob matches are paths. Grep matches have `path`, `line` and `text`. A refused or failed read raises a JavaScript error, as does a result over 64 KiB of JSON. Reduce the range or limit. Plugin callbacks have no direct write or process API. [User profile executors](runtime.md#write-a-tool-in-javascript) support these operations with explicit declarations.
- **Events** carry up to 4 KiB of JSON. `App::subscribe()` delivers `AppEventKind::Plugin` with the host-assigned plugin ID, optional turn ID, event name and payload. Events are transient and stay out of the model input, headless answer and session history.
- **Status** accepts a single line up to 160 UTF-8 bytes during turn hooks and tool execution. The terminal and desktop show each active plugin's label in plugin ID order. The host clears labels on turn completion, failure, cancellation or disable.

### Plugin storage

Oven keeps unencrypted JSON values in [`~/.oven/state.db`](storage.md). Keep secrets out of storage. Each namespace has its own 64 KiB limit including keys and JSON syntax. The runtime, plugin source path and plugin ID identify the plugin. Workspace data also depends on the canonical project root. Changing the source in place preserves data after reapproval. Moving the plugin or renaming its ID selects another namespace.

Declare `kv` for workspace data. Declare `kv_global` only when the same installation should share data across projects. Adding either capability requires reviewing the changed plugin. Both scopes support these methods inside callbacks.

| Call | Behavior |
| --- | --- |
| `await oven.kv.get("theme")` | Returns the stored JSON value. Missing keys and JSON null both return `null`. |
| `await oven.kv.set("theme", "dark")` | Stores or replaces a JSON value. |
| `await oven.kv.delete("theme")` | Removes one key if present. |
| `await oven.kv.increment("checks", 1)` | Adds the delta in one transaction and returns the new value. The default delta is 1. A missing counter starts at zero. The counter, delta and result must be JavaScript safe integers. Negative deltas work. |
| `await oven.kv.keys()` | Returns key names sorted in ASCII order, including keys containing JSON null. |
| `await oven.kv.clear()` | Clears this namespace even if the legacy file cannot be decoded. |

Use `oven.kv.global` in place of `oven.kv` for the shared scope. Keys and event names accept 1–64 ASCII letters, digits, underscores or hyphens.

Use these commands with an installed plugin ID, even while the plugin is disabled. Inspection shows key names and byte usage without printing values. **Clear immediately deletes the selected data**. It leaves plugin approval and the other scope unchanged. Disable the plugin before clearing if it might write again.

| Command | Scope and action |
| --- | --- |
| `/plugins storage readme-check` | Inspect this workspace |
| `/plugins storage readme-check clear` | Clear this workspace |
| `/plugins storage readme-check global` | Inspect shared data |
| `/plugins storage readme-check global clear` | Clear shared data across projects |

Oven serializes each operation across clients. Lock contention can return `plugin storage busy` after 250 ms. Use `increment` for counters because other clients may write between separate `get` and `set` calls. Updates commit atomically. On first access Oven imports the old namespace file from `~/.oven/plugin-data/`. A malformed or oversized file blocks import until repaired or explicitly cleared. Clearing prevents future import and leaves the legacy backup on disk.

Cancellation, timeout or worker exit signals pending storage operations to stop. The host checks cancellation before and after waiting for the transaction and immediately before commit. Once that final check passes, a write can commit even if the plugin never receives a reply. Read the current value before deciding whether to retry an increment. Clearing a conversation, disabling a plugin or restarting Oven preserves committed storage.

To measure transaction latency locally, run `cargo test --release -p oven-app --lib bench_plugin_storage -- --ignored --nocapture`. The benchmark uses temporary files and excludes JavaScript and IPC overhead.

### Hooks

[Follow one turn](hooks.md#follow-one-turn) or try [blocking a tool](hooks.md#5-before_tool_call) and [checking a draft once](hooks.md#8-before_finish).

| Hook | When | Example |
| --- | --- | --- |
| [`session_start`](hooks.md#1-session_start) | Once per fresh instance | `oven.notify("Ready")` |
| [`before_turn`](hooks.md#2-before_turn) | After input enters history | `return {instruction: "Cite tests."}` |
| [`before_step`](hooks.md#3-before_step) | Before each request | `return {tools: ["grep"]}` |
| [`build_context`](hooks.md#4-build_context) | After all `before_step` hooks | `return {prefer_tools: ["grep"]}` |
| [`before_tool_call`](hooks.md#5-before_tool_call) | After resolution, before approval | `if (ctx.name === "bash") return {block:true}` |
| [`after_tool_call`](hooks.md#6-after_tool_call) | After batch commit, in request order | `oven.notify(ctx.name + " " + ctx.outcome)` |
| [`after_step`](hooks.md#7-after_step) | Before the step closes | `ctx.turn.state.draft = ctx.final` |
| [`before_finish`](hooks.md#8-before_finish) | After `after_step` for each draft | `return {action: "abort", reason: "Missing evidence"}` |

Declare `notify` for notices. Guard continuations with a turn flag as in [plan-execute.js](../examples/plugins/plan-execute.js). Full traces retain up to 1,024 bytes per decision reason. Default traces keep plugin IDs only.

The `session_plugins` table in `state.db` records IDs and digests for version warnings on resume. Reopening starts fresh plugin state and checks local approvals.

## Packages and changes

Copy the entire [review directory](../examples/plugins/review/) instead of the single-file review example. Both declare the same ID. The package combines a command, tool, template, local JavaScript module and skill text.

- `plugin.toml` contains a `[plugin]` table with `id`, `version`, integer `api = 1` and a `capabilities` array.
- `init.js` registers contributions. `require("count")` reads the captured `js/count.js` module. Modules stay inside this package.
- `prompts/explain.md` provides `/explain` when the package declares `prompt`. Access `skills/review/SKILL.md` through `oven.skills.review`.
- The review snapshot includes packaged resources. Keep source snapshots within 256 KiB. Each VM has an 8 MiB JavaScript heap. Callbacks have a two-second timeout, cancellation checks and up to eight notifications. Each VM handles calls in FIFO order and rejects submissions when its 16 waiting slots fill. Keep callbacks short.

Use `/plugins reload` after editing files. Inspect the changed plugin to see the diff and approve the new snapshot. A failed replacement keeps the last active version for this session while its approval remains valid. On a fresh launch, changed code stays inactive until approved. Approvals are local to the user and bound to the source path and snapshot.

For completion, use [the plugin types](../runtime/types/oven.d.ts). API versions are independent of Oven releases. Keep `@api 1` until migrating every callback to a newer supported version. Unsupported API versions fail discovery. For the design and measurements, see the [QuickJS decision record](plugin-decisions.md).
