({
  description:
    "Replace the session TODO list with the given JSON array. Always send the\ncomplete list (full replace, not a patch). Use short stable ids. At most\none item may be in_progress. Call this before starting multi-step work and\nagain after each step's status changes.",
  parameters: {
    additionalProperties: false,
    properties: {
      todos: {
        items: {
          additionalProperties: false,
          properties: {
            content: { maxLength: 200, minLength: 1, type: "string" },
            id: { maxLength: 64, minLength: 1, type: "string" },
            status: { enum: ["pending", "in_progress", "completed", "cancelled"], type: "string" },
          },
          required: ["id", "content", "status"],
          type: "object",
        },
        maxItems: 40,
        type: "array",
      },
    },
    required: ["todos"],
    type: "object",
  },
  operations: ["todo.replace"],
  exclusive: true,
  driver_only: true,
  plan_only: true,
  preview(a, preview, ctx) {
    return { summary: ctx.summary ? "todo_write · " + ctx.summary : "todo_write", collapse: false };
  },
  execute(a, ctx, { request }) {
    const items = request("todo.replace", a);
    const count = (s) => items.filter((i) => i.status === s).length;
    return [
      items.length +
        " todos (" +
        count("in_progress") +
        " in_progress, " +
        count("completed") +
        " completed)",
    ];
  },
});
