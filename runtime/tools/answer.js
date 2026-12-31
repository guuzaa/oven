({
  description:
    "Ask one specific question and wait for the user's answer. Clarify ambiguity, resolve a choice that affects the work, or check before a hard-to-undo action. Aim for at most 60 characters in the question, 20 per option label and 40 per optional description. When offering choices, put 2–4 concrete answers in options and keep them out of the question. The user can always type their own answer (up to 4000 Unicode code points). Do not use this for progress reports or tool permissions.",
  parameters: {
    additionalProperties: false,
    properties: {
      options: {
        description: "Concrete answers to choose from. Omit to ask for free text.",
        items: {
          additionalProperties: false,
          properties: {
            description: {
              description: "Optional context or trade-off. Aim for 40 characters or fewer.",
              type: "string",
            },
            label: {
              description: "A distinct answer the user can choose. Aim for 20 characters or fewer.",
              minLength: 1,
              type: "string",
            },
          },
          required: ["label"],
          type: "object",
        },
        maxItems: 4,
        type: "array",
      },
      question: {
        description: "Shown verbatim. Aim for one question of 60 characters or fewer.",
        minLength: 1,
        type: "string",
      },
    },
    required: ["question"],
    type: "object",
  },
  operations: ["ui.ask"],
  exclusive: true,
  driver_only: true,
  parse(a) {
    const question = text(a.question),
      options = a.options ?? [];
    if (!question) throw Error("answer: empty question");
    if (!Array.isArray(options)) throw Error("answer: expected options array");
    if (options.length > 4) throw Error("answer: too many options (max 4)");
    for (const o of options) {
      if (!o || typeof o !== "object") throw Error("answer: invalid option");
      if (o.description != null && typeof o.description !== "string")
        throw Error("answer: invalid description");
      o.description = text(o.description) || undefined;
      if (!(o.label = text(o.label))) throw Error("answer: empty option label");
    }
    return { question, options };
  },
  preview(a) {
    return label("Asked", a.question);
  },
  execute(a, ctx, { request }) {
    const input = this.parse(a);
    const r = request("ui.ask", input);
    if (r.kind === "declined") return ["the user skipped the question without answering"];
    const limit = 4000;
    const chars = [...r.answer];
    const answer = chars.length > limit ? chars.slice(0, limit - 1).join("") + "…" : r.answer;
    return ["the user answered: " + answer, answer];
  },
});
