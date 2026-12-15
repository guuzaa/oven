oven.register_tool({
    name = "file_write",
    gates = { "fs.write" },
    operations = { "fs.write" },
    view = function(a)
        local view = label("Wrote", a.path)
        if type(a.content) == "string" then
            local out = {}
            diff_lines(out, "+", a.content)
            view.detail = table.concat(out, "\n")
        end
        return view
    end,
    exclusive = true,
    execute = function(a, ctx, self)
        return call("fs.write", {path=required(a,"path","file_write"), content=required(a,"content","file_write")})
    end,
    description = "Write text content to a file, creating parent directories as needed. Overwrites.",
    parameters = {
        type = "object",
        properties = {
            path = file_path,
            content = { type = "string", description = "The text content to write." },
        },
        required = { "path", "content" },
    },
    render = function(file)
        return ("wrote %d bytes to %s"):format(file.bytes, file.path)
    end,
})
