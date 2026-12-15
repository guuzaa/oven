# Configure the Oven runtime

[The default profile](../runtime/init.lua) ships inside the CLI and desktop executables. It selects tools, mode order, agent roles, checklist rules and prompt sections. [Tool definitions](../runtime/tools/) supply a schema, description, view and executable Lua function. A function can combine multiple host operations. Editing bundled files requires rebuilding. For local changes, edit `~/.oven/config.toml` and start a new session. Plugin reload only refreshes [plugins](plugins.md).

## Keep the defaults and remove individual entries

```toml
[tools]
disable = ["bash", "file_edit"]

[modes]
disable = ["plan"]
```

A disabled operation is also unavailable through profile aliases. These filters apply to the profile. Manage external MCP servers and installed plugins separately. The older top-level `tools = ["file_read", "grep"]` format still selects the built-in tools. To combine that format with exclusions, use `disable_tools` under `[runtime]`.

## Start with an empty profile

```toml
[runtime]
defaults = false
```

This removes the default prompt, workspace context, built-in tool set, roles, mode overlays and checklist workflow. With no declared modes, the session uses `agent` unless explicitly disabled. Disabling every declared mode causes a configuration error, including when the project disables the last user-defined mode. Existing conversation history, explicit MCP connections and approved plugins remain independent. To skip external plugins and the user Lua script at startup, set `OVEN_NO_PLUGINS=1`. The TOML switches still apply.

## Build a review workflow

Replace the previous runtime section with this user configuration. Project configuration cannot supply executable profile code. The first mode is selected at startup. Use `/mode` to list modes and `/mode work` to change modes.

```toml
[runtime]
defaults = false
lua = '''
oven.set_prompt({system="Give concise findings with file paths and line numbers."})
oven.set_tools({"file_read", "glob", "grep", "task"})
oven.register_tool({
    name = "file_read",
    execute = oven.fs.read,
    render = function(file)
        return file.path .. "\n" .. table.concat(file.lines)
    end,
})
oven.register_tool({name="save", execute=oven.fs.write})
oven.register_mode({
    name="review", instructions="Inspect the requested changes.",
    tools={"file_read", "glob", "grep"},
})
oven.register_mode({name="work"})
oven.register_agent({
    name="auditor", description="Inspect source files", read_only=true,
    instructions="Report relevant evidence.", tools={"file_read", "grep"},
})
'''
```

- `oven.set_tools` replaces the list of bundled tools. `oven.register_tool` adds a binding or overrides a description or formatter. With defaults enabled, use the same name and operation to customize an existing tool. Each registration replaces an earlier entry of the same name in its category.
- Bindings use `oven.fs.read`, `oven.search.glob`, `oven.search.grep`, `oven.fs.write`, `oven.fs.edit` or `oven.process.run`. When used directly as the value of `execute`, each binding inherits its bundled schema, permissions, concurrency rules and approval preview. Only reads support user formatters. The formatter runs in a fresh restricted Lua state with the same script and receives the structured result. Keep declarations deterministic. Use a plugin for stateful callbacks.
- A mode’s optional `tools` list restricts model requests and execution. An empty list allows no calls. Omitting it allows all mounted tools subject to host permissions. Custom modes have Agent permissions by default. The built-in Ask restrictions still apply to `ask`. A mode that permits `task` can delegate to available agents according to the host's role rules. Use `read_only=true` on roles meant for inspection.
- Prompt fields include `system`, `main` (driver only), `memory` and `context` (workspace, instructions, skills and role preamble). The profile can use `prompts.system`, `prompts.main`, `prompts.ask`, `prompts.plan` and `prompts.memory`.
- To offer `todo_write`, include it in the tool set and configure e.g. `oven.checklist({mode="work", after=3, show_changes=true, dismiss_finished=true, reminder="Update the plan."})`. The counter advances once per tool round with a nonempty list. A successful checklist write resets it. Zero disables reminders.
- The user script is limited to 256 KiB and runs with an 8 MiB Lua heap and a bounded instruction budget. The two-second execution budget pauses during host operations and approval waits. Resuming a callback preserves both remaining time and remaining instructions. The app retains path checks, process execution, approval, cancellation, scheduling and session persistence.

## Write a tool in Lua

[examples/runtime.toml](../examples/runtime.toml) defines a single `append` tool with the defaults turned off. Copy its runtime section into the user configuration and start a session. The script only needs permission for two operations.

```lua
operations = { "fs.snapshot", "fs.write" },
execute = function(args)
    assert(type(args.text) == "string", "expected text")
    local file = oven.fs.snapshot(args.path)
    oven.fs.write(args.path, {
        content = file.content .. args.text,
        expected_version = file.version,
    })
    return "Appended " .. #args.text .. " bytes"
end,
```

Register a name, an object schema in `parameters`, a description, the `operations` list and an `execute(args, ctx)` function. Validate any constraints that the operation needs. Return a string and optionally a second string for the UI detail. The function may issue up to 32 host requests. Each callback gets a fresh restricted VM. The model receives the declared tool schema and the final tool result.

| Declared operation | Call inside the executor | Result |
| --- | --- | --- |
| `fs.read` | `oven.fs.read(path, {offset=1, limit=10})` | Path, offset and lines with line endings |
| `fs.stat`, `fs.list` | `oven.fs.stat(path)`, `oven.fs.list(path)` | File metadata or entry names |
| `fs.snapshot` | `oven.fs.snapshot(path)` | Full UTF-8 content, path and version |
| `fs.write` | `oven.fs.write(path, content)` or the versioned form above | Path and byte count |
| `search.glob`, `search.grep` | `oven.search.glob(pattern, options)`, `oven.search.grep(pattern, options)` | Matches and limit |
| `process.run` | `oven.process.run(command, {timeout_secs=30})` | `stdout`, `stderr` and exit `code` |

These calls work without mounting a corresponding model tool. The host checks the operation declaration at every suspension. A profile tool can replace an ordinary bundled workspace tool under the same name. Session services and driver-only names are reserved. Use `oven.fs.edit` as a direct binding to the bundled edit tool. For custom edits, combine snapshot and write.

Tool access follows the declared operations. Ask hides writers and requires a separate approval for every command using its actual text. Agent and custom modes permit execution by default. Use mode tool lists and the disable filters to narrow access. A profile executor can only run in response to a tool call. External plugin callbacks retain their own capability boundary.

Snapshot writes reject content changes observed before publication. Oven serializes its own version checks and writes in this process. Another process can still write between the final check and rename. Atomic replacement can change the inode. A failed later operation does not roll back earlier successful operations.

## Add a bundled tool

Add a Lua file under `runtime/tools/` and include its name in `runtime/init.lua` to enable it by default. The build discovers files automatically. Define `operations` and `execute`, and use `call(operation, args)` to suspend until the host replies. See [file_edit.lua](../runtime/tools/file_edit.lua) for a multi-operation tool and [task.lua](../runtime/tools/task.lua) for a session-backed tool. The built-in scripts are trusted and embedded. A change to them requires a rebuild.

### Shared Lua helpers

The build loads files from [runtime/lib](../runtime/lib/) before the bundled tools. Each file has its own local scope and can export functions through `lib`. These helpers are private to the bundled runtime.

[web_fetch](../runtime/tools/web_fetch.lua) requests only `http.get`. The [HTML helper](../runtime/lib/html.lua) recognizes HTML responses and scans tags and text into Markdown. It handles common entities, headings, links, lists, simple tables and code blocks. It skips comments, scripts, styles, templates and noscript content. Other response types keep their original text. This lightweight conversion can differ from browser rendering on malformed markup, complex tables and uncommon named entities.
