oven.register_tool({
    name = "glob",
    gates = { "search.glob" },
    operations = { "search.glob" },
    view = search_view("Found", false),
    delegate = "glob",
    execute = function(a, ctx, self)
        required(a, "pattern", "glob")
        a.limit = limit(a.limit, self.limit)
        a.line_bytes = self.line_bytes
        return call("search.glob", a)
    end,
    description = "Find files by glob pattern. Patterns support `**` for recursive matches. Results are paths relative to the workspace root, usable directly by file_read/file_edit. Respects .gitignore.",
    parameters = {
        type = "object",
        properties = {
            pattern = { type = "string", description = "Glob pattern, e.g. \"**/*.rs\" or \"src/**/*.md\"." },
            path = { type = "string", description = "Directory to search within, relative to the workspace root. Defaults to root." },
            limit = { type = "integer", description = "Maximum number of results to return. Defaults to 100." },
        },
        required = { "pattern" },
    },
    limit = 100,
    render = function(result)
        table.sort(result.matches)
        return render_matches(result.matches, result.limit)
    end,
})
