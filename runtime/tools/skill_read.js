({
  description:
    "Load the full content of a skill by id. Skills are guidance modules; the system prompt only lists their descriptions.",
  parameters: {
    properties: { skill_id: { description: 'Skill id, e.g. "files".', type: "string" } },
    required: ["skill_id"],
    type: "object",
  },
  operations: ["skills.read"],
  service: "skills",
  preview() {
    return { summary: "skill_read" };
  },
  execute(a, ctx, { request, required }) {
    return [request("skills.read", { id: required("skill_id") })];
  },
});
