oven.register_tool({
    name = "bash",
    gates = { "process.run" },
    operations = { "process.run" },
    view = function(a, preview) return label(preview and "run" or "Ran", a.command) end,
    execute = function(a, ctx, self)
        local command = required(a, "command", "bash")
        local ms = ctx.timeout_ms or self.timeout_secs * 1000
        if a.timeout_secs ~= nil then
            check(math.type(a.timeout_secs) == "integer" and a.timeout_secs >= 1 and a.timeout_secs <= 86400,
                "bash: 'timeout_secs' must be between 1 and 86400")
            ms = a.timeout_secs * 1000
        end
        return call("process.run", {command=command, timeout_ms=ms})
    end,
    description = "Execute a command with the host shell in the workspace root and return stdout/stderr. Uses PowerShell on Windows and bash (falling back to sh) elsewhere. Use for builds, tests, git, etc. Set timeout_secs for commands that need longer than the default 300 seconds.",
    parameters = {
        type = "object",
        properties = {
            command = { type = "string", description = "The command to execute with the host shell." },
            timeout_secs = {
                type = "integer",
                minimum = 1,
                maximum = 86400,
                description = "Seconds to wait before the command is killed. Defaults to 300.",
            },
        },
        required = { "command" },
    },
    timeout_secs = 300,
    render = function(result)
        local text = result.stdout
        if result.stderr ~= "" then
            if text ~= "" then text = text .. "\n" end
            text = text .. "--- stderr ---\n" .. result.stderr
        end
        if result.code ~= 0 then text = text .. "\n[exit code: " .. result.code .. "]" end
        return text ~= "" and text or "(no output)"
    end,
})
