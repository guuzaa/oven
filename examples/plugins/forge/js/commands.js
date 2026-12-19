const db = require("store");
const descriptions = {
  status: "Show the current checkpoint",
  resume: "Recheck the workspace and continue",
  run: "Start a goal, even if it begins with a subcommand",
  review: "Read-only second look [focus]",
  history: "Show recent tasks [id]",
  pause: "Mark the pending task paused",
  retry: "Restart a blocked task with a fresh retry budget",
  cancel: "Archive the active task without reverting files",
  config: "Show or set global retries [retries 0–5]",
  help: "Show Forge commands",
};
const subcommands = Object.entries(descriptions).map(([name, description]) => ({ name, description }));
const display = (content) => ({ type: "display", content });
const limit = async () => (await oven.kv.global.get("retries")) ?? 2;

async function run(ctx, args) {
  const input = args.trim();
  const word = input.split(/\s+/, 1)[0];
  const cmd = !input ? "status" : Object.hasOwn(descriptions, word) ? word : "run";
  const rest = word === cmd ? input.slice(word.length).trim() : input;
  if (rest && !["run", "history", "config", "review"].includes(cmd))
    throw Error("Unexpected argument. Use /forge run <goal> for a literal goal.");
  if (cmd === "help")
    return display(
      [
        "/forge <goal> · /forge alone shows status",
        ...subcommands.map((s) => "/forge " + s.name + " — " + s.description),
      ].join("\n"),
    );
  if (cmd === "config") {
    if (rest) {
      const match = /^retries\s+([0-5])$/.exec(rest);
      if (!match) throw Error("Usage: /forge config retries 0–5");
      await oven.kv.global.set("retries", Number(match[1]));
    }
    return display("Forge global retries per task: " + (await limit()) + " (new runs and retries)");
  }
  const book = await db.read();
  let job = book.active;
  if (cmd === "status") return display(db.report(job));
  if (cmd === "history") {
    if (!rest) return display(book.history.map(db.headline).join("\n") || "No archived Forge tasks.");
    const found = book.history.find((t) => String(t.id) === rest);
    if (!found) throw Error("Unknown Forge history ID");
    return display(db.report(found));
  }
  const s = ctx.turn.state;
  if (cmd === "review") {
    const target = job ?? book.history[0];
    if (!rest && !target) throw Error("Usage: /forge review <focus>");
    s.audit = target ? db.report(target).slice(0, 3000) : "";
    s.auditMode = true;
    return { user_input: "Read-only review: " + (rest || target.goal) };
  }
  if (cmd === "run") {
    if (job) throw Error("An active Forge task exists. Check /forge status or /forge cancel.");
    const goal = db.text(rest, "goal", 3000);
    job = book.active = {
      id: await oven.kv.increment("sequence"),
      goal,
      tasks: [],
      limit: await limit(),
      calls: 0,
      failures: 0,
      issues: 0,
      repairs: 0,
      project: book.project,
    };
  } else {
    if (!job) throw Error("No active Forge task. Use /forge run <goal>.");
    if (cmd === "pause" || cmd === "cancel") {
      if (cmd === "cancel") db.archive(book, "cancelled");
      else {
        if (job.status === "blocked") throw Error("Already blocked. Use /forge retry.");
        job.status = "paused";
      }
      await db.save(book);
      return display(db.report(job));
    }
    if (cmd === "retry") {
      if (job.status !== "blocked") throw Error("Use /forge resume for a pending task.");
      job.limit = await limit();
      const task = job.tasks.find((t) => t.id === job.current);
      if (task) task.retries = 0;
    } else if (job.status === "blocked") throw Error("Resolve the blocker, then use /forge retry.");
    if (job.phase !== "analyze") job.next = job.phase === "review" ? "verify" : job.phase;
    delete job.reason;
    s.resuming = true;
  }
  job.status = "pending";
  job.phase = "analyze";
  await db.save(book);
  s.book = book;
  s.checks = [];
  return { user_input: (s.resuming ? "Resume and recheck: " : "") + job.goal };
}
return { name: "forge", description: "Plan, implement, verify and review a goal", subcommands, run };
