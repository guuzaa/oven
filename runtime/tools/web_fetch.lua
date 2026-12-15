oven.register_tool({
    name = "web_fetch",
    operations = { "http.get" },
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
    execute = function(a)
        local page = call("http.get", {url=required(a,"url","web_fetch")})
        if lib.html.is_html(page) then
            return lib.html.to_markdown(page.body)
        end
        return page.body
    end,
})
