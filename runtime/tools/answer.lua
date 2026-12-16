local function parse(a)
    local question = trimmed(a.question)
    check(question, "answer: empty question")
    local request = {question=question}
    if a.options ~= nil then
        check(type(a.options)=="table" and oven.is_array(a.options), "answer: expected options array")
        check(#a.options <= 4, "answer: too many options (max 4)")
        request.options = a.options
        for _, option in ipairs(a.options) do
            check(type(option)=="table", "answer: invalid option")
            option.label = trimmed(option.label)
            check(option.label, "answer: empty option label")
            check(option.description == nil or option.description == oven.null or type(option.description)=="string", "answer: invalid description")
            option.description = trimmed(option.description)
        end
    end
    request.options = request.options or oven.array()
    return request
end
oven.register_tool({
    name = "answer",
    operations = { "ui.ask" },
    description = "Ask the user a question and wait for their answer. Use it when the request\nis ambiguous, when a choice changes what you are about to build, or before\nsomething hard to undo. Offer the two to four concrete answers you are\nchoosing between. Put choices in the options array and keep them out of the\nquestion text. The user can always type a different answer. Keep the\nquestion short and specific. Do not use it to report progress or to ask\nfor permission to run a tool.",
    parameters = {
        type = "object",
        required = { "question" },
        additionalProperties = false,
        properties = {
            question = {
                type = "string",
                minLength = 1,
                description = "The question, shown to the user verbatim.",
            },
            options = {
                type = "array",
                maxItems = 4,
                description = "Concrete answers to choose from. Omit to ask for free text.",
                items = {
                    type = "object",
                    required = { "label" },
                    additionalProperties = false,
                    properties = {
                        label = {
                            type = "string",
                            minLength = 1,
                        },
                        description = {
                            type = "string",
                        },
                    },
                },
            },
        },
    },
    view = function(a) return label("Asked",a.question) end,
    exclusive = true, driver_only = true, parse = parse,
    execute = function(a, ctx)
        local reply = oven.ui.ask(parse(a))
        if reply.kind == "declined" then return "the user skipped the question without answering" end
        local answer = reply.answer
        local cut = utf8.offset(answer, 4000)
        if cut and utf8.len(answer) > 4000 then answer = answer:sub(1, cut-1) .. "…" end
        return "the user answered: " .. answer, answer
    end,
})
