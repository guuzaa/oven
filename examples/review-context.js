oven.registerTool({
  name: "review_context",
  description: "Look up a workspace convention and find its first use.",
  parameters: {
    type: "object",
    required: ["query", "pattern", "path"],
    properties: { query: { type: "string" }, pattern: { type: "string" }, path: { type: "string" } },
  },
  operations: ["memory.search", "memory.read", "search.grep", "fs.read"],
  async execute({ query, pattern, path }) {
    const [entry] = await oven.memory.search(query, { scope: "workspace", limit: 1 });
    if (!entry) return "No matching workspace note";
    const note = await oven.memory.read(entry.id, { scope: "workspace" });
    const [hit] = (await oven.search.grep(pattern, { path, limit: 1 })).matches;
    if (!hit) return note.body;
    const file = await oven.fs.read(hit.path, { offset: Math.max(1, hit.line - 1), limit: 3 });
    return note.body + "\n" + hit.path + ":" + hit.line + "\n" + file.lines.join("");
  },
});
