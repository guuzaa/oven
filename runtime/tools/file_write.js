({
  description: "Write text content to a file, creating parent directories as needed. Overwrites.",
  parameters: {
    properties: {
      content: { description: "The text content to write.", type: "string" },
      path: { description: "File path relative to the workspace root.", type: "string" },
    },
    required: ["path", "content"],
    type: "object",
  },
  operations: ["fs.write"],
  exclusive: true,
  preview(a) {
    const view = label("Wrote", a.path);
    if (typeof a.content === "string") view.detail = lines("+", a.content).join("\n");
    return view;
  },
  execute(a, ctx, { request, required }) {
    const f = request("fs.write", { path: required("path"), content: required("content") });
    return ["wrote " + f.bytes + " bytes to " + f.path];
  },
});
