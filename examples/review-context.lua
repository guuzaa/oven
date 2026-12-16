-- Put this code in the user profile's runtime.lua string.
-- Look up a local convention and show where it applies in the current code.
oven.register_tool({
    name = "review_context",
    description = "Look up a workspace convention and find its first use.",
    parameters = {
        type = "object",
        required = {"query", "pattern", "path"},
        properties = {
            query = {type="string"}, pattern = {type="string"}, path = {type="string"},
        },
    },
    operations = {"memory.search", "memory.read", "search.grep", "fs.read"},
    execute = function(args)
        local hits = oven.memory.search(args.query, {scope="workspace", limit=1})
        if #hits == 0 then return "No matching workspace note" end
        local note = oven.memory.read(hits[1].id, {scope="workspace"})
        local hit = oven.search.grep(args.pattern, {path=args.path, limit=1}).matches[1]
        if not hit then return note.body end
        local first = math.max(1, hit.line - 1)
        local file = oven.fs.read(hit.path, {offset=first, limit=3})
        return note.body .. "\n" .. hit.path .. ":" .. hit.line .. "\n" .. table.concat(file.lines)
    end,
})
