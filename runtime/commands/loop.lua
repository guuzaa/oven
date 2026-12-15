-- @plugin loop
-- @api 1
-- @capabilities command, tool, before_step, after_tool_call, before_finish, status, emit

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

oven.register_tool({
    name = "loop_retry",
    description = "Request another implementation cycle for a specific, fixable review finding.",
    parameters = {
        type = "object",
        properties = {
            action = { type = "string", description = "Concrete next action in the user's language." },
        },
        required = { "action" },
        additionalProperties = false,
    },
    execute = function(args, ctx)
        local state = ctx.turn.state
        assert(state.review and not state.stalled and not state.pending, "Retry unavailable")
        local action = args.action:match("^%s*(.-)%s*$")
        assert(action ~= "" and #action <= 1024, "Expected an action of 1–1024 bytes")
        local key = action:gsub("%s+", " "):lower()
        if state.previous == key then
            state.stalled = "The same fix was requested twice in a row."
            return state.stalled
        end
        -- Apply the transition on the next step, after all parallel calls have finished.
        state.pending = key
        return action
    end,
})

oven.on("after_tool_call", function(ctx)
    local state = ctx.turn.state
    if state.round and not state.review and ctx.outcome == "success" then
        state.used_tool = true
    end
end)

oven.on("before_step", function(ctx)
    local state = ctx.turn.state
    if not state.round then return end
    if state.pending then
        state.previous, state.pending = state.pending, nil
        state.round = state.round + 1
        state.review, state.used_tool = false, false
    end

    local phase = state.review and "Review" or "Implement"
    if state.phase ~= phase then
        state.phase = phase
        oven.status(("%s %d"):format(phase, state.round))
        oven.emit("phase", { phase = phase, round = state.round })
    end
    local round = ("Change cycle %d. "):format(state.round)
    if state.stalled then
        return {
            tools = {},
            instruction = round .. state.stalled .. [[ Stop retrying. Explain the remaining gap,
the evidence and what would unblock progress in the user's language.]],
        }
    end
    if state.review then
        return {
            tools = { "glob", "grep", "file_read", "loop_retry" },
            instruction = round .. [[Review the work against the user's original change goal.
Inspect the relevant files and test evidence. Do not edit. If a specific gap remains
that you can fix, call loop_retry once with the next action, if available.
Otherwise summarize the result and checks in the user's language. Explain any
blocker or remaining gap. Use plain language without verdict codes.]],
        }
    end
    return {
        instruction = round .. [[Implement the user's change goal. Address any gaps from
the preceding review. Stay within scope, run appropriate checks and report evidence.
If blocked, explain what is missing. Do not emit a review verdict.]],
    }
end)

oven.on("before_finish", function(ctx)
    local state = ctx.turn.state
    if not state.round then return end
    if not state.review then
        state.review = true
        if state.round > 1 and not state.used_tool then
            state.stalled = "The last implementation retry had no successful tool calls."
        end
        return { action = "continue", instruction = "Start the read-only review now." }
    end
    -- Do not restart if a different plugin asks for another step.
    oven.status(nil)
    state.round = nil
end)
