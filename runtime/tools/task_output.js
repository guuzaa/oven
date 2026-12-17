({
  description:
    "Report on subagents started with `task`: their status, what they have spent, and the result of a finished one. Omit `name` to list every subagent in this session.",
  parameters: {
    properties: {
      name: {
        description: "Subagent to report on, e.g. `explore#1`. Omit to list all of them.",
        type: "string",
      },
    },
    type: "object",
  },
  operations: ["agent.reports"],
  service: "agents",
  driver_only: true,
  preview(a) {
    return { summary: "Agent status" + (typeof a.name === "string" ? ": " + a.name : "") };
  },
  execute(a, ctx, { request }) {
    const reports = request("agent.reports", { name: trim(a.name) });
    return [
      reports
        .map((r) => r.name + " · " + r.progress + (r.report ? "\n  " + r.report : ""))
        .join("\n") || "no subagents have run in this session",
    ];
  },
});
