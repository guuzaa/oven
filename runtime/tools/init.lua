-- Each execution is an independent coroutine. Only a host request suspends it.
local tools, oven, lib = {}, {}, {}
function oven.register_tool(tool)
    assert(not tools[tool.name] and type(tool.execute) == "function", "invalid tool")
    tools[tool.name] = tool
end

local function call(op, args)
    return coroutine.yield(op, args)
end
local function check(condition, message)
    if not condition then error(message, 0) end
    return condition
end
local function required(args, key, name)
    check(type(args[key]) == "string", name .. ": missing '" .. key .. "' string argument")
    return args[key]
end
local function trimmed(s)
    if type(s) == "string" then
        local start = s:find("%S")
        if start then
            local stop = #s
            while stop > start and s:sub(stop,stop):match("%s") do stop = stop - 1 end
            return s:sub(start,stop)
        end
    end
end
local function label(verb, arg)
    local text = trimmed(arg)
    return {summary = text and verb .. " " .. text or verb, collapse = true}
end
local function memory_view(verb)
    return function(a)
        local scope, id = trimmed(a.scope), trimmed(a.id)
        return label(verb, scope and id and scope .. "/" .. id)
    end
end
local function search_view(verb, include)
    return function(a)
        if type(a.pattern) ~= "string" then return label(verb) end
        local path, filter = trimmed(a.path), include and trimmed(a.include)
        return {summary = verb .. " " .. a.pattern .. (path and " in " .. path or "") ..
            (filter and " (" .. filter .. ")" or ""), collapse = true}
    end
end
local function diff_lines(out, sign, text, first)
    local pos, n = 1, 0
    while pos <= #text do
        local stop = text:find("\n", pos, true)
        local line = text:sub(pos, stop and stop - 1 or -1)
        if stop then line = line:gsub("\r$", "") end
        out[#out+1] = sign .. " " .. (first and (first + n) .. ":" or "") .. line
        if not stop then break end
        pos, n = stop + 1, n + 1
    end
end
local function limit(n, default)
    if math.type(n) ~= "integer" then return default end
    return math.max(0, n)
end
local file_path = { type = "string", description = "File path relative to the workspace root." }
local function render_matches(matches, max)
    if #matches == 0 then return "(no matches)" end
    if #matches >= max then
        matches[#matches + 1] = ("[truncated at %d results]"):format(max)
    end
    return table.concat(matches, "\n")
end
