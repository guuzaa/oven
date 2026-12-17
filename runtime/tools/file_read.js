({
  description:
    "Read a UTF-8 text file. Returns selected source lines with their 1-based line numbers in the format `<line>:<content>`, along with the file path and returned line range. Optionally restrict the range with `offset` and `limit`.",
  parameters: {
    properties: {
      limit: { description: "Maximum number of lines to read. Defaults to all.", type: "integer" },
      offset: { description: "1-based first line to read. Defaults to 1.", type: "integer" },
      path: { description: "File path relative to the workspace root.", type: "string" },
    },
    required: ["path"],
    type: "object",
  },
  operations: ["fs.read"],
  delegate: "fs",
  gates: ["fs.read", "fs.stat", "fs.list", "fs.snapshot"],
  preview(a) {
    return label("Read", a.path);
  },
  execute(a, ctx, { request, required, raw }) {
    const f = request("fs.read", {
      path: required("path"),
      offset: Math.max(1, limit(a.offset, 1)),
      limit: limit(a.limit, 0),
      allow_partial: true,
    });
    if (raw) return [f];
    const prefix = "file: " + f.path + "\nlines: ";
    if (!f.lines.length) return [prefix + "empty\n"];
    return [
      prefix +
        f.offset +
        "-" +
        (f.offset + f.lines.length - 1) +
        "\n\n" +
        f.lines.map((line, i) => i + f.offset + ":" + line).join("") +
        (f.truncated ? "\n[truncated at 64 KiB; use offset and limit for a smaller range]" : ""),
    ];
  },
});
