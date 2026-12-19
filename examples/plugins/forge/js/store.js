// One workspace record keeps the active task and its archive in the same write.
const bytes = (value) => encodeURIComponent(JSON.stringify(value)).replace(/%../g, "x").length;
function text(value, field, limit = 600) {
  if (typeof value !== "string" || !value.trim() || bytes(value) > limit)
    throw Error(field + " must be nonempty and fit in " + limit + " JSON bytes");
  return value.trim();
}
async function read() {
  const book = await oven.kv.get("book");
  if (book === null) return { version: 1, revision: 0, active: null, history: [] };
  if (book.version !== 1 || !Array.isArray(book.history))
    throw Error("Unsupported Forge checkpoint. Inspect /plugins storage forge.");
  return book;
}
async function save(book) {
  // Detect stale turns, including another client clearing this workspace.
  if ((await read()).revision !== book.revision)
    throw Error("Forge checkpoint changed. Check /forge status before resuming.");
  const next = { ...book, revision: book.revision + 1, history: book.history.slice(0, 10) };
  const retain = next.active ? 0 : 1;
  while (next.history.length > retain && bytes(next) > 58000) next.history.pop();
  if (bytes(next) > 58000) throw Error("Forge checkpoint too large. Shorten task notes.");
  await oven.kv.set("book", next);
  Object.assign(book, next);
}
function archive(book, status) {
  book.active.status = status;
  book.history.unshift(book.active);
  book.active = null;
}
function headline(job) {
  const done = job.tasks.filter((t) => t.accepted).length;
  return (
    "#" +
    job.id +
    " · " +
    job.status +
    " · " +
    job.phase +
    " · " +
    done +
    "/" +
    job.tasks.length +
    " · " +
    job.goal
  );
}
function report(job) {
  if (!job) return "No active Forge task. Use /forge run <goal> or /forge history.";
  const lines = [headline(job)];
  if (job.reason) lines.push("Stopped: " + job.reason);
  if (job.project) lines.push("Project: " + job.project);
  for (const task of job.tasks) {
    const mark = task.accepted ? "✓" : job.current === task.id ? "→" : "·";
    lines.push(mark + " " + task.id + "  " + task.title);
    lines.push("  Check: " + task.check);
    if (task.issue) lines.push("  Last finding: " + task.issue);
    if (task.change) lines.push("  Change: " + task.change);
    if (task.observed) lines.push("  Successful tools: " + task.observed.join(", "));
    if (task.evidence) lines.push("  Agent evidence: " + task.evidence);
    if (task.accepted) lines.push("  Review: " + task.accepted);
  }
  lines.push(
    job.calls +
      " tool calls · " +
      job.failures +
      " unsuccessful · " +
      job.issues +
      " findings · " +
      job.repairs +
      " retries",
  );
  if (job.summary) lines.push(job.summary);
  if (job.status === "blocked") lines.push("Use /forge retry after addressing the blocker.");
  else if (job.status === "paused" || job.status === "pending")
    lines.push("Continue with /forge resume or discard with /forge cancel.");
  return lines.join("\n");
}
return { text, read, save, archive, headline, report };
