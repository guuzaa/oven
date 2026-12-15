oven.register_tool({
    name = "memory_read",
    operations = { "memory.read" },
    description = "Read one saved memory by scope and id. Use memory_search for entries outside the catalog; this returns its kind, description and body.",
    parameters = {
        type = "object",
        properties = {
            scope = {
                type = "string",
                enum = { "workspace", "user" },
                description = "workspace for this repository, user for personal preferences",
            },
            id = {
                type = "string",
                description = "Memory id, e.g. \"proxy-requires-http2\".",
            },
        },
        required = { "scope", "id" },
    },
    view = memory_view("Recalled"),
    service = "memory",
    note = "memory.delta",
    execute = function(a, ctx)
        local note = oven.memory.read({scope=required(a,"scope","memory_read"),id=required(a,"id","memory_read")})
        local lines = {}
        for _, key in ipairs({"kind", "description", "title", "timestamp", "status", "superseded_by", "stale_after"}) do
            if type(note[key]) == "string" then lines[#lines+1] = key .. ": " .. note[key] end
        end
        if note.due == true then lines[#lines+1] = "Review due. Verify before use." end
        if note.due == oven.null then lines[#lines+1] = "Invalid stale_after. Review required." end
        if type(note.tags) == "table" then lines[#lines+1] = "tags: " .. table.concat(note.tags, ", ") end
        if #note.related > 0 then
            for i, id in ipairs(note.related) do note.related[i] = a.scope .. "/" .. id end
            lines[#lines+1] = "related: " .. table.concat(note.related, ", ")
        end
        return table.concat(lines, "\n") .. "\n\n" .. note.body
    end,
})
