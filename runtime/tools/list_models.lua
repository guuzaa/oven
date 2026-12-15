oven.register_tool({
    name = "list_models",
    operations = { "models.list" },
    description = "List the models this app can run on, for `task`'s `model` argument. Each line is a model id, its context window and its maximum output.",
    parameters = {
        type = "object",
        properties = {},
    },
    service = "agents", driver_only = true,
    execute = function(a, ctx)
        local models = call("models.list", {})
        if #models == 0 then return "no models are available; configure a provider with /setup" end
        local function tokens(n) return n == 0 and "unknown" or n end
        local out = {}
        for i, m in ipairs(models) do
            out[i] = m.slug .. " — context " .. tokens(m.context) .. ", max output " .. tokens(m.output)
        end
        return table.concat(out, "\n")
    end,
})
