oven.register_tool({
    name = "memory_search",
    operations = { "memory.search" },
    description = "Find saved memories including those outside the catalog. Supply query terms, tags or status. All terms and tags must match. Draft and deprecated results are historical. Read hits with memory_read.",
    parameters = {
        type = "object",
        properties = {
            tags = {
                type = "array",
                items = {
                    type = "string",
                    minLength = 1,
                },
                minItems = 1,
            },
            status = {
                type = "string",
                enum = { "stable", "draft", "deprecated" },
            },
            query = {
                type = "string",
                minLength = 1,
            },
            scope = {
                type = "string",
                enum = { "workspace", "user" },
                description = "workspace for this repository, user for personal preferences",
            },
            kind = {
                type = "string",
                enum = { "fact", "preference" },
            },
            limit = {
                type = "integer",
                minimum = 1,
                maximum = 20,
            },
        },
    },
    view = memory_view("Searched memories"),
    service = "memory",
    execute = function(a, ctx)
        local err = "memory_search requires a query, tags or valid status and limit 1–20"
        a.limit = a.limit or 5
        check(math.type(a.limit)=="integer" and a.limit>=1 and a.limit<=20,err)
        check(not a.status or a.status=="stable" or a.status=="draft" or a.status=="deprecated",err)
        check(trimmed(a.query) or a.status or (a.tags and #a.tags>0),err)
        for _,tag in ipairs(a.tags or {}) do check(trimmed(tag),err) end
        local hits = call("memory.search",a)
        if #hits == 0 then return "No matching memories" end
        local out = {}
        for i,e in ipairs(hits) do
            out[i] = e.scope .. "/" .. e.id .. " (" .. e.kind .. ", " .. e.status .. ") " ..
                e.description .. (type(e.next)=="string" and " → " .. e.next or "")
        end
        return table.concat(out, "\n")
    end,
})
