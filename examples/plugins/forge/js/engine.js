const { text } = require("store");

function plan(tasks) {
  if (!Array.isArray(tasks) || !tasks.length || tasks.length > 8) throw Error("Plan 1–8 tasks");
  const ids = new Set();
  const pending = tasks.map((item) => {
    const { id, title, check, depends = [] } = item ?? {};
    if (typeof id !== "string" || !/^[a-zA-Z0-9_-]{1,24}$/.test(id) || ids.has(id))
      throw Error("Expected unique short task IDs");
    if (!Array.isArray(depends) || depends.length > 7 || new Set(depends).size !== depends.length)
      throw Error("Expected distinct dependencies");
    ids.add(id);
    return {
      id,
      title: text(title, "title", 300),
      check: text(check, "check", 400),
      depends,
      retries: 0,
    };
  });
  const sorted = [],
    ready = new Set();
  while (pending.length) {
    const i = pending.findIndex((t) => t.depends.every((d) => ready.has(d)));
    if (i < 0) throw Error("Unknown dependency or cycle in plan");
    const [task] = pending.splice(i, 1);
    ready.add(task.id);
    sorted.push(task);
  }
  return sorted;
}

function select(job) {
  job.current = job.tasks.find((t) => !t.accepted)?.id ?? null;
  job.phase = job.current ? "implement" : "final";
}
function block(job, reason) {
  job.status = "blocked";
  job.reason = reason;
}
function checkpoint(job, args, checks) {
  const { action } = args;
  const note = text(args.note, "note");
  const task = job.tasks.find((t) => t.id === job.current);
  if (action === "block") return block(job, note);
  if (action === "verify" && job.phase === "implement") {
    task.change = note;
    job.phase = "verify";
  } else if (action === "evidence" && job.phase === "verify") {
    if (!checks.length) throw Error("Run a successful check in a separate verification step first");
    task.observed = [...checks];
    task.evidence = note;
    job.phase = "review";
  } else if (action === "accept" && job.phase === "review") {
    task.accepted = note;
    select(job);
  } else if (action === "issue" && ["verify", "review", "final"].includes(job.phase)) {
    const target = task ?? job.tasks.find((t) => t.id === args.task);
    if (!target) throw Error("Specify the task ID to reopen");
    const normalize = (s) => s.toLowerCase().replace(/\s+/g, " ");
    const repeated = target.retries > 0 && normalize(target.issue) === normalize(note);
    target.issue = note;
    job.issues++;
    // A changed prerequisite also invalidates the evidence of its dependants.
    const stale = new Set([target.id]);
    for (const t of job.tasks) {
      if (t.depends.some((id) => stale.has(id))) stale.add(t.id);
      if (stale.has(t.id)) {
        delete t.accepted;
        delete t.evidence;
        delete t.observed;
      }
    }
    select(job);
    if (repeated || target.retries >= job.limit)
      return block(job, (repeated ? "Repeated finding: " : "Retry limit: ") + note);
    target.retries++;
    job.repairs++;
  } else if (action === "finish" && job.phase === "final") {
    job.summary = note;
    job.status = "completed";
  } else {
    throw Error("Cannot " + action + " during " + job.phase);
  }
}

async function scan(job) {
  const markers = [
    "Cargo.toml",
    "package.json",
    "pyproject.toml",
    "go.mod",
    "pom.xml",
    "Makefile",
    "CMakeLists.txt",
    "README.md",
    "AGENTS.md",
    "src",
    "tests",
    ".github",
  ];
  const files = await oven.fs.list(".", { limit: 200 });
  job.project = markers.filter((m) => files.includes(m)).join(", ") || "No known markers in root sample";
  job.phase = job.next ?? "plan";
  delete job.next;
  return job.project;
}
return { plan, select, block, checkpoint, scan };
