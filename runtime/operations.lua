-- A function used directly as a binding inherits the bundled declaration.
-- In a Lua executor the same function yields a single concrete host request.
local yield = yield_request
yield_request = nil
local operations, aliases = {}, {}
local function operation(group, name, target, key)
    operations[group] = operations[group] or {}
    local function invoke(arg, options)
        local args = arg
        if type(arg) == "string" then
            args = {}
            if type(options) == "table" then
                for k, v in pairs(options) do args[k] = v end
            end
            args[key] = arg
            if group == "fs" and name == "write" and type(options) == "string" then
                args.content = options
            end
        end
        assert(type(args) == "table", "expected host arguments")
        if group == "search" then
            args.limit = args.limit or (name == "glob" and 100 or 200)
            args.line_bytes = args.line_bytes or 200
        elseif group == "process" then
            args.timeout_ms = args.timeout_ms or (args.timeout_secs or 300) * 1000
        end
        return yield(group .. "." .. name, args)
    end
    operations[group][name] = invoke
    if target then aliases[invoke] = target end
end
operation("fs", "read", "file_read", "path")
operation("fs", "snapshot", nil, "path")
operation("fs", "stat", nil, "path")
operation("fs", "list", nil, "path")
operation("fs", "write", "file_write", "path")
operations.fs.edit = "file_edit"
operation("search", "glob", "glob", "pattern")
operation("search", "grep", "grep", "pattern")
operation("process", "run", "bash", "command")
