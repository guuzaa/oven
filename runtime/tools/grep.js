({
  description:
    "Search file contents with a regex. Returns matching lines as path:line:content (paths relative to the workspace root). Respects .gitignore; skips binary files.",
  parameters: {
    properties: {
      case_insensitive: { description: "Match ignoring case when true.", type: "boolean" },
      include: { description: 'Glob filter on file names, e.g. "*.rs".', type: "string" },
      limit: {
        description: "Maximum number of matching lines to return. Defaults to 200.",
        type: "integer",
      },
      path: {
        description:
          "File or directory to search, relative to the workspace root. Defaults to root.",
        type: "string",
      },
      pattern: { description: "Regex pattern to search for.", type: "string" },
    },
    required: ["pattern"],
    type: "object",
  },
  operations: ["search.grep"],
  delegate: "grep",
  limit: 200,
  line_bytes: 200,
  preview(a) {
    return searchLabel("Searched", a, a.include);
  },
  execute(a, ctx, { request, required, raw }) {
    required("pattern");
    a.limit = limit(a.limit, this.limit);
    a.line_bytes = this.line_bytes;
    const r = request("search.grep", a);
    if (raw) return [r];
    return searchResults(
      r.matches.map((h) => h.path + ":" + h.line + ":" + h.text),
      r.limit,
    );
  },
});
