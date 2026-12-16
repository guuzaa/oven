-- @plugin find-context
-- @api 1
-- @capabilities tool, fs, search
oven.register_tool({
    name = "find_context",
    description = "Show the first regex match in one file with nearby numbered lines.",
    parameters = {
        type = "object",
        properties = {
            path = { type = "string" },
            pattern = { type = "string" },
            radius = { type = "integer", minimum = 0, maximum = 10 },
        },
        required = { "path", "pattern" },
        additionalProperties = false,
    },
    execute = function(args)
        local radius = args.radius or 2
        assert(radius >= 0 and radius <= 10 and radius % 1 == 0, "expected radius 0..10")
        assert(oven.fs.stat(args.path).is_file, "expected a file")
        local result = oven.search.grep(args.pattern, { path = args.path, limit = 1 })
        local hit = result.matches[1]
        if not hit then return "(no matches)" end
        local first = math.max(1, hit.line - radius)
        local file = oven.fs.read(args.path, { offset = first, limit = hit.line + radius - first + 1 })
        local out = {}
        for i, line in ipairs(file.lines) do
            local n = first + i - 1
            out[i] = (n == hit.line and "> " or "  ") .. n .. ": " .. line
        end
        return table.concat(out)
    end,
})
