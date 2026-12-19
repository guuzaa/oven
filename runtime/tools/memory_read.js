({
  description:
    "Read one saved memory by scope and id. Use memory_search for entries outside the catalog; this returns its kind, description and body.",
  parameters: {
    properties: {
      id: { description: 'Memory id, e.g. "proxy-requires-http2".', type: "string" },
      scope: {
        description: "workspace for this repository, user for personal preferences",
        enum: ["workspace", "user"],
        type: "string",
      },
    },
    required: ["scope", "id"],
    type: "object",
  },
  operations: ["memory.read"],
  service: "memory",
  note: "memory.delta",
  preview(a) {
    return memoryLabel("Recalled", a);
  },
  execute(a, ctx, { request, required }) {
    const n = request("memory.read", { scope: required("scope"), id: required("id") });
    const lines = [];
    for (const k of [
      "kind",
      "description",
      "title",
      "timestamp",
      "status",
      "superseded_by",
      "stale_after",
    ])
      if (typeof n[k] === "string") lines.push(k + ": " + n[k]);
    if (n.due === true) lines.push("Review due. Verify before use.");
    if (n.due === null) lines.push("Invalid stale_after. Review required.");
    if (n.tags) lines.push("tags: " + n.tags.join(", "));
    if (n.related.length)
      lines.push("related: " + n.related.map((id) => a.scope + "/" + id).join(", "));
    return [lines.join("\n") + "\n\n" + n.body];
  },
});
