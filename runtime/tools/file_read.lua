oven.register_tool({
    name = "file_read",
    gates = { "fs.read", "fs.stat", "fs.list", "fs.snapshot" },
    operations = { "fs.read" },
    view = function(a) return label("Read", a.path) end,
    delegate = "fs",
    execute = function(a, ctx, self)
        local path = required(a, "path", "file_read")
        return oven.fs.read({path=path, offset=math.max(1, limit(a.offset, 1)), limit=limit(a.limit, 0), allow_partial=true})
    end,
    description = "Read a UTF-8 text file. Returns selected source lines with their 1-based line numbers in the format `<line>:<content>`, along with the file path and returned line range. Optionally restrict the range with `offset` and `limit`.",
    parameters = {
        type = "object",
        properties = {
            path = file_path,
            offset = { type = "integer", description = "1-based first line to read. Defaults to 1." },
            limit = { type = "integer", description = "Maximum number of lines to read. Defaults to all." },
        },
        required = { "path" },
    },
    render = function(file)
        local out = { "file: ", file.path, "\nlines: " }
        if #file.lines == 0 then return table.concat(out) .. "empty\n" end
        out[4] = ("%d-%d\n\n"):format(file.offset, file.offset + #file.lines - 1)
        for i, text in ipairs(file.lines) do
            out[#out + 1] = (file.offset + i - 1) .. ":" .. text
        end
        if file.truncated then
            out[#out + 1] = "\n[truncated at 64 KiB; use offset and limit for a smaller range]"
        end
        return table.concat(out)
    end,
})
