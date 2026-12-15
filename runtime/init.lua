-- This file ships inside Oven. The user profile can replace any declaration.
oven.set_commands({"loop"})
oven.set_tools({
    "file_read", "file_write", "file_edit", "glob", "grep", "bash",
    "web_fetch", "answer", "todo_write", "skill_read",
    "memory_list", "memory_search", "memory_read", "memory_write", "memory_forget",
    "task", "task_output", "list_models",
})
oven.set_prompt({ system = prompts.system, main = prompts.main, context = true, memory = prompts.memory })
oven.register_mode({ name = "agent" })
oven.register_mode({ name = "plan", instructions = prompts.plan })
oven.register_mode({ name = "ask", instructions = prompts.ask })
oven.register_agent({
    name = "explore",
    description = "read-only search and reading; it cannot change anything",
    read_only = true,
    instructions = "You may only read: search, read files, walk directories. You cannot " ..
        "write, edit or run anything, so report what should change instead of changing it. Name the files " ..
        "and line numbers you found.",
})
oven.register_agent({
    name = "general",
    description = "every tool, including writes and shell commands",
    read_only = false,
    instructions = "You have the full tool set. Nobody can answer questions while you " ..
        "work, so make the reasonable assumption, state it in your answer, and carry on.",
})
oven.checklist({ mode = "plan", after = 5, dismiss_finished = true, show_changes = true })
