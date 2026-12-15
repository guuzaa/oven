# Lua plugins in Oven

This guide covers the v0.3.0 development branch. The v0.2.0 release predates plugins. Lua 5.4 is embedded in the CLI and desktop executable. You can use either client without installing Lua or configuring plugins.

See [Lua types and offline tests](runtime.md#test-lua-tools) for editor completion and fixture-based testing. See [runtime profiles](runtime.md) to change the built-in tools, modes, roles and prompt.

## Try a review command

1. Copy [review.lua](../examples/plugins/review.lua) into `~/.oven/plugins/`. For a project, use `.oven/plugins/` at the workspace root. If Oven is running, enter `/plugins reload`.
2. Run `/plugins inspect review`. Check the file path, requested capabilities and source. On desktop select **Approve and enable**. In the terminal, leave the composer empty and press **Ctrl+Y** to fill in the displayed `/plugins enable review <digest>` command. Press **Enter** to confirm.
3. Run `/review focus on error handling`. The command adds review guidance for this turn. The user input stays in history. Future turns omit the extra guidance.
4. Run `/plugins disable review` to stop the plugin and revoke local approval for this version.

To test the [review command](../examples/lua-tests/commands.json) with and without arguments before installing it, run this from the repository root. The runner uses the embedded Lua VM and needs no model or API key.

```sh
cargo run --locked -p oven-lua --example lua_test -- examples/lua-tests/commands.json
```

Use `/plugins` to list plugins and `/plugins close` to dismiss the inspector. Set `OVEN_NO_PLUGINS=1` **before launch** to skip external plugins and the user profile Lua script. The bundled `/loop` remains available with the default profile. To uninstall a plugin, disable it, remove its files and reload. Each running client owns its own session. Run `/plugins reload` in other open clients to apply revocations. A reload checks existing approvals even if another plugin fails discovery.

Only approve code you trust. A plugin can influence model requests and tool choices. A hook can receive a candidate answer or tool arguments. Resource limits and separate Lua states do not provide OS-level isolation. The host exposes no general file, shell or network library to Lua. Agent tools still use Oven’s normal permissions.

## Loop over a change goal

The default profile includes [loop.lua](../runtime/commands/loop.lua). Run it directly with a concrete goal and a way to verify it.

```text
/loop Fix duplicate submissions on Enter and add a regression test for repeated key events.
```

The composer shows the current phase and cycle, for example `loop · Review 4`. Subscribers receive a `phase` event with `phase` and `round` on each transition. Each cycle starts with implementation and checks. The same model then reviews the evidence in the same conversation. If a phase callback fails, the command stops. The reviewer can inspect the workspace with `glob`, `grep` and `file_read`, subject to mode and plugin restrictions.

To request another implementation cycle, the reviewer calls `loop_retry` with a concrete next action. This tool is available only during review and respects the same tool filters. A plain review answer ends the loop. Text in a reply never triggers a retry.

There is no fixed cycle count. If a retry has no successful tool calls or two consecutive reviews request the same action, the model gets a final step with tools disabled to explain the blocker. Action matching ignores differences in ASCII case and whitespace. All phases share the turn's `max_iters` budget (default 200 steps), cancellation and approval rules. At the step limit interactive users can choose to continue. Headless runs stop.

Cancel the current turn to interrupt execution. Ordinary prompts never start this workflow. Use the [runtime profile](runtime.md#bundled-commands) to disable the command or manage an older copy.

## API 1

A single Lua file begins with three comment lines. Names use letters, digits, hyphens and underscores.

```lua
-- @plugin greeting
-- @api 1
-- @capabilities session_start, notify

oven.on("session_start", function()
    oven.notify("Greeting plugin ready")
end)
```

Each declared capability enables the matching API. Register callbacks at load time. A duplicate name or invalid declaration fails the registration batch. Commands and templates share one namespace. Tool names must also be distinct from built-in and mounted MCP tools.

| Capability | Callback or registration |
| --- | --- |
| `command` | `oven.register_command` receives a name, description and `run(ctx, args)`. Return `{user_input = "..."}`. Adding `instructions = {"..."}` also requires `prompt`. |
| `prompt` | `oven.register_prompt` takes a name and a template containing `$ARGUMENTS`. A standalone `name.md` in the plugins folder provides the same command. |
| `tool` | `oven.register_tool` takes a name, description, object schema in `parameters` and `execute(args, ctx)`. Oven checks required keys, simple property types and `additionalProperties = false`. Check other constraints in the callback. Return text or a JSON-compatible value. |
| `notify` | `oven.notify(text)` displays a brief notice. |
| `fs` | `oven.fs.read`, `oven.fs.stat` and `oven.fs.list` read through the workspace host without requiring a mounted tool. |
| `search` | `oven.search.glob` and `oven.search.grep` return structured matches. |
| `call_tool` | `oven.call_tool(name, args)` requests a mounted read tool for this step. |
| `kv` | `oven.kv.get(key)`, `oven.kv.set(key, value)` and `oven.kv.delete(key)` store JSON values across sessions. |
| `emit` | `oven.emit(name, data)` sends structured JSON to app event subscribers. |
| `status` | `oven.status(text)` sets a live workflow label above the composer. Pass `nil` to clear it. |
| Hook name | Declare each hook separately and use `oven.on(name, callback)` once per hook. |

Lua strings, numbers and booleans map to their JSON equivalents. Use string keys for objects and contiguous integer keys starting at 1 for arrays. Use `{}` for an empty object, `oven.array()` for an empty array and `oven.null` for JSON null. Omit optional properties with `nil`. Avoid cyclic tables, mixed keys and non-serializable values. Tool output follows the standard host truncation policy.

### Tool discovery

Oven keeps a stable set of tool declarations until compaction or a change that requires a new snapshot. Small sets normally use direct calls. For larger sets, the model can find a tool with `tool_search` and call it with `tool_invoke`. These two names are reserved.

- Set `exposure = "inline"` to request priority for direct calls, `"deferred"` to request discovery, or omit the field for `"auto"`. Provider limits and permissions still apply.
- Add `keywords = {"commit history", "提交记录"}` to help a query in another language match the tool. Search uses exact names, groups such as `lua:review` and `mcp:desk`, and BM25 over names, descriptions, parameters and keywords. Pages start at 1. Results include up to five complete schemas. A single result larger than the 64 KiB output limit returns an error and cannot unlock an indirect call.
- A command, `before_step` or `build_context` can return `prefer_tools = {"git_log"}`. Preferences affect initial selection, ranking and temporary hints. They cannot widen a `tools` allowlist.
- A call such as `{"name":"git_log","arguments":{"limit":5}}` goes through the target's hooks, approval, execution and result handling. The host checks object arguments, single JSON types, required keys, properties, additional properties, array items, enum, const and false schemas. It performs no type coercion. Keep validation of ranges, patterns, references, schema combinations and domain rules in the tool or MCP server. A changed schema requires a new search when discovery is active.

In the TOML configuration, set `discovery` under `[runtime]` to `"auto"` (default), `"off"` for native calls only, or `"always"` to exercise search even with a small tool set. The optional `max_declared_tools` provider or model setting counts both discovery tools. A limit below two leaves room for native calls only.

### Host services

The [find_context example](../examples/plugins/find-context.lua) implements an entire read tool in Lua. Its callback checks the file, searches for the first match, computes a window and reads just those lines. It uses the `fs` and `search` capabilities and works even with `runtime.defaults = false`.

These APIs are available inside registered callbacks. They share a budget of 32 host requests per callback and the callback's two-second deadline. The app verifies each requested capability. Add capabilities to the header and approve the changed source before using them.

This example registers a tool that checks for a README. The count survives restarts. Save it as `readme-check.lua`, inspect and enable it, then ask the agent to use `readme_check`.

```lua
-- @plugin readme-check
-- @api 1
-- @capabilities tool, call_tool, kv, emit, status
oven.register_tool({
    name = "readme_check",
    description = "Check whether the project README is readable.",
    parameters = {type = "object"},
    execute = function()
        oven.status("Checking README")
        local result = oven.call_tool("file_read", {path = "README.md", limit = 1})
        local count = (oven.kv.get("checks") or 0) + 1
        oven.kv.set("checks", count)
        oven.emit("checked", {count = count, readable = result.ok})
        oven.status(nil)
        if not result.ok then return result.error end
        return result.output
    end,
})
```

- **Reads** are available in tool execution, `after_tool_call`, `after_step` and `before_finish`. The host allows `file_read`, `glob` and `grep` when mounted and allowed by this step, the mode and tool gates. A successful call returns `{ok=true, output=...}`. A refused or failed read returns `{ok=false, error=...}`. Output uses the normal 64 KiB limit. Reads run inside the callback and do not add model tool messages to history. Put a `before_tool_call` gate in a separate plugin from the caller to avoid a plugin waiting on itself. Calling from an unsupported context raises a callback error.
- **Structured reads** call the workspace host directly. They use the same callback scope and respect mode and step filters, disabled tools and `before_tool_call` gates under the corresponding read tool name. Only `oven.call_tool` requires the model tool to be mounted. `oven.fs.read(path, {offset=1, limit=20})` returns `{path, offset, lines}` with line endings preserved. `oven.fs.stat(path)` returns `{is_file, is_dir, bytes}`. `oven.fs.list(path, {limit=100})` returns entry names. `oven.search.glob(pattern, options)` and `oven.search.grep(pattern, options)` accept the corresponding tool options and return `{matches, limit}`. Glob matches are paths. Grep matches have `path`, `line` and `text`. A refused or failed read raises a Lua error, as does a result over 64 KiB of JSON. Reduce the range or limit. Plugin callbacks have no direct write or process API. [User profile executors](runtime.md#write-a-tool-in-lua) support these operations with explicit declarations.
- **Storage** lives under `~/.oven/plugin-data/`, scoped by runtime, canonical workspace, source path and plugin ID. Values survive clear, disable, reapproval and restart. Each namespace holds up to 64 KiB of JSON. Missing keys return `nil`, stored JSON null returns `oven.null`. Keys and event names use 1–64 ASCII letters, digits, underscores or hyphens. Updates replace the file atomically. Concurrent access can report a busy error. A sequence of get and set calls is not a transaction. Writes already started may finish after cancellation. Keep secrets out of these plaintext files.
- **Events** carry up to 4 KiB of JSON. `App::subscribe()` delivers `AppEventKind::Plugin` with the host-assigned plugin ID, optional turn ID, event name and payload. Events are transient and stay out of the model input, headless answer and session history.
- **Status** accepts a single line up to 160 UTF-8 bytes during turn hooks and tool execution. The terminal and desktop show each active plugin's label in plugin ID order. The host clears labels on turn completion, failure, cancellation or disable.

### Hooks

See [Hook timing](hooks.md) for a three-step walkthrough, callback inputs and return values, failure handling and a complete plugin that checks a draft once.

| Hook | When it runs | What the callback can do |
| --- | --- | --- |
| [`session_start`](hooks.md#1-session_start) | Once per fresh instance, after registration checks and before activation | Initialize session state. An error prevents activation. |
| [`before_turn`](hooks.md#2-before_turn) | After input enters history, before the first step | Return `{instruction = "..."}` for the entire turn. |
| [`before_step`](hooks.md#3-before_step) | After each `StepStarted`, before request assembly | Read `ctx.index` and return `instruction`, `tools` or `prefer_tools` for this request. |
| [`build_context`](hooks.md#4-build_context) | After all `before_step` callbacks, before the model call | Same fields. Tool lists intersect. An error in either request hook stops the turn. |
| [`before_tool_call`](hooks.md#5-before_tool_call) | After resolving a call, before normal dispatch and approval | Check `ctx.name` and `ctx.args`. Return `{block = true, reason = "..."}` to refuse it. Errors also refuse it. |
| [`after_tool_call`](hooks.md#6-after_tool_call) | Once per model call in request order, after the entire batch is recorded | Observe `ctx.index`, `ctx.name` and `ctx.outcome`, including rejections. |
| [`after_step`](hooks.md#7-after_step) | After any tool observations, before the step closes | Read `ctx.index`, `ctx.text` and `ctx.final`. True means a candidate answer awaits review. |
| [`before_finish`](hooks.md#8-before_finish) | After `after_step` on each candidate without tool calls | Read `ctx.index` and `ctx.text`. Return nothing to accept, `{action = "continue", instruction = "..."}` to request another step or `{action = "abort", reason = "..."}` to stop. |

The active bundled command runs its turn hooks first, followed by external plugins in plugin ID order. Continuation requests combine into one extra step and count toward the regular iteration limit. Abort takes precedence. Full traces retain up to 1,024 bytes of the reason for each selected decision. The default trace keeps the plugin IDs and drops the reasons. A cancelled candidate is discarded. The headless client returns the accepted answer. The [plan and execute example](../examples/plugins/plan-execute.lua) uses two hooks to limit tools until planning finishes.

Command callbacks and hooks for the resulting turn share the same `ctx.turn.id` and `ctx.turn.state`. Use `ctx.turn.state` for per-turn flags and `ctx.session.state` or `ctx.agent.state` for longer-lived values. Context fields are copies. Each plugin instance owns its own state. Closing and reopening a conversation starts fresh. The current adapters register on the main agent only. A session with plugins saves a companion `<session-id>.plugins.json` containing IDs and digests. It enables warnings about missing versions on resume. It never grants approval or restores plugin state.

## Packages and changes

Copy the entire [review directory](../examples/plugins/review/) instead of the single-file review example. Both declare the same ID. The package combines a command, tool, template, local Lua module and skill text.

- `plugin.toml` contains a `[plugin]` table with `id`, `version`, integer `api = 1` and a `capabilities` array.
- `init.lua` registers contributions. `require("count")` reads the captured `lua/count.lua` module. Modules stay inside this package.
- `prompts/explain.md` provides `/explain` when the package declares `prompt`. Access `skills/review/SKILL.md` through `oven.skills.review`.
- The review snapshot includes packaged resources. Keep source snapshots within 256 KiB. Each VM has an 8 MiB Lua heap. Callbacks have a two-second timeout, a ten-million-instruction budget and up to eight notifications. Each VM handles calls in FIFO order and rejects submissions when its 16 waiting slots fill. Keep callbacks short.

Use `/plugins reload` after editing files. Inspect the changed plugin to see the diff and approve the new snapshot. A failed replacement keeps the last active version for this session while its approval remains valid. On a fresh launch, changed code stays inactive until approved. Approvals are local to the user and bound to the source path and snapshot.

For completion, add [the LuaLS declarations](lua/oven.lua) to your editor's Lua workspace library. API versions are independent of Oven releases. Keep `@api 1` until migrating every callback to a newer supported version. Unsupported API versions fail discovery. For the design and measurements, see the [decision record](plugin-decisions.md) and [work report](plugin-work-report.md).
