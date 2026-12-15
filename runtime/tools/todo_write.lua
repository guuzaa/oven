oven.register_tool({
    name = "todo_write",
    operations = { "todo.replace" },
    view = function(a, preview, ctx)
        return {summary="todo_write" .. (ctx.summary and " · " .. ctx.summary or ""), collapse=false}
    end,
    exclusive = true, plan_only = true, driver_only = true,
    execute = function(a, ctx, self)
        return call("todo.replace", a)
    end,
    description = "Replace the session TODO list with the given JSON array. Always send the\ncomplete list (full replace, not a patch). Use short stable ids. At most\none item may be in_progress. Call this before starting multi-step work and\nagain after each step's status changes.",
    parameters = {
        type = "object",
        required = { "todos" },
        additionalProperties = false,
        properties = {
            todos = {
                type = "array",
                maxItems = 40,
                items = {
                    type = "object",
                    required = { "id", "content", "status" },
                    additionalProperties = false,
                    properties = {
                        id = {
                            type = "string",
                            minLength = 1,
                            maxLength = 64,
                        },
                        content = {
                            type = "string",
                            minLength = 1,
                            maxLength = 200,
                        },
                        status = {
                            type = "string",
                            enum = { "pending", "in_progress", "completed", "cancelled" },
                        },
                    },
                },
            },
        },
    },
    render = function(items)
        local active, done = 0, 0
        for _, item in ipairs(items) do
            if item.status == "in_progress" then active = active + 1 end
            if item.status == "completed" then done = done + 1 end
        end
        return ("%d todos (%d in_progress, %d completed)"):format(#items, active, done)
    end,
})
