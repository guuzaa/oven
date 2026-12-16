-- Extract readable Markdown without building a DOM. The HTTP host bounds input size.
local html = {}
lib.html = html

function html.is_html(page)
    local media = trimmed(page.content_type:match("^[^;]*"):lower())
    if media then return media == "text/html" or media == "application/xhtml+xml" end
    local start = page.body:find("%S") or 1
    local prefix = page.body:sub(start, start + 63):lower()
    return prefix:match("^<!doctype%s+html") or prefix:match("^<html[%s>]")
        or prefix:match("^<head[%s>]") or prefix:match("^<body[%s>]")
end

local entities = {
    amp="&", lt="<", gt=">", quot='"', apos="'", nbsp=" ", ensp=" ", emsp=" ",
    copy="©", reg="®", trade="™", hellip="…", ndash="–", mdash="—", bull="•",
    lsquo="‘", rsquo="’", ldquo="“", rdquo="”", laquo="«", raquo="»",
    times="×", divide="÷", euro="€", pound="£", yen="¥", middot="·", rarr="→",
}
local function decode(s)
    return (s:gsub("&(#?[%w]+);", function(key)
        if key:sub(1,1) ~= "#" then return entities[key] end
        local n
        if key:match("^#[xX]%x+$") then n = tonumber("0" .. key:sub(2))
        elseif key:match("^#%d+$") then n = tonumber(key:sub(2)) end
        if not n then return nil end
        if n <= 0 or n > 0x10ffff or (n >= 0xd800 and n <= 0xdfff) then return "�" end
        return utf8.char(n)
    end))
end

-- Consume attributes with a forward-only cursor. A quoted value can contain
-- both '>' and text that looks like a second attribute.
local function attributes(s, pos)
    local attrs = {}
    while pos <= #s do
        local _, stop = s:find("^%s*", pos)
        pos = stop + 1
        local c = s:sub(pos,pos)
        if c == ">" then return pos + 1, attrs end
        if c == "<" then return pos, attrs end
        local _, last, key = s:find("^([^%s=<>/]+)%s*=", pos)
        if last then
            local _, eq = s:find("^%s*", last + 1)
            pos = eq + 1
            local quote = s:sub(pos,pos)
            local value
            if quote == '"' or quote == "'" then
                local close = s:find(quote, pos + 1, true)
                if not close then return #s + 1, attrs end
                value, pos = s:sub(pos + 1, close - 1), close + 1
            else
                local _, finish = s:find("^[^%s<>]*", pos)
                value, pos = s:sub(pos, finish), finish + 1
            end
            key = key:lower()
            if key == "href" or key == "src" or key == "alt" or key == "start" then
                attrs[key] = decode(value)
            end
        else
            local _, finish = s:find("^[^%s<>]+", pos)
            pos = (finish or pos) + 1
        end
    end
    return pos, attrs
end

local skip = {script=true, style=true, noscript=true, template=true}
local function scan(s, text, tag)
    local pos, lower = 1
    while pos <= #s do
        local i = s:find("<", pos, true) or (#s + 1)
        if i > pos then text(s:sub(pos, i - 1)) end
        if i > #s then break end
        local _, last, closing, name = s:find("^<(/?)(%a[%w:_%-]*)", i)
        if last then
            name = name:lower()
            local attrs
            pos, attrs = attributes(s, last + 1)
            if skip[name] and closing == "" then
                lower = lower or s:lower()
                local _, stop = lower:find("</" .. name .. "%s*>", pos)
                if not stop then break end
                pos = stop + 1
            else
                tag(name, closing == "/", attrs)
            end
        elseif s:sub(i,i+3) == "<!--" then
            pos = (s:find("-->", i+4, true) or #s) + 3
        elseif s:sub(i,i+1) == "<!" or s:sub(i,i+1) == "<?" then
            pos = (s:find(">", i+2, true) or #s) + 1
        else
            text("<")
            pos = i + 1
        end
    end
end

local blocks = {title=true, p=true, div=true, article=true, section=true, main=true, header=true,
    footer=true, aside=true, nav=true, figure=true, figcaption=true, address=true}
local marks = {strong="**", b="**", i="*", em="*", del="~~", s="~~", code="`"}

-- Keep only the strongest pending separator. This folds whitespace between
-- adjacent elements and avoids trailing blank lines at the end of a page.
local space, line, paragraph = 1, 2, 3
local separators = {" ", "\n", "\n\n"}

function html.to_markdown(body)
    local out, lists = {}, {}
    local pending, link, pre, columns, first_row = 0, nil, nil, 0, false
    local function gap(n)
        pending = math.max(pending, n)
    end
    local function emit(value)
        if value == "" then return end
        if #out > 0 and pending > 0 then
            out[#out+1] = separators[pending]
        end
        pending = 0
        out[#out+1] = value
    end
    local function text(value)
        value = decode(value)
        if pre then pre[#pre+1] = value; return end
        value = value:gsub("%s+", " ")
        if value:sub(1,1) == " " and (out[#out] or ""):sub(-1) ~= " " then gap(space) end
        emit(trimmed(value) or "")
        if value:sub(-1) == " " then gap(space) end
    end
    local function close_pre()
        local code = table.concat(pre):gsub("^\r?\n", "")
        local size = 3
        for run in code:gmatch(marks.code .. "+") do size = math.max(size, #run+1) end
        local fence = marks.code:rep(size)
        emit(fence .. "\n" .. code .. (code:sub(-1) == "\n" and "" or "\n") .. fence)
        pre = nil
        gap(paragraph)
    end
    scan(body, text, function(name, close, a)
        if pre then
            if name == "pre" and close then close_pre()
            elseif name == "br" then text("\n") end
        elseif name == "pre" and not close then
            gap(paragraph)
            pre = {}
        elseif blocks[name] or name:match("^h[1-6]$") or name == "blockquote" then
            gap(paragraph)
            if not close and name == "blockquote" then emit("> ")
            elseif not close and name:match("^h[1-6]$") then emit(("#"):rep(tonumber(name:sub(2))) .. " ") end
        elseif name == "br" then gap(line)
        elseif name == "hr" then gap(paragraph); emit("---"); gap(paragraph)
        elseif marks[name] then
            if close then pending = 0 end
            emit(marks[name])
        elseif name == "a" then
            if close and link then
                pending = 0
                emit("](" .. link .. ")")
                link = nil
            elseif not close and a.href then
                link = a.href
                emit("[")
            end
        elseif name == "img" and not close then
            if a.src then emit("![" .. (a.alt or "") .. "](" .. a.src .. ")")
            else emit(a.alt or "") end
        elseif name == "ul" or name == "ol" then
            if close and #lists > 0 then lists[#lists] = nil end
            gap(#lists == 0 and paragraph or line)
            if not close then
                lists[#lists+1] = {number=name == "ol" and (tonumber(a.start) or 1)}
            end
        elseif name == "li" and not close then
            gap(line)
            local list, marker = lists[#lists], "- "
            if list and list.number then
                marker = list.number .. ". "
                list.number = list.number + 1
            end
            emit(("  "):rep(math.min(16, math.max(0,#lists-1))) .. marker)
        elseif name == "table" then
            gap(paragraph)
            first_row = not close
        elseif name == "tr" then
            if close and columns > 0 then
                pending = 0
                emit(" |")
                if first_row then gap(line); emit("|" .. (" --- |"):rep(columns)) end
                first_row = false
            end
            columns = 0
            gap(line)
        elseif (name == "th" or name == "td") and not close then
            if columns > 0 then pending = 0 end
            emit(columns == 0 and "| " or " | ")
            columns = columns + 1
        end
    end)
    if pre then close_pre() end
    if #out == 0 then return "" end
    return table.concat(out) .. "\n"
end
