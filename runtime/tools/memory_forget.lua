oven.register_tool({
    name = "memory_forget",
    operations = { "memory.forget" },
    description = "Delete a saved memory by scope and id. Fails when the id is unknown.",
    parameters = {
        type = "object",
        properties = {
            scope = {
                type = "string",
                enum = { "workspace", "user" },
                description = "workspace for this repository, user for personal preferences",
            },
            id = {
                type = "string",
                description = "Memory id to delete.",
            },
        },
        required = { "scope", "id" },
    },
    view = memory_view("Forgot"),
    service = "memory",
    driver_only = true,
    execute = function(a, ctx)
        required(a,"scope","memory_forget")
        required(a,"id","memory_forget")
        call("memory.forget",a)
        return "forgot memory " .. a.scope .. "/" .. a.id
    end,
})
