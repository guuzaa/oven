// @plugin loop
// @api 1
// @capabilities command, tool, before_step, after_tool_call, before_finish, status, emit

oven.registerCommand({
  name: "loop",
  description: "Implement and review a change until its goal is met. /loop <goal>",
  run(ctx, goal) {
    if (!goal.trim()) throw Error("Usage: /loop <goal>");
    ctx.turn.state.round = 1;
    return { user_input: goal };
  },
});
oven.registerTool({
  name: "loop_retry",
  description: "Request another implementation cycle for a specific, fixable review finding.",
  parameters: {
    type: "object",
    properties: {
      action: { type: "string", description: "Concrete next action in the user's language." },
    },
    required: ["action"],
    additionalProperties: false,
  },
  execute(args, ctx) {
    const s = ctx.turn.state;
    if (!s.review || s.stalled || s.pending) throw Error("Retry unavailable");
    const action = args.action.trim();
    if (!action || encodeURIComponent(action).replace(/%../g, "x").length > 1024)
      throw Error("Expected an action of 1–1024 bytes");
    const key = action.replace(/\s+/g, " ").toLowerCase();
    if (s.previous === key) return (s.stalled = "The same fix was requested twice in a row.");
    s.pending = key;
    return action;
  },
});
oven.on("after_tool_call", (ctx) => {
  const s = ctx.turn.state;
  if (s.round && !s.review && ctx.outcome === "success") s.used_tool = true;
});
oven.on("before_step", async (ctx) => {
  const s = ctx.turn.state;
  if (!s.round) return;
  if (s.pending) {
    s.previous = s.pending;
    delete s.pending;
    s.round++;
    s.review = s.used_tool = false;
  }
  const phase = s.review ? "Review" : "Implement";
  if (phase !== s.phase) {
    s.phase = phase;
    await oven.status({ text: phase + " " + s.round, current: s.review ? 2 : 1, total: 2 });
    await oven.emit("phase", { phase, round: s.round });
  }
  const prefix = "Change cycle " + s.round + ". ";
  if (s.stalled)
    return {
      tools: [],
      instruction:
        prefix +
        s.stalled +
        " Stop retrying. Explain the remaining gap,\nthe evidence and what would unblock progress in the user's language.",
    };
  if (s.review)
    return {
      tools: ["glob", "grep", "file_read", "loop_retry"],
      instruction:
        prefix +
        "Review the work against the user's original change goal.\nInspect the relevant files and test evidence. Do not edit. If a specific gap remains\nthat you can fix, call loop_retry once with the next action, if available.\nOtherwise summarize the result and checks in the user's language. Explain any\nblocker or remaining gap. Use plain language without verdict codes.",
    };
  return {
    instruction:
      prefix +
      "Implement the user's change goal. Address any gaps from\nthe preceding review. Stay within scope, run appropriate checks and report evidence.\nIf blocked, explain what is missing. Do not emit a review verdict.",
  };
});
oven.on("before_finish", async (ctx) => {
  const s = ctx.turn.state;
  if (!s.round) return;
  if (!s.review) {
    s.review = true;
    if (s.round > 1 && !s.used_tool)
      s.stalled = "The last implementation retry had no successful tool calls.";
    return { action: "continue", instruction: "Start the read-only review now." };
  }
  await oven.status(null);
  delete s.round;
});
