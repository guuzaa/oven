# Configure the Oven runtime

[The default profile](../runtime/js/profile.js) ships inside the CLI and desktop executables. It selects tools, commands, mode order, agent roles, checklist rules and prompt sections. Each [bundled JavaScript tool](../runtime/tools/) defines its schema, description, operation grants, preview and execution in one JavaScript file. A function can combine multiple host operations. Editing bundled files requires rebuilding. For local changes, edit `~/.oven/config.toml` and start a new session. Plugin reload only refreshes [plugins](plugins.md).

Only the user config accepts a `runtime.js` script. Oven rejects such scripts in a project's `.oven.toml`. If the user sets `runtime.defaults = false`, the project cannot re-enable defaults or replace the user's tool selection. To share JavaScript with a project, put a [plugin](plugins.md) in `.oven/plugins/` for each user to inspect and approve.

User scripts and project integrations load in interactive **Native** sessions.
Select Native only for a directory you trust. Commands can use your files,
credentials and network. **Sandbox** (Workspace), **Limited** and **Read Only** retain the
bundled tools subject to the configured filters. Run `/permissions` to see the
effective environment and startup constraints. Limited permits ordinary workspace
file edits and disables network tools. The interactive controller must approve
each command before it runs outside the sandbox. The command can access host
files, credentials and network. Ask, Plan, one-shot queries, subagents and
scheduled work cannot request these commands.

The default modes are Agent and [PTC](ptc-mode.md) on supported platforms.
Use `/mode ptc` for the single-tool workflow. The host reserves `ptc`, `run_code` and
`apply_edits`. Only `run_code` is visible to the model in PTC.
The default profile supports reads, literal replacements, new files and
shell commands. Under `[tools]`, `disable = ["apply_edits"]` disables
all literal replacement helpers in PTC. Disable `file_write` to remove
`createFile` or `bash` to remove shell calls. Shell access can change
files independently of the edit helpers.

Use `/mode agent` for direct tools, checklist writes, delegation and plugins.
`/plan on` and `/ask on` are independent settings outside the mode picker.
Ask hides edit and creation helpers and prevents delegation. Each model command
requires approval of the actual command. In Native it runs as your user.
In Sandbox it still requires a working offline sandbox, with no host fallback.
When isolation is unavailable, Sandbox hides shell access from the agent and
PTC. A separate manual host review is available outside Ask and Plan if
`allow_host_exception = true` and the controller enables `/permissions host-once`.
Approved commands may modify files. Read Only, `approval = "never"` in Ask,
and the absence of an interactive reviewer in Ask prevent command execution.

## Keep the defaults and remove individual entries

```toml
[tools]
disable = ["bash", "file_edit"]

[modes]
disable = ["ptc"]
```

A disabled operation is also unavailable through profile aliases. These filters apply to the profile. Manage external MCP servers and installed plugins separately. The older top-level `tools = ["file_read", "grep"]` format still selects the built-in tools. To combine that format with exclusions, use `disable_tools` under `[runtime]`.

## Start with an empty profile

```toml
[runtime]
defaults = false
```

This removes the default prompt, workspace context, built-in tools and commands, roles, mode overlays and checklist workflow. With no declared modes, the session uses `agent` unless explicitly disabled. Disabling every declared mode causes a configuration error, including when the project disables the last user-defined mode. Existing conversation history, explicit MCP connections and approved plugins remain independent. To skip external plugins and the user JavaScript script at startup, set `OVEN_NO_PLUGINS=1`. The TOML switches still apply.

## Bundled commands

The default profile includes [`/usage`](../README.md#token-usage) in both clients. Use `oven.setCommands(["loop", "usage"])` to select both bundled commands explicitly.

The default profile enables [`/loop <goal>`](plugins.md#loop-over-a-change-goal) in both clients. Its hooks and command-local tools live only for the turn that invokes it. A command must explicitly select its own tools in a step hook before the model can use them. The selection still intersects with mode and plugin filters. The command remains available with `OVEN_NO_PLUGINS=1` when defaults are enabled.

To remove all bundled commands while keeping the other defaults, add this to `~/.oven/config.toml` and start a new session.

```toml
[runtime]
js = 'oven.setCommands([])'
```

Use `oven.setCommands(["loop"])` to select the command explicitly, including with `defaults = false`. This selects only the command. It grants no additional tools. Oven embeds each JavaScript file in [runtime/commands](../runtime/commands/) at build time. Use the filename stem for both the plugin ID and the single registered command name, as in [loop.js](../runtime/commands/loop.js). The command list uses its registered description. Add the name to `oven.setCommands` in the default profile to enable it by default. `/plugins reload` only refreshes installed plugins.

If you installed the old example, Oven skips an identical copy while the bundled command is enabled. Edited copies remain available for inspection. To use a custom version with the same ID or command name, disable the bundled command first, then inspect and approve your plugin.

## Build a review workflow

Replace the previous runtime section with this user configuration. Project configuration cannot supply executable profile code. The first mode is selected at startup. Use `/mode` to list modes and `/mode work` to change modes.

```toml
[runtime]
defaults = false
js = '''
oven.setPrompt({system:"Give concise findings with file paths and line numbers."});
oven.setTools(["file_read", "glob", "grep", "task"]);
oven.registerTool({name:"file_read",execute:oven.fs.read,
  render:file=>file.path+"\n"+file.lines.join("")});
oven.registerTool({name:"save",execute:oven.fs.write});
oven.registerMode({name:"review",instructions:"Inspect the requested changes.",tools:["file_read","glob","grep"]});
oven.registerMode({name:"work"});
oven.registerAgent({name:"auditor",description:"Inspect source files",read_only:true,
  instructions:"Report evidence.",tools:["file_read","grep"]});
'''
```

- `oven.setTools` replaces the list of bundled tools. `oven.registerTool` adds a binding or overrides a description or formatter. With defaults enabled, use the same name and operation to customize an existing tool. Each registration replaces an earlier entry of the same name in its category.
- Bindings use `oven.fs.read`, `oven.search.glob`, `oven.search.grep`, `oven.fs.write`, `oven.fs.edit` or `oven.process.run`. When used directly as the value of `execute`, each binding inherits its bundled schema, permissions, concurrency rules and approval preview. Only reads support user formatters. The formatter runs in a fresh restricted JavaScript state with the same script and receives the structured result. Keep declarations deterministic. Use a plugin for stateful callbacks.
- A mode’s optional `tools` list restricts model requests and execution. An empty list allows no calls. Omitting it allows all mounted tools subject to host permissions. Custom modes have Agent permissions by default. Ask restrictions apply to every mode while enabled. A mode that permits `task` can delegate to available agents according to the host's role rules. Use `read_only:true` on roles meant for inspection.
- Prompt fields include `system`, `main` (driver only), `memory` and `context` (workspace, instructions, skills and role preamble). The profile can use `prompts.system`, `prompts.main`, `prompts.ask`, `prompts.plan` and `prompts.memory`.
- To offer `todo_write`, include it in the tool set and configure e.g. `oven.checklist({mode:"work", after:3, show_changes:true, dismiss_finished:true, reminder:"Update the plan."})`. The counter advances once per tool round with a nonempty list. A successful checklist write resets it. Zero disables reminders.
- The user script is limited to 256 KiB and runs with an 8 MiB JavaScript heap. The two-second execution budget pauses during host operations and approval waits. Resuming a callback preserves the remaining time. The app retains path checks, process execution, approval, cancellation, scheduling and session persistence.

## Write a tool in JavaScript

[examples/runtime.toml](../examples/runtime.toml) defines a single `append` tool with the defaults turned off. Copy its runtime section into the user configuration and start a session. The script only needs permission for two operations.

See [the profile example](quickjs.md#customize-the-profile) for an asynchronous callback. Await each host operation.

Register a name, an object schema in `parameters`, a description, the `operations` list and an `execute(args, ctx)` function. Validate any constraints that the operation needs. Return a string. The function may issue up to 32 host requests. Each callback gets a fresh restricted VM. The model receives the declared tool schema and the final tool result.

| Declared operation | Call inside the executor | Result |
| --- | --- | --- |
| `fs.read` | `oven.fs.read(path, {offset:1, limit:10})` | Path, offset and lines with line endings. The selected range is limited to 64 KiB of UTF-8 text. Set `allow_partial=true` to receive the prefix with `truncated=true` on overflow. The last line may be incomplete. |
| `fs.stat`, `fs.list` | `oven.fs.stat(path)`, `oven.fs.list(path)` | File metadata or entry names |
| `fs.snapshot` | `oven.fs.snapshot(path)` | Full UTF-8 content, path and version |
| `fs.write` | `oven.fs.write(path, content)` or the versioned form above | Path and byte count |
| `search.glob`, `search.grep` | `oven.search.glob(pattern, options)`, `oven.search.grep(pattern, options)` | Matches and limit |
| `process.run` | `oven.process.run(command, {timeout_secs:30})` | `stdout`, `stderr` and exit `code` |
| `http.get` | `oven.http.get(url)` | UTF-8 body and content_type, up to 2 MiB |
| `text.batch` | `oven.text.batch({text:text, edit:edits})` | Updated text and line numbers, or `null` when sequential handling is required |
| `memory.list` | `oven.memory.list("workspace", {limit:10})` | Topic entries and next offset, or `null` for a missing topic |
| `memory.search` | `oven.memory.search(query, {scope:"workspace", limit:5})` | Matching summaries with id and scope |
| `memory.read` | `oven.memory.read(id, {scope:"workspace"})` | Note body and metadata |
| `skills.read` | `oven.skills.read(id)` | Contents of a registered skill |
| `models.list` | `oven.models.list()` | Available model slugs and token limits |
| `agent.reports` | `oven.agent.reports()` or `oven.agent.reports(name)` | Child progress and available reports |

These calls work without mounting a corresponding model tool. The host checks the operation declaration at every suspension. A profile tool can replace an ordinary bundled workspace tool under the same name. The names of bundled session tools and driver-only tools are reserved. Use `oven.fs.edit` as a direct binding to the bundled edit tool. For custom edits, combine snapshot and write.

Tool access follows the declared operations, environment and current mode.
Native requires separate approval for each command from a user-defined executor
or alias, even outside Ask. Use mode tool lists and the disable filters to narrow
access. A profile executor can only run in response to a tool call. External
plugin callbacks retain their own capability boundary.

Snapshot writes reject content changes observed before publication. Oven serializes its own version checks and writes in this process. Another process can still write between the final check and rename. Atomic replacement can change the inode. A failed later operation does not roll back earlier successful operations.

## Shared operations and session access

Use JSON objects, arrays and null. Calls such as `await oven.fs.read("note", {limit:3})` accept a single options object too.

| Environment | Available operations | Authorization |
| --- | --- | --- |
| External plugin | Structured file reads, stat, directory listing, glob and grep | Approved manifest capabilities `fs` and/or `search`, plus mode and step checks. Plugin-specific APIs are in the [plugin guide](plugins.md). |
| User profile | All entries in the operation table above | Declare each operation in the tool. A disabled underlying tool also blocks custom executors that declare its operations. |
| Bundled definitions | Profile operations plus `ui.ask`, `todo.replace`, `memory.put`, `memory.forget` and `agent.spawn` | Per-tool declarations and host checks |

A user tool that declares any memory, skill, model or report operation runs only on the main agent. The builder resolves its services after creating the child roles. Call `AppBuilder::load_memory()` when embedding Oven to enable memory. Report readers require enabled subagents and a declared role. A missing service leaves the dependent tool unmounted. Memory scopes are `workspace` and `user`. List pages accept 1–30 entries and searches accept 1–20. Reading a note with Ask restrictions off updates its usage history. In external plugins, `oven.skills` contains packaged skill text only.

Try [review-context.js](../examples/review-context.js) as a user executor. It combines a workspace memory search, a note read and a source excerpt in one tool call. Use [the offline fixture](../examples/js-tests/review.json) to try the same logic without access to a real project or memory store.

## Test JavaScript tools

Use [profile declarations](../runtime/types/profile.d.ts) for user scripts and [plugin declarations](../runtime/types/oven.d.ts) for external plugins in separate editor projects.

From the repository root run the standalone fixture runner. It uses the embedded VM and requires no provider, credentials, plugin installation or separate JavaScript executable.

```sh
cargo run --locked -p oven-js --example js_test -- examples/js-tests/commands.json examples/js-tests/tools.json examples/js-tests/review.json
```

Each JSON file holds a nonempty array of cases. Use `name`, `key`, `args`, optional `context`, ordered `calls` and an exact JSON `expect`. Paths are relative to the suite. Set `plugin` for an API 1 plugin or package, `profile` for a JavaScript profile or runtime TOML, or omit both for a bundled tool. Use `tool:<name>` for tools. Plugin commands use `command:<name>` and hooks use their hook name. Each case starts fresh. The runner verifies operation names and arguments before supplying each mock reply. Unexpected, missing or mismatched requests and wrong results fail the command.

The runner reads the named fixtures and scripts locally. Requests made by callbacks never reach real services. Test app policy, approvals, storage and cancellation separately with the workspace integration tests. The [JavaScript benchmark](../crates/oven-app/benches/profile_js.rs) exercises real temporary files and three cycles of the review command. Run it with `cargo bench -p oven-app --bench profile_js`.

## Add a bundled tool

Create `runtime/tools/<name>.js` following [file_read.js](../runtime/tools/file_read.js). Each file evaluates to an object with `description`, `parameters`, `operations`, `preview` and `execute`. [The build script](../crates/oven-js/build.rs) registers each file under its filename stem. [init.js](../runtime/tools/init.js) provides shared helpers and connects execution to the Rust host. Only put trusted built-in code in this directory.

To enable the tool by default, add its name to [profile.js](../runtime/js/profile.js). Update the contract fixtures in `crates/oven-js/tests` and rebuild both clients.
