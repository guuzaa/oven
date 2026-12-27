({
  description:
    "Execute a command with the host shell in the workspace root and return stdout/stderr. Uses PowerShell on Windows and bash (falling back to sh) elsewhere. Use for builds, tests, git, etc. Set timeout_secs for commands that need longer than the default 300 seconds.",
  parameters: {
    properties: {
      command: { description: "The command to execute with the host shell.", type: "string" },
      timeout_secs: {
        description: "Seconds to wait before the command is killed. Defaults to 300.",
        maximum: 86400,
        minimum: 1,
        type: "integer",
      },
    },
    required: ["command"],
    type: "object",
  },
  operations: ["process.run"],
  preview(a, preview) {
    return label(preview ? "run" : "Ran", a.command);
  },
  execute(a, ctx, { request, required }) {
    const command = required("command");
    let timeout_ms = ctx.timeout_ms ?? 300000;
    if (a.timeout_secs !== undefined) {
      check(
        Number.isInteger(a.timeout_secs) && a.timeout_secs >= 1 && a.timeout_secs <= 86400,
        "bash: 'timeout_secs' must be between 1 and 86400",
      );
      timeout_ms = a.timeout_secs * 1000;
    }
    const r = request("process.run", { command, timeout_ms });
    if (ctx.mode === "ptc") {
      const limit = 4096;
      return [JSON.stringify({
        exitCode: r.code,
        stdout: r.stdout.slice(-limit),
        stderr: r.stderr.slice(-limit),
        truncated: r.stdout.length > limit || r.stderr.length > limit,
      })];
    }
    let text = r.stdout;
    if (r.stderr) text += (text ? "\n" : "") + "--- stderr ---\n" + r.stderr;
    if (r.code !== 0) text += "\n[exit code: " + r.code + "]";
    return [text || "(no output)"];
  },
});
