// @plugin plan-execute
// @api 1
// @capabilities before_step, before_finish
oven.on("before_step", (ctx) => {
  if (!ctx.turn.state.executing)
    return {
      tools: ["glob", "grep", "file_read"],
      instruction: "Inspect the project, then return a short plan. Do not edit files yet.",
    };
});
oven.on("before_finish", (ctx) => {
  if (!ctx.turn.state.executing) {
    ctx.turn.state.executing = true;
    return { action: "continue", instruction: "Carry out your plan, then verify the result." };
  }
});
