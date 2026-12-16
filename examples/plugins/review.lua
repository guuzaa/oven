-- @plugin review
-- @api 1
-- @capabilities command, prompt

oven.register_command({
    name = "review",
    description = "Review the current changes",
    run = function(ctx, args)
        return {
            user_input = args ~= "" and args or "Review current changes",
            instructions = { "Check correctness and test coverage. Cite file and line numbers." },
        }
    end,
})
