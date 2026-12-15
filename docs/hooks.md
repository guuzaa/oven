## Hook timing

A **turn** starts when the main agent takes input. A **step** is one model request and any tool calls in its reply. A single turn can have many steps. A hook runs at a specific boundary, never once per streamed token. API 1 attaches plugin hooks to the main agent. Subagents run their own loops.

Jump to [session_start](#1-session_start) · [before_turn](#2-before_turn) · [before_step](#3-before_step) · [build_context](#4-build_context) · [before_tool_call](#5-before_tool_call) · [after_tool_call](#6-after_tool_call) · [after_step](#7-after_step) · [before_finish](#8-before_finish).

### Follow one turn

Suppose the model asks for `grep` and `file_read` together, then drafts an answer. A plugin requests one more check. The third reply is accepted.

```text
Plugin activation    session_start

Turn starts          input enters history → before_turn
  Step 1             before_step → build_context → model
    Check calls      before_tool_call(grep) → before_tool_call(file_read)
    Run tools        file_read finishes first, then grep
    Save results     grep, file_read
    Observe          after_tool_call(grep) → after_tool_call(file_read)
                     after_step(final=false)
  Step 2             before_step → build_context → model
    Draft            after_step(final=true) → before_finish → continue
  Step 3             before_step → build_context → model
    Revised draft    after_step(final=true) → before_finish → accept
Turn completes       accepted answer → session persistence
```

The next prompt starts another turn at step 1. It has a new `ctx.turn.id`. The plugin instance can serve many turns without another `session_start`.

### Register callbacks and keep state

Declare each hook name in `@capabilities` or the package manifest. Register it once with `oven.on(name, callback)` while the plugin loads. For each turn hook, Oven runs the active bundled command's callback first, then subscribed external plugins in plugin ID order. External hooks apply to ordinary prompts too. To limit a workflow to your slash command, set a flag in its `run(ctx, args)` callback and check it in each hook.

Turn hooks receive `ctx.turn.id` and `ctx.mode`. The mode can change between steps. The request hooks, both observation hooks and `before_finish` also receive `ctx.index`, starting at 1. Context fields are snapshots. Changing `ctx.args` or `ctx.text` has no effect on execution. Store your own values in `ctx.turn.state` across steps, or in `ctx.session.state` and `ctx.agent.state` across turns in the same instance. Each plugin has separate state.

### 1. session_start

**Once per fresh instance.** Oven checks registrations, calls this hook and only then publishes the active plugin. Enabling a plugin mid-session can trigger it. Inspecting source does not. Clearing the conversation recreates the instance. Compaction keeps it. Use this hook to initialize session state or send a notice with the `notify` capability.

There is no running turn, mode or step index yet. Return nothing. An error prevents activation.

### 2. before_turn

**Once after input enters history, before step 1.** A slash command's callback has already produced its input and instructions. The hook shares its turn state. This hook receives no step index or raw prompt. Return `{instruction = "Cite the relevant tests."}` to append guidance after the command instructions for every request in this turn. The extra guidance stays out of later turns.

A tool result or a continuation starts another step within this turn. Neither runs `before_turn` again. An error here is logged and the turn proceeds without that callback's contribution.

### 3. before_step

**After StepStarted and before building each request.** Use `ctx.index` to choose a phase or reset per-step counters. Return any combination of these fields for the current request.

- `instruction` adds temporary guidance. Use the singular key for hooks. Command callbacks use `instructions`, a list.
- `tools` restricts permitted names. Omit the field to add no restriction. Use `oven.array()` to allow no tools.
- `prefer_tools` suggests names for tool selection and discovery. It cannot grant access.

### 4. build_context

**After all before_step callbacks, still before the model request.** It receives the same index and accepts the same fields. A plugin can read state it set in `before_step`. Use this phase to turn that state into request instructions. The callback receives no assembled prompt or other plugins' return values.

Oven joins instructions in callback order, intersects tool lists with each other and applies mode restrictions. A continuation instruction from the previous step follows these step instructions. The next step recomputes the filters. Returning an empty list from either hook disables all tools for this step, even if another plugin suggests tools. An error or timeout in either request hook stops the turn before the model call.

### 5. before_tool_call

**During dispatch, once per resolved call.** Oven checks calls in model order before running the batch. The hook sees the resolved `ctx.name` and parsed `ctx.args`, including the target of a successful `tool_invoke`. There is no `ctx.index` here. Save it in `ctx.turn.state` during `before_step` if needed. Unknown tools and invalid JSON can fail before this hook.

Return nothing or `{block = false}` to let normal permission checks and any required approval proceed. Return `{block = true, reason = "Read-only review"}` to reject just this call. A callback error or a non-nil decision without a boolean `block` also refuses the call. Other calls can still run. Allowing a call never bypasses host policy.

### 6. after_tool_call

**After the entire batch settles and results enter history.** Oven reports each model call in request order, even if tools finish out of order. A rejected call can appear here even when it never reached `before_tool_call`. Read `ctx.index`, `ctx.name` and `ctx.outcome`. Outcomes are `success`, `failed`, `rejected` or `cancelled`. The callback receives neither raw output nor arguments. Return values are ignored. Errors are logged.

### 7. after_step

**Once per completed step, after any after_tool_call callbacks and before StepFinished.** Read `ctx.index`, `ctx.text` (the assistant's text) and `ctx.final`. With tool calls, `final` is false even if every call failed. The next step can use the results. Without tool calls, `final` is true and the text is still provisional. Store observations in turn state for `before_finish`. Return values are ignored. Errors are logged.

### 8. before_finish

**Only for a candidate answer, after after_step and before committing the candidate.** Read `ctx.index` and `ctx.text`. This can run several times in one turn.

- **Accept** by returning nothing. If no plugin requests another action, Oven emits `StepFinished` with `FinalAnswer`, then `Completed`.
- **Continue** with `{action = "continue", instruction = "Check the tests."}`. Oven keeps the draft as an intermediate reply, emits `ContinuationRequested` and adds the instruction to the next request only. The same turn ID and state survive. The step index advances and the usual iteration budget applies. At the limit, interactive clients can ask to continue. A headless run stops without sending another request.
- **Abort** with `{action = "abort", reason = "Missing evidence"}`. Oven discards the candidate, emits `CandidateDiscarded` and fails the turn. Earlier committed steps remain.

Abort takes precedence. Multiple valid continuations combine into one extra step. A blank or missing instruction cannot request continuation. The combined continuation text is limited to 16 KiB. An instruction that would exceed the limit is skipped. A regular plugin's callback error is logged and contributes no decision. A failure in the bundled command's own finish hook stops its workflow.

### Try one extra check

Save this as `check-once.lua`, reload, inspect and enable `check-once`. Send a prompt. Each turn's first candidate gets one extra check. If that check calls tools, the flag survives those steps. The next candidate passes through. Disable the plugin with `/plugins disable check-once` when finished.

```lua
-- @plugin check-once
-- @api 1
-- @capabilities after_step, before_finish

oven.on("after_step", function(ctx)
    if ctx.final then
        ctx.turn.state.draft_step = ctx.index
    end
end)

oven.on("before_finish", function(ctx)
    local state = ctx.turn.state
    if state.checked then return end
    state.checked = true
    return {
        action = "continue",
        instruction = "Check the evidence for the draft from step "
            .. state.draft_step .. " and give a corrected answer.",
    }
end)
```

### Reads, errors and cancellation

Among hooks, only `after_tool_call`, `after_step` and `before_finish` can request workspace reads with the corresponding capabilities. A delegated read can trigger another plugin's `before_tool_call` gate. It adds no model tool result or matching `after_tool_call`. Keep the reader and the gate in separate plugins. Oven refuses delegated reads from an instance that registers that gate.

Each callback has a two-second deadline. A failed model request can stop before `after_step`. Cancelling a turn can interrupt a callback or a tool batch. No final hook is guaranteed on cancellation or failure. Cancellation during candidate review discards the provisional answer. Oven releases turn state and clears live status labels when the turn ends.
