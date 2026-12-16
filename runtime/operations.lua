-- Shared by embedded tools, user profiles and approved plugin callbacks.
-- The host supplies the transport and checks each operation independently.
local oven, request, scope = ...
local aliases = {}
local function operation(id, key, alias, audience)
    local group, name = id:match("^(%a+)%.(%a+)$")
    if scope ~= "bundled" then
        if audience == "bundled" then return end
        if scope ~= "profile" and (audience ~= "shared" or not scope[group]) then return end
    end
    oven[group] = oven[group] or {}
    local function invoke(arg, options)
        local args = {}
        if arg == nil and (not key or id == "agent.reports") then arg = {} end
        if type(arg) == "table" then
            for k, v in pairs(arg) do args[k] = v end
        else
            assert(key and type(arg) == "string", "expected a string or options table")
            if id == "fs.write" and type(options) == "string" then
                args.content = options
            elseif options ~= nil then
                assert(type(options) == "table", "expected an options table")
                for k, v in pairs(options) do args[k] = v end
            end
            args[key] = arg
        end
        if id == "search.glob" then
            args.limit = args.limit or 100
        elseif id == "search.grep" then
            args.limit = args.limit or 200
            args.line_bytes = args.line_bytes or 200
        elseif id == "process.run" then
            args.timeout_ms = args.timeout_ms or (args.timeout_secs or 300) * 1000
        elseif id == "memory.list" then
            args.offset = args.offset or 0
            args.limit = args.limit or 20
        elseif id == "memory.search" then
            args.limit = args.limit or 5
        end
        return request(id, args)
    end
    oven[group][name] = invoke
    if alias then aliases[invoke] = alias end
end

operation("fs.read", "path", "file_read", "shared")
operation("fs.stat", "path", nil, "shared")
operation("fs.list", "path", nil, "shared")
operation("search.glob", "pattern", "glob", "shared")
operation("search.grep", "pattern", "grep", "shared")

operation("fs.snapshot", "path")
operation("fs.write", "path", "file_write")
operation("process.run", "command", "bash")
operation("http.get", "url")
operation("text.batch")
operation("memory.list", "scope")
operation("memory.read", "id")
operation("memory.search", "query")
operation("skills.read", "id")
operation("models.list")
operation("agent.reports", "name")

operation("ui.ask", nil, nil, "bundled")
operation("todo.replace", nil, nil, "bundled")
operation("memory.put", nil, nil, "bundled")
operation("memory.forget", nil, nil, "bundled")
operation("agent.spawn", nil, nil, "bundled")

-- Editing is a composite tool, available as a direct binding only.
if scope == "profile" then oven.fs.edit = "file_edit" end
return aliases
