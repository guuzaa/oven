({
  description: "Delete a saved memory by scope and id. Fails when the id is unknown.",
  parameters: {
    properties: {
      id: { description: "Memory id to delete.", type: "string" },
      scope: {
        description: "workspace for this repository, user for personal preferences",
        enum: ["workspace", "user"],
        type: "string",
      },
    },
    required: ["scope", "id"],
    type: "object",
  },
  operations: ["memory.forget"],
  service: "memory",
  driver_only: true,
  preview(a) {
    return memoryLabel("Forgot", a);
  },
  execute(a, ctx, { request, required }) {
    required("scope");
    required("id");
    request("memory.forget", a);
    return ["forgot memory " + a.scope + "/" + a.id];
  },
});
