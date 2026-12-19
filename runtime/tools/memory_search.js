({
  description:
    "Find saved memories including those outside the catalog. Supply query terms, tags or status. All terms and tags must match. Draft and deprecated results are historical. Read hits with memory_read.",
  parameters: {
    properties: {
      kind: { enum: ["fact", "preference"], type: "string" },
      limit: { maximum: 20, minimum: 1, type: "integer" },
      query: { minLength: 1, type: "string" },
      scope: {
        description: "workspace for this repository, user for personal preferences",
        enum: ["workspace", "user"],
        type: "string",
      },
      status: { enum: ["stable", "draft", "deprecated"], type: "string" },
      tags: { items: { minLength: 1, type: "string" }, minItems: 1, type: "array" },
    },
    type: "object",
  },
  operations: ["memory.search"],
  service: "memory",
  preview(a) {
    return memoryLabel("Searched memories", a);
  },
  execute(a, ctx, { request }) {
    a.limit ??= 5;
    check(
      Number.isInteger(a.limit) &&
        a.limit >= 1 &&
        a.limit <= 20 &&
        (!a.status || ["stable", "draft", "deprecated"].includes(a.status)) &&
        (trim(a.query) || a.status || a.tags?.length) &&
        (a.tags ?? []).every(trim),
      "memory_search requires a query, tags or valid status and limit 1–20",
    );
    const hits = request("memory.search", a);
    return [
      hits
        .map(
          (e) =>
            e.scope +
            "/" +
            e.id +
            " (" +
            e.kind +
            ", " +
            e.status +
            ") " +
            e.description +
            (typeof e.next === "string" ? " → " + e.next : ""),
        )
        .join("\n") || "No matching memories",
    ];
  },
});
