(prompts, defaults, send) => {
  const profile = { commands: [], tools: [], modes: [], agents: [], bindings: [], prompt: {} };
  const aliases = new Map(),
    callbacks = new Map();
  function upsert(items, spec) {
    const i = items.findIndex((old) => old.name === spec.name);
    items[i < 0 ? items.length : i] = spec;
  }
  const oven = {
    setCommands(names) {
      profile.commands = names;
    },
    setTools(names) {
      profile.tools = names;
      profile.default_tools = false;
    },
    setPrompt(prompt) {
      profile.prompt = prompt;
    },
    registerMode(spec) {
      if (spec.name === "ptc") throw Error("ptc is reserved");
      upsert(profile.modes, spec);
    },
    registerAgent(spec) {
      upsert(profile.agents, spec);
    },
    checklist(spec) {
      profile.checklist = spec;
    },
    registerTool({ execute, render, ...spec }) {
      if (["run_code", "apply_edits"].includes(spec.name)) throw Error(spec.name + " is reserved");
      const direct = aliases.get(execute) ?? execute;
      if (direct === "script") throw Error("expected an executor function");
      const script = typeof direct === "function";
      if (render !== undefined && (script || typeof render !== "function"))
        throw Error("invalid renderer");
      callbacks.set(spec.name, script ? execute : render);
      upsert(profile.bindings, {
        ...spec,
        execute: script ? "script" : direct,
        custom_render: !!render,
      });
    },
  };
  for (const [id, key, alias] of [
    ["fs.read", "path", "file_read"],
    ["fs.write", "path", "file_write"],
    ["fs.snapshot", "path"],
    ["fs.stat", "path"],
    ["fs.list", "path"],
    ["process.run", "command", "bash"],
    ["search.glob", "pattern", "glob"],
    ["search.grep", "pattern", "grep"],
    ["http.get", "url"],
    ["text.batch"],
    ["memory.list", "scope"],
    ["memory.read", "id"],
    ["memory.search", "query"],
    ["skills.read", "id"],
    ["models.list"],
    ["agent.reports", "name"],
  ]) {
    const [group, name] = id.split(".");
    const invoke = async (arg, opts) => {
      if (id === "fs.write" && typeof opts === "string") opts = { content: opts };
      const input = typeof arg === "string" ? { ...opts, [key]: arg } : { ...arg };
      if (id === "search.glob") input.limit ??= 100;
      if (id === "search.grep") {
        input.limit ??= 200;
        input.line_bytes ??= 200;
      }
      if (id === "process.run") input.timeout_ms ??= (input.timeout_secs ?? 300) * 1000;
      if (id === "memory.list") {
        input.offset ??= 0;
        input.limit ??= 20;
      }
      if (id === "memory.search") input.limit ??= 5;
      const [error, value] = JSON.parse(send(id, JSON.stringify(input)));
      if (error !== null) throw Error(error);
      return value;
    };
    (oven[group] ??= {})[name] = invoke;
    if (alias) aliases.set(invoke, alias);
  }
  oven.fs.edit = "file_edit";
  if (defaults) {
    oven.setCommands(["loop", "usage"]);
    oven.setTools([
      "file_read",
      "file_write",
      "file_edit",
      "glob",
      "grep",
      "bash",
      "web_fetch",
      "answer",
      "todo_write",
      "skill_read",
      "memory_list",
      "memory_search",
      "memory_read",
      "memory_write",
      "memory_forget",
      "task",
      "task_output",
      "watch",
      "list_models",
    ]);
    oven.setPrompt({
      system: prompts.system,
      main: prompts.main,
      context: true,
      memory: prompts.memory,
    });
    oven.registerMode({ name: "agent" });
    profile.modes.push({ name: "ptc" });
    oven.registerAgent({
      name: "explore",
      description: "read-only search and reading; it cannot change anything",
      read_only: true,
      instructions:
        "You may only read: search, read files, walk directories. You cannot write, edit or run anything, so report what should change instead of changing it. Name the files and line numbers you found.",
    });
    oven.registerAgent({
      name: "general",
      description: "general tasks, including edits and commands when permitted",
      read_only: false,
      instructions:
        "Use the tools available to your role. Nobody can answer questions while you work, so make the reasonable assumption, state it in your answer, and carry on.",
    });
    oven.registerAgent({
      name: "developer",
      description: "implement an assigned change and verify it in the shared workspace",
      read_only: false,
      instructions:
        "Own the assigned implementation. Check the existing design, limit edits to your scope, and preserve concurrent changes. Test the behavior you change. Report files touched, verification and any outstanding risks. Leave commits and integration to the parent unless requested.",
    });
    oven.registerAgent({
      name: "tester",
      description: "investigate failures, run checks and add focused regression tests",
      read_only: false,
      instructions:
        "Verify the assigned behavior independently, including failure paths and regressions. Reproduce issues with focused checks. Limit edits to tests and fixtures unless the prompt explicitly requests a fix. Preserve concurrent edits. Report actual commands and results, failures with reproduction steps and any untested cases.",
    });
    oven.checklist({ mode: "plan", after: 5, dismiss_finished: true, show_changes: true });
  }
  // Host tools use the same allowlist without joining the bundled JS tools.
  profile.default_tools = defaults;
  globalThis.oven = oven;
  globalThis.prompts = prompts;
  return {
    profile: () => JSON.stringify(profile),
    async run(name, input) {
      const [args, ctx] = JSON.parse(input);
      return JSON.stringify([await callbacks.get(name)(args, ctx), null]);
    },
  };
};
