({
  description:
    "Delegate with description and a self-contained prompt. A subagent has its own conversation and returns its final answer. It cannot ask the user questions or delegate further. Use name and prompt to continue the same conversation after current work finishes. Add interrupt=true to cancel current and queued work first, or use only name and interrupt=true to stop. Look up names with task_output. Roles:",
  parameters: {
    properties: {
      background: {
        description: "Start it and return immediately instead of waiting for the result.",
        type: "boolean",
      },
      long_running: {
        description: "For substantial work only. Run this prompt in the background with the configured long task budget. You can check, interrupt or redirect it by name.",
        type: "boolean",
      },
      description: {
        description: "Short label for this subagent, shown to the user. Not a prompt.",
        type: "string",
      },
      name: {
        description: "Existing subagent, e.g. explore#1. Omit for a new task.",
        type: "string",
      },
      interrupt: {
        description: "Stop this agent's work immediately. Include a prompt to redirect it.",
        type: "boolean",
      },
      model: {
        description:
          "Omit, leave blank, or use default to inherit your model on spawn and keep the subagent's model on follow-up or redirect. A qualified ID such as vendor/default selects that model explicitly.",
        type: "string",
      },
      reasoning_effort: {
        description:
          "Inherits your effort on spawn and the subagent's effort on follow-up. Use default for the provider default.",
        type: "string",
        enum: ["default", "on", "none", "minimal", "low", "medium", "high", "xhigh", "max"],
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
    type: "object",
  },
  operations: ["agent.spawn", "agent.control"],
  gates: ["agent.spawn", "agent.control"],
  service: "agents",
  driver_only: true,
  configure(roles) {
    const names = Array.isArray(roles) ? roles : [];
    const description =
      this.description +
      names.map((r) => " `" + (r.name ?? "") + "` — " + (r.description ?? "") + ";").join("") +
      " New subagents inherit your model. Follow-ups keep the subagent's model. Use `list_models` to choose an override. If the user writes to you while you wait on one, it moves to the background so you can answer, and its report reaches you when it finishes. In plan mode only the read-only roles may run.";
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
    if (trim(a.name))
      return label(a.interrupt ? (trim(a.prompt) ? "Redirect" : "Stop") : "Follow up", a.name);
    return {
      summary:
        typeof a.description === "string"
          ? "Agent" + (typeof a.role === "string" ? " " + a.role : "") + ": " + a.description
          : "task",
    };
  },
  execute(a, ctx, { request, required }) {
    let r;
    const long_running = a.long_running === true;
    const background = long_running || a.background === true;
    const requested = trim(a.model);
    const model = requested === "default" ? undefined : requested;
    const reasoning_effort = a.reasoning_effort;
    if (reasoning_effort !== undefined)
      check(trim(reasoning_effort), "task: invalid reasoning_effort");
    if (a.name !== undefined) {
      const name = trim(required("name"));
      check(name, "task: expected a subagent name");
      check(a.role === undefined, "task: a follow-up keeps the original role");
      const interrupt = a.interrupt === true;
      const prompt = interrupt && a.prompt === undefined ? undefined : trim(required("prompt"));
      check(prompt || (interrupt && a.prompt === undefined), "task: expected a non-empty prompt");
      check(prompt || (!model && !reasoning_effort), "task: model options require a prompt");
      check(prompt || !long_running, "task: long_running requires a prompt");
      r = request("agent.control", {
        name,
        prompt,
        interrupt,
        model,
        reasoning_effort,
        background,
        long_running,
      });
      if (r.stopping) return ["[Stopping " + r.name + "]"];
    } else {
      check(!a.interrupt, "task: interrupt requires a name");
      const label = trim(required("description"));
      const prompt = trim(required("prompt"));
      check(label && prompt, "task: expected a non-empty description and prompt");
      const role = typeof a.role === "string" ? a.role : ctx.roles[0]?.name;
      check(role, "task: no roles are available");
      const selected = ctx.roles.find((r) => r.name === role);
      const names = (roles) => roles.map((r) => r.name).join(", ");
      check(selected, "task: unknown role '" + role + "'; available: " + names(ctx.roles));
      check(
        !ctx.planning || selected.read_only,
        "task: role '" +
          role +
          "' writes; plan mode allows only " +
          (names(ctx.roles.filter((r) => r.read_only)) || "no roles; use your own tools"),
      );
      r = request("agent.spawn", {
        label,
        prompt,
        role,
        model,
        reasoning_effort,
        background,
        long_running,
      });
    }
    if (r.background)
      return [
        "[" +
          r.name +
          (r.detached
            ? " is still running: the user wrote to you, so it moved to the background."
            : a.name
              ? " follow-up accepted in the background."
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
