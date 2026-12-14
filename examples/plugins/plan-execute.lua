-- @plugin plan-execute
-- @api 1
-- @capabilities before_step, before_finish

oven.on("before_step", function(ctx)
    if not ctx.turn.state.executing then
        return {
            tools = { "glob", "grep", "file_read" },
            instruction = "Inspect the project, then return a short plan. Do not edit files yet.",
        }
    end
end)

oven.on("before_finish", function(ctx)
    if not ctx.turn.state.executing then
        ctx.turn.state.executing = true
        return { action = "continue", instruction = "Carry out your plan, then verify the result." }
    end
end)
