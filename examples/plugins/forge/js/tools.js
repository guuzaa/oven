const db = require("store"),
  engine = require("engine");
const string = { type: "string" };
function register(name, description, properties, required, advance) {
  oven.registerTool({
    name,
    commandOnly: true,
    description: "During /forge only. " + description,
    parameters: { type: "object", properties, required, additionalProperties: false },
    async execute(args, ctx) {
      const s = ctx.turn.state;
      if (!s.book || s.book.active?.status !== "pending" || s.changed)
        throw Error("Expected an active Forge step with no prior transition");
      // Only publish the new in-memory state after persistence succeeds.
      const draft = JSON.parse(JSON.stringify(s.book));
      const job = draft.active;
      const result = await advance(job, args, s.checks);
      if (name === "forge_scan") draft.project = job.project;
      if (job.status === "completed") db.archive(draft, "completed");
      await db.save(draft);
      s.book = draft;
      s.changed = true;
      s.checks = [];
      s.nudges = s.errors = 0;
      return { status: job.status, phase: job.phase, task: job.current, result, reason: job.reason };
    },
  });
}
register("forge_scan", "Sample project markers and load the next phase.", {}, [], (job) => {
  if (job.phase !== "analyze") throw Error("Already scanned");
  return engine.scan(job);
});
register(
  "forge_plan",
  "Submit tasks and prerequisite IDs in the planning phase.",
  {
    tasks: {
      type: "array",
      minItems: 1,
      maxItems: 8,
      items: {
        type: "object",
        required: ["id", "title", "check"],
        properties: {
          id: string,
          title: string,
          check: string,
          depends: { type: "array", items: string },
        },
      },
    },
  },
  ["tasks"],
  (job, args) => {
    if (job.phase !== "plan") throw Error("Not planning");
    job.tasks = engine.plan(args.tasks);
    engine.select(job);
    return job.tasks.map((t) => t.id);
  },
);
register(
  "forge_checkpoint",
  "Advance one phase, report a finding, or block. Supply a task ID for a final finding.",
  {
    action: { type: "string", enum: ["verify", "evidence", "issue", "accept", "finish", "block"] },
    note: {
      type: "string",
      description: "Specific change, check result, finding or reason. Max 600 JSON bytes.",
    },
    task: string,
  },
  ["action", "note"],
  engine.checkpoint,
);
