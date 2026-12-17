({
  description:
    "Find files by glob pattern. Patterns support `**` for recursive matches. Results are paths relative to the workspace root, usable directly by file_read/file_edit. Respects .gitignore.",
  parameters: {
    properties: {
      limit: {
        description: "Maximum number of results to return. Defaults to 100.",
        type: "integer",
      },
      path: {
        description:
          "Directory to search within, relative to the workspace root. Defaults to root.",
        type: "string",
      },
      pattern: { description: 'Glob pattern, e.g. "**/*.rs" or "src/**/*.md".', type: "string" },
    },
    required: ["pattern"],
    type: "object",
  },
  operations: ["search.glob"],
  delegate: "glob",
  limit: 100,
  preview(a) {
    return searchLabel("Found", a);
  },
  execute(a, ctx, { request, required, raw }) {
    required("pattern");
    a.limit = limit(a.limit, this.limit);
    a.line_bytes = this.line_bytes;
    const r = request("search.glob", a);
    if (raw) return [r];
    return searchResults(r.matches.sort(), r.limit);
  },
});
