// @plugin review
// @api 1
// @capabilities command, prompt
oven.registerCommand({
  name: "review",
  description: "Review the current changes",
  run(ctx, args) {
    return {
      user_input: args || "Review current changes",
      instructions: ["Check correctness and test coverage. Cite file and line numbers."],
    };
  },
});
