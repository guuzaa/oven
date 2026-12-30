({
  description:
    "Watch one ordinary workspace file for a change, creation or removal, or set a timer (event=after). Returns an ID immediately and reports the event once, without blocking the conversation. Use list or stop with the ID. No shell, file contents or network requests. Only available in an interactive session.",
  parameters: {
    type: "object",
    properties: {
      action: { type: "string", enum: ["start", "list", "stop"] },
      event: { type: "string", enum: ["change", "create", "remove", "after"] },
      path: { type: "string", description: "Relative file path for a file event. Default event is change." },
      seconds: { type: "integer", minimum: 1, maximum: 86400, description: "Timer duration or file watch timeout. File watches default to 24 hours." },
      id: { type: "integer", description: "Watch number to stop." },
    },
  },
  operations: ["session.watch"],
  service: "watches",
  driver_only: true,
  preview(a) {
    return label("Watch", a.path || (a.event === "after" ? a.seconds + "s" : a.action || ""));
  },
  execute(a, ctx, { request }) {
    return [request("session.watch", a)];
  },
});
