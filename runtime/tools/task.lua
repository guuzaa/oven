oven.register_tool({
    name = "task",
    operations = { "agent.spawn" },
    description = "Delegate a self-contained task to a subagent with its own context window. The subagent cannot see this conversation, so `prompt` must stand alone, and only its final answer comes back, so ask for a concise result. Subagents run concurrently with you, cannot ask the user anything, and cannot spawn their own subagents. Roles:",
    parameters = {
        type = "object",
        properties = {
            description = {
                type = "string",
                description = "Short label for this subagent, shown to the user. Not a prompt.",
            },
            prompt = {
                type = "string",
                description = "The task, in full: the subagent does not see this conversation, and only its final answer comes back.",
            },
            role = {
                type = "string",
                enum = {  },
                description = "Which subagent to run. Defaults to the first listed role.",
            },
            model = {
                type = "string",
                description = "Model for the subagent, e.g. `deepseek/deepseek-v4-flash`. Defaults to your model; see `list_models` for what is available.",
            },
            background = {
                type = "boolean",
                description = "Start it and return immediately instead of waiting for the result.",
            },
        },
        required = { "description", "prompt" },
    },
    view = function(a)
        local role = type(a.role) == "string" and (" " .. a.role) or ""
        return {summary=type(a.description)=="string" and ("Agent" .. role .. ": " .. a.description) or "task",collapse=true}
    end,
    service = "agents", driver_only = true,
    configure = function(description, schema, roles)
        local names = oven.array()
        for i, role in ipairs(roles) do
            names[i] = role.name
            description = description .. " `" .. role.name .. "` — " .. role.description .. ";"
        end
        schema.properties.role.enum = names
        return description .. " By default a subagent runs on your model; pass `model` to run it on another, and ask `list_models` which models exist." ..
            " If the user writes to you while you wait on one, it moves to the background so you can answer, and its report reaches you when it finishes." ..
            " In plan mode only the read-only roles may run."
    end,
    execute = function(a, ctx)
        local request = {
            label = required(a,"description","task"), prompt = required(a,"prompt","task"),
            model = trimmed(a.model), background = a.background == true,
        }
        local available, read_only = {}, {}
        local name = type(a.role) == "string" and a.role or ctx.roles[1] and ctx.roles[1].name
        check(name, "task: no roles are available")
        local selected
        for i, role in ipairs(ctx.roles) do
            available[i] = role.name
            if role.read_only then read_only[#read_only+1] = role.name end
            if role.name == name then selected = role end
        end
        check(selected, "task: unknown role '" .. name .. "'; available: " .. table.concat(available, ", "))
        if ctx.mode == "plan" and not selected.read_only then
            error("task: role '" .. name .. "' writes; plan mode allows only " ..
                (#read_only > 0 and table.concat(read_only,", ") or "no roles; use your own tools"), 0)
        end
        request.role = name
        local r = oven.agent.spawn(request)
        if r.background then
            local why = r.detached and "is still running: the user wrote to you, so it moved to the background." or
                "started in the background."
            return "[" .. r.name .. " " .. why .. " You will be told when it finishes, with its report.]"
        end
        local header = "[" .. r.name .. " " .. r.progress .. "]"
        if r.error and r.error ~= "" then return header .. "\n" .. r.error end
        if r.report and r.report ~= "" then return header .. "\n\n" .. r.report end
        return header
    end,
})
