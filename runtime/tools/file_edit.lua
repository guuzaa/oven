local function valid(edits)
    if type(edits) ~= "table" then return false, "file_edit: 'edit' must be an array" end
    if #edits == 0 then return false, "file_edit: 'edit' must hold at least one edit" end
    for i, edit in ipairs(edits) do
        for _, key in ipairs({"old_string", "new_string"}) do
            if type(edit) ~= "table" or type(edit[key]) ~= "string" then
                return false, ("file_edit: edit[%d] is missing '%s' string argument"):format(i-1, key)
            end
        end
    end
    return true
end

local function diff(edits, lines)
    local out = {}
    for i, edit in ipairs(edits) do
        local first = lines and lines[i]
        diff_lines(out, "-", edit.old_string, first)
        diff_lines(out, "+", edit.new_string, first)
    end
    return table.concat(out, "\n")
end

-- Each replacement sees the previous result. Publish only after the whole batch succeeds.
local function sequential(file, edits)
    local text, lines = file.content, {}
    for i, edit in ipairs(edits) do
        local old = edit.old_string
        local start, stop = text:find(old, 1, true)
        check(start, ("edit[%d]: old_string not found in %s"):format(i-1, file.path))
        local matches, cursor = 1, stop + 1
        if old == "" then
            matches = utf8.len(text) + 1
        else
            while true do
                local pos = text:find(old, cursor, true)
                if not pos then break end
                matches, cursor = matches + 1, pos + #old
            end
        end
        check(matches == 1, ("edit[%d]: old_string matched %d times in %s; add more surrounding context so it matches exactly once"):format(i-1, matches, file.path))
        local prefix = text:sub(1, start-1)
        local _, count = prefix:gsub("\n", "")
        lines[i] = count + 1
        text = prefix .. edit.new_string .. text:sub(stop+1)
    end
    return {text=text,lines=lines}
end

oven.register_tool({
    name = "file_edit",
    gates = { "text.batch" },
    operations = { "fs.snapshot", "text.batch", "fs.write" },
    view = function(a)
        local v = label("Edited",a.path)
        if valid(a.edit) then v.detail = diff(a.edit) end
        return v
    end,
    exclusive = true,
    execute = function(a, ctx, self)
        local path = required(a, "path", "file_edit")
        check(valid(a.edit))
        local file = oven.fs.snapshot({path=path})
        local result
        if #a.edit >= 8 and #file.content >= 65536 then
            result = oven.text.batch({text=file.content, edit=a.edit})
        end
        if type(result) ~= "table" then result = sequential(file, a.edit) end
        oven.fs.write({path=path, content=result.text, expected_version=file.version})
        return {path=file.path, edits=#a.edit, before=#file.content, after=#result.text}, diff(a.edit, result.lines)
    end,
    description = "Edit a file by replacing text. `edit` is an array of {old_string, new_string} objects applied in order; a single-element array is one edit. Each old_string must match exactly once, so include enough surrounding context to make it unique.",
    parameters = {
        type = "object",
        properties = {
            path = file_path,
            edit = {
                type = "array",
                description = "Edits to apply to the file, in order.",
                items = {
                    type = "object",
                    properties = {
                        old_string = { type = "string", description = "The exact text to replace; it must match exactly once." },
                        new_string = { type = "string", description = "The replacement text." },
                    },
                    required = { "old_string", "new_string" },
                },
            },
        },
        required = { "path", "edit" },
    },
    render = function(file)
        return ("edited %s: %d edit(s), %d bytes -> %d bytes"):format(
            file.path, file.edits, file.before, file.after)
    end,
})
