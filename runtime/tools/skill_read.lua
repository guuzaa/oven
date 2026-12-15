oven.register_tool({
    name = "skill_read",
    operations = { "skills.read" },
    description = "Load the full content of a skill by id. Skills are guidance modules; the system prompt only lists their descriptions.",
    parameters = {
        type = "object",
        properties = {
            skill_id = {
                type = "string",
                description = "Skill id, e.g. \"files\".",
            },
        },
        required = { "skill_id" },
    },
    service = "skills",
    execute = function(a, ctx)
        return call("skills.read", {id=required(a, "skill_id", "skill_read")})
    end,
})
