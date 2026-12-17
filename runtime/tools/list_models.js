({
  description:
    "List the models this app can run on, for `task`'s `model` argument. Each line is a model id, its context window and its maximum output.",
  parameters: { properties: {}, type: "object" },
  operations: ["models.list"],
  service: "agents",
  driver_only: true,
  preview() {
    return { summary: "list_models" };
  },
  execute(a, ctx, { request }) {
    const models = request("models.list", {});
    return [
      models
        .map(
          (m) =>
            m.slug +
            " — context " +
            (m.context || "unknown") +
            ", max output " +
            (m.output || "unknown"),
        )
        .join("\n") || "no models are available; configure a provider with /setup",
    ];
  },
});
