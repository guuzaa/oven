const count = require("count");
oven.registerCommand({
  name: "review",
  panel: "Code review",
  description: "Review current changes",
  run: (_, args) => ({
    user_input: args || "Review current changes",
    instructions: [oven.skills.review],
  }),
});
oven.registerTool({
  name: "count_characters",
  description: "Count Unicode code points in text",
  parameters: { type: "object", properties: { text: { type: "string" } }, required: ["text"] },
  execute: (args) => ({ count: count(args.text) }),
});
oven.on("session_start", () => oven.notify("Review ready. Try /review or /explain."));
