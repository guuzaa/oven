oven.register_tool({
    name = "web_fetch",
    operations = { "http.get", "text.markdown" },
    description = "Fetch an http(s) URL and return the page as markdown. Non-HTML responses are returned unchanged. Nothing is written to disk.",
    parameters = {
        type = "object",
        properties = {
            url = {
                type = "string",
                description = "Absolute http or https URL to fetch.",
            },
        },
        required = { "url" },
    },
    view = function(a) return label("Fetched",a.url) end,
    execute = function(a, ctx)
        local page = call("http.get", {url=required(a,"url","web_fetch")})
        local media = page.content_type:match("^([^;]*)"):lower()
        local prefix = page.body:sub(page.body:find("%S") or 1):sub(1,64):lower()
        local html = prefix:match("^<!doctype html") or prefix:match("^<html") or
            prefix:match("^<head") or prefix:match("^<body")
        media = trimmed(media)
        if media == "text/html" or media == "application/xhtml+xml" or (not media and html) then
            local result = call("text.markdown", {text=page.body}):reverse():gsub("^%s+", ""):reverse()
            return result ~= "" and result .. "\n" or ""
        end
        return page.body
    end,
})
