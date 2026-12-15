oven.register_tool({
    name = "task_output",
    operations = { "agent.reports" },
    description = "Report on subagents started with `task`: their status, what they have spent, and the result of a finished one. Omit `name` to list every subagent in this session.",
    parameters = {
        type = "object",
        properties = {
            name = {
                type = "string",
                description = "Subagent to report on, e.g. `explore#1`. Omit to list all of them.",
            },
        },
    },
    view = function(a)
        return {summary=type(a.name)=="string" and ("Agent status: " .. a.name) or "Agent status",collapse=true}
    end,
    service = "agents", driver_only = true,
    execute = function(a, ctx)
        local reports = call("agent.reports", {name=trimmed(a.name)})
        if #reports == 0 then return "no subagents have run in this session" end
        local out = {}
        for i,r in ipairs(reports) do
            out[i] = r.name .. " · " .. r.progress .. (r.report and "\n  " .. r.report or "")
        end
        return table.concat(out, "\n")
    end,
})
