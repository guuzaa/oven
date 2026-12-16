oven.register_tool({
    name = "memory_list",
    operations = { "memory.list" },
    description = "Browse a topic one level at a time. Lists immediate subtopics with recursive counts and current note summaries. Read a selected note with memory_read.",
    parameters = {
        type = "object",
        properties = {
            scope = {
                type = "string",
                enum = { "workspace", "user" },
                description = "workspace for this repository, user for personal preferences",
            },
            path = {
                type = "string",
                description = "Topic path within the scope, e.g. rust or rust/ci. Omit for root.",
            },
            offset = {
                type = "integer",
                minimum = 0,
                default = 0,
            },
            limit = {
                type = "integer",
                minimum = 1,
                maximum = 30,
                default = 20,
            },
        },
        required = { "scope" },
    },
    view = memory_view("Listed memories"),
    service = "memory",
    execute = function(a, ctx)
        a.offset = a.offset or 0
        a.limit = a.limit or 20
        check(math.type(a.limit)=="integer" and a.limit>=1 and a.limit<=30,"memory_list requires limit 1–30")
        local page = oven.memory.list(a)
        if page == oven.null then return "No current memories in this topic" end
        if #page.entries == 0 then return "No current memories on this page" end
        local lines = {}
        for i, e in ipairs(page.entries) do
            if e.count then
                local noun = e.count == 1 and "memory" or "memories"
                lines[i] = ("- %s/%s/ (%d %s)"):format(a.scope, e.path, e.count, noun)
            else
                lines[i] = ("- %s/%s (%s) %s"):format(a.scope, e.id, e.kind, e.description)
            end
        end
        if type(page.next) == "number" then
            lines[#lines+1] = "More entries: repeat memory_list with offset " .. page.next
        end
        return table.concat(lines, "\n")
    end,
})
