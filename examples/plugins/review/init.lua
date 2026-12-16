local count = require("count")

oven.register_command({
    name = "review",
    description = "Review current changes",
    run = function(ctx, args)
        return {
            user_input = args ~= "" and args or "Review current changes",
            instructions = { oven.skills.review },
        }
    end,
})

oven.register_tool({
    name = "count_characters",
    description = "Count Unicode code points in text",
    parameters = {
        type = "object",
        properties = { text = { type = "string" } },
        required = { "text" },
    },
    execute = function(args, ctx)
        return { count = count(args.text) }
    end,
})

oven.on("session_start", function()
    oven.notify("Review ready. Try /review or /explain.")
end)
