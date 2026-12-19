({
  description:
    "Delegate a self-contained task to a subagent with its own context window. The subagent cannot see this conversation, so `prompt` must stand alone, and only its final answer comes back, so ask for a concise result. Subagents run concurrently with you, cannot ask the user anything, and cannot spawn their own subagents. Roles:",
  parameters: {
    properties: {
      background: {
        description: "Start it and return immediately instead of waiting for the result.",
        type: "boolean",
      },
      description: {
        description: "Short label for this subagent, shown to the user. Not a prompt.",
        type: "string",
      },
      model: {
        description:
          "Model for the subagent, e.g. `deepseek/deepseek-v4-flash`. Defaults to your model; see `list_models` for what is available.",
        type: "string",
      },
      prompt: {
        description:
          "The task, in full: the subagent does not see this conversation, and only its final answer comes back.",
        type: "string",
      },
      role: {
        description: "Which subagent to run. Defaults to the first listed role.",
        enum: {},
        type: "string",
      },
    },
    required: ["description", "prompt"],
    type: "object",
  },
  operations: ["agent.spawn"],
  service: "agents",
  driver_only: true,
  configure(roles) {
    const names = Array.isArray(roles) ? roles : [];
    const description =
      this.description +
      names.map((r) => " `" + (r.name ?? "") + "` — " + (r.description ?? "") + ";").join("") +
      " By default a subagent runs on your model; pass `model` to run it on another, and ask `list_models` which models exist. If the user writes to you while you wait on one, it moves to the background so you can answer, and its report reaches you when it finishes. In plan mode only the read-only roles may run.";
    const properties = this.parameters.properties;
    return {
      ...this,
      description,
      parameters: {
        ...this.parameters,
        properties: { ...properties, role: { ...properties.role, enum: names.map((r) => r.name) } },
      },
    };
  },
  preview(a) {
    return {
      summary:
        typeof a.description === "string"
          ? "Agent" + (typeof a.role === "string" ? " " + a.role : "") + ": " + a.description
          : "task",
    };
  },
  execute(a, ctx, { request, required }) {
    const label = required("description"),
      prompt = required("prompt");
    const role = typeof a.role === "string" ? a.role : ctx.roles[0]?.name;
    check(role, "task: no roles are available");
    const selected = ctx.roles.find((r) => r.name === role);
    const names = (roles) => roles.map((r) => r.name).join(", ");
    check(selected, "task: unknown role '" + role + "'; available: " + names(ctx.roles));
    check(
      ctx.mode !== "plan" || selected.read_only,
      "task: role '" +
        role +
        "' writes; plan mode allows only " +
        (names(ctx.roles.filter((r) => r.read_only)) || "no roles; use your own tools"),
    );
    const r = request("agent.spawn", {
      label,
      prompt,
      role,
      model: trim(a.model),
      background: a.background === true,
    });
    if (r.background)
      return [
        "[" +
          r.name +
          (r.detached
            ? " is still running: the user wrote to you, so it moved to the background."
            : " started in the background.") +
          " You will be told when it finishes, with its report.]",
      ];
    return [
      "[" +
        r.name +
        " " +
        r.progress +
        "]" +
        (r.error ? "\n" + r.error : r.report ? "\n\n" + r.report : ""),
    ];
  },
});
