// @plugin find-context
// @api 1
// @capabilities tool, fs, search
oven.registerTool({
  name: "find_context",
  description: "Show the first regex match in one file with nearby numbered lines.",
  parameters: {
    type: "object",
    properties: {
      path: { type: "string" },
      pattern: { type: "string" },
      radius: { type: "integer", minimum: 0, maximum: 10 },
    },
    required: ["path", "pattern"],
    additionalProperties: false,
  },
  async execute({ path, pattern, radius = 2 }) {
    if (!Number.isInteger(radius) || radius < 0 || radius > 10) throw Error("expected radius 0..10");
    if (!(await oven.fs.stat(path)).is_file) throw Error("expected a file");
    const hit = (await oven.search.grep(pattern, { path, limit: 1 })).matches[0];
    if (!hit) return "(no matches)";
    const offset = Math.max(1, hit.line - radius);
    const file = await oven.fs.read(path, { offset, limit: hit.line + radius - offset + 1 });
    return file.lines
      .map((line, i) => (offset + i === hit.line ? "> " : "  ") + (offset + i) + ": " + line)
      .join("");
  },
});
