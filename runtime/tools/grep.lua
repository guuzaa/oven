oven.register_tool({
    name = "grep",
    gates = { "search.grep" },
    operations = { "search.grep" },
    view = search_view("Searched", true),
    delegate = "grep",
    execute = function(a, ctx, self)
        required(a, "pattern", "grep")
        a.limit = limit(a.limit, self.limit)
        a.line_bytes = self.line_bytes
        return call("search.grep", a)
    end,
    description = "Search file contents with a regex. Returns matching lines as path:line:content (paths relative to the workspace root). Respects .gitignore; skips binary files.",
    parameters = {
        type = "object",
        properties = {
            pattern = { type = "string", description = "Regex pattern to search for." },
            path = { type = "string", description = "File or directory to search, relative to the workspace root. Defaults to root." },
            include = { type = "string", description = "Glob filter on file names, e.g. \"*.rs\"." },
            case_insensitive = { type = "boolean", description = "Match ignoring case when true." },
            limit = { type = "integer", description = "Maximum number of matching lines to return. Defaults to 200." },
        },
        required = { "pattern" },
    },
    limit = 200,
    line_bytes = 200,
    render = function(result)
        local lines = {}
        for i, hit in ipairs(result.matches) do
            lines[i] = hit.path .. ":" .. hit.line .. ":" .. hit.text
        end
        return render_matches(lines, result.limit)
    end,
})
