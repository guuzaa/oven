-- @plugin loop
-- @api 1
-- @capabilities command, before_step, before_finish, status, emit

local max_rounds = 3

oven.register_command({
    name = "loop",
    description = "Implement and review a change until its goal is met. /loop <goal>",
    run = function(ctx, goal)
        if not goal:find("%S") then
            error("Usage: /loop <goal>", 0)
        end
        -- Keep the goal in the user message, never promote it to a system instruction.
        ctx.turn.state.round = 1
        return { user_input = goal }
    end,
})

oven.on("before_step", function(ctx)
    local state = ctx.turn.state
    if not state.round then return end

    local phase = state.review and "Review" or "Implement"
    if state.phase ~= phase then
        state.phase = phase
        oven.status(("%s %d/%d"):format(phase, state.round, max_rounds))
        oven.emit("phase", { phase = phase, round = state.round, limit = max_rounds })
    end
    local round = ("Change cycle %d/%d. "):format(state.round, max_rounds)
    if state.review then
        return {
            tools = { "glob", "grep", "file_read" },
            instruction = round .. [[Review the work against the user's original change goal.
Inspect the relevant files and test evidence. Do not edit. Summarize the result,
checks performed, and concrete gaps in the user's language. End with one line:
LOOP_DONE if the evidence supports completion.
LOOP_RETRY if a specific, actionable gap remains and another cycle is available.
LOOP_BLOCKED if input is needed, progress has stalled, or the last cycle fell short.]],
        }
    end
    return {
        instruction = round .. [[Implement the user's change goal. Address any gaps from
the preceding review. Stay within scope, run appropriate checks and report evidence.
If blocked, explain what is missing. Do not emit a review verdict.]],
    }
end)

-- A tool call is still part of the inner loop. Only a candidate answer ends a phase.
oven.on("before_finish", function(ctx)
    local state = ctx.turn.state
    if not state.round then return end
    if not state.review then
        state.review = true
        return { action = "continue", instruction = "Start the read-only review now." }
    end

    local verdict = ctx.text:match("([^\r\n]+)%s*$")
    if verdict == "LOOP_RETRY" and state.round < max_rounds then
        state.round = state.round + 1
        state.review = false
        return { action = "continue", instruction = "Fix the concrete review findings now." }
    end
    -- Do not restart if a different plugin asks for another step.
    oven.status(nil)
    state.round = nil
end)
