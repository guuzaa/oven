({
  description:
    "Browse a topic one level at a time. Lists immediate subtopics with recursive counts and current note summaries. Read a selected note with memory_read.",
  parameters: {
    properties: {
      limit: { default: 20, maximum: 30, minimum: 1, type: "integer" },
      offset: { default: 0, minimum: 0, type: "integer" },
      path: {
        description: "Topic path within the scope, e.g. rust or rust/ci. Omit for root.",
        type: "string",
      },
      scope: {
        description: "workspace for this repository, user for personal preferences",
        enum: ["workspace", "user"],
        type: "string",
      },
    },
    required: ["scope"],
    type: "object",
  },
  operations: ["memory.list"],
  service: "memory",
  preview(a) {
    return memoryLabel("Listed memories", a);
  },
  execute(a, ctx, { request }) {
    a.offset ??= 0;
    a.limit ??= 20;
    check(
      Number.isInteger(a.limit) && a.limit >= 1 && a.limit <= 30,
      "memory_list requires limit 1–30",
    );
    const page = request("memory.list", a);
    if (!page) return ["No current memories in this topic"];
    if (!page.entries.length) return ["No current memories on this page"];
    const lines = page.entries.map(
      (e) =>
        "- " +
        a.scope +
        "/" +
        (e.count != null
          ? e.path + "/ (" + e.count + (e.count === 1 ? " memory)" : " memories)")
          : e.id + " (" + e.kind + ") " + e.description),
    );
    if (typeof page.next === "number")
      lines.push("More entries: repeat memory_list with offset " + page.next);
    return [lines.join("\n")];
  },
});
