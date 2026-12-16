## Hook timing

A **turn** can span several **steps**. Each step includes one model request and any resulting tool calls. Hooks run on the main agent.

Jump to [session_start](#1-session_start) · [before_turn](#2-before_turn) · [before_step](#3-before_step) · [build_context](#4-build_context) · [before_tool_call](#5-before_tool_call) · [after_tool_call](#6-after_tool_call) · [after_step](#7-after_step) · [before_finish](#8-before_finish).

### Follow one turn

<div id="hook-walkthrough">

1. **Start the turn**
   - [`session_start`](#1-session_start) · per instance
   - Save input to history
   - [`before_turn`](#2-before_turn) · once per turn

2. **Step 1 · Run tools**
   - [`before_step`](#3-before_step) · `ctx.index = 1`
   - [`build_context`](#4-build_context) → model
   - [`before_tool_call`](#5-before_tool_call) × 2
   - Run in parallel

     <div class="hook-runs">
       <div><code>grep</code> <span>ends 2nd</span></div>
       <div><code>file_read</code> <span>ends 1st</span></div>
     </div>

   - Save `grep` → `file_read`
   - [`after_tool_call`](#6-after_tool_call) × 2
   - [`after_step`](#7-after_step) · `ctx.final = false`

3. **Step 2 · Check draft**
   - [`before_step`](#3-before_step) · `ctx.index = 2`
   - [`build_context`](#4-build_context) → model
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **continue**
   - Keep draft. Check evidence.

4. **Step 3 · Accept reply**
   - [`before_step`](#3-before_step) · `ctx.index = 3`
   - [`build_context`](#4-build_context) → model
   - [`after_step`](#7-after_step) · `ctx.final = true`
   - [`before_finish`](#8-before_finish) → **accept**
   - Save the session

</div>

### Try a hook

Save any example as `.oven/plugins/<plugin-id>.lua`. Run `/plugins reload`, inspect it and approve it. Declare each hook once. Turn hooks share `ctx.turn.id`, `ctx.mode` and the plugin's own `ctx.turn.state`.

### 1. session_start

**Once per fresh instance**, after registration checks. Clearing the chat starts a new instance. Compaction keeps it.

```lua
-- @plugin greeting
-- @api 1
-- @capabilities session_start, notify

oven.on("session_start", function()
    oven.notify("Plugin ready")
end)
```

### 2. before_turn

**After input enters history**, before step 1. The instruction applies to every step in this turn.

```lua
-- @plugin cite-tests
-- @api 1
-- @capabilities before_turn

oven.on("before_turn", function()
    return {instruction = "Cite relevant tests."}
end)
```

### 3. before_step

**Before each request.** Limit step 1 to two tools. Later steps use the usual permissions.

```lua
-- @plugin inspect-first
-- @api 1
-- @capabilities before_step

oven.on("before_step", function(ctx)
    if ctx.index == 1 then
        return {tools = {"grep", "file_read"}}
    end
end)
```

### 4. build_context

**After all before_step hooks**, before calling the model. Both hooks accept `instruction`, `tools` and `prefer_tools`. Tool lists intersect. Preferences never grant access.

```lua
-- @plugin locate-first
-- @api 1
-- @capabilities build_context

oven.on("build_context", function(ctx)
    if ctx.index == 1 then
        return {
            instruction = "Find the entry point.",
            prefer_tools = {"grep"},
        }
    end
end)
```

### 5. before_tool_call

**After resolving each call**, before permission checks and approval. Your Lua condition decides which names and arguments match.

```lua
-- @plugin review-gate
-- @api 1
-- @capabilities before_tool_call

oven.on("before_tool_call", function(ctx)
    if ctx.name == "bash" then
        return {block = true, reason = "No shell"}
    end
    if ctx.name == "file_write"
        and ctx.args.path == "README.md" then
        return {block = true, reason = "Keep README"}
    end
end)
```

- `bash` with any arguments → blocked.
- `file_write` with `path = "README.md"` → blocked.
- `file_write` with `path = "./README.md"` or `file_edit` → normal checks. This example matches literal strings only.

Returning `nil` or `{block = false}` lets checks continue. Any plugin can veto the call. Invalid JSON and unknown tools can fail before this hook.

### 6. after_tool_call

**After all results enter history**, once per model call in request order. Outcomes include `success`, `failed`, `rejected` and `cancelled`.

```lua
-- @plugin rejected-tools
-- @api 1
-- @capabilities after_tool_call, notify

oven.on("after_tool_call", function(ctx)
    if ctx.outcome == "rejected" then
        oven.notify("Rejected " .. ctx.name)
    end
end)
```

### 7. after_step

**After tool observations**, before the step closes. A reply without tool calls has `ctx.final = true`. It still awaits review.

```lua
-- @plugin step-log
-- @api 1
-- @capabilities after_step, notify

oven.on("after_step", function(ctx)
    local kind = ctx.final and "draft" or "tools"
    oven.notify("Step " .. ctx.index .. " · " .. kind)
end)
```

### 8. before_finish

**After after_step**, once per draft. Ask for one extra check, then accept the next draft.

```lua
-- @plugin check-once
-- @api 1
-- @capabilities before_finish

oven.on("before_finish", function(ctx)
    local state = ctx.turn.state
    if state.checked then return end
    state.checked = true
    return {
        action = "continue",
        instruction = "Verify the evidence.",
    }
end)
```

- **Accept** with `nil`.
- **Continue** with a nonblank instruction for the next request. Multiple requests merge into one step within the turn budget.
- **Abort** with `{action = "abort", reason = "Missing evidence"}`. Abort overrides continuation and discards the draft.

<details>
<summary>Callback order, state and failures</summary>

- The active bundled command runs first, then external plugins in ID order. Hooks also run on ordinary prompts.
- Context fields are copies. Set flags in `ctx.turn.state` for one turn or `ctx.session.state` for the instance. Save `ctx.index` in `before_step` if you need it in `before_tool_call`.
- Only `after_tool_call`, `after_step` and `before_finish` can request workspace reads with the required capabilities. Keep readers and gates in separate plugins. Delegated reads can trigger gates without a matching observation.
- Each callback has two seconds. Errors in `session_start` prevent activation. Errors in either request hook stop the turn. Errors or malformed decisions in `before_tool_call` reject that call.
- Observation results are ignored. Errors in observers, `before_turn` and external `before_finish` hooks are logged. A bundled command's own finish error stops its workflow.
- Failure or cancellation can skip remaining hooks. Cancellation during review discards the draft.

</details>
