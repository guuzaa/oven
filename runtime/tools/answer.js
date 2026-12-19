({
  description:
    "Ask the user a question and wait for their answer. Use it when the request\nis ambiguous, when a choice changes what you are about to build, or before\nsomething hard to undo. Offer the two to four concrete answers you are\nchoosing between. Put choices in the options array and keep them out of the\nquestion text. The user can always type a different answer. Keep the\nquestion short and specific. Do not use it to report progress or to ask\nfor permission to run a tool.",
  parameters: {
    additionalProperties: false,
    properties: {
      options: {
        description: "Concrete answers to choose from. Omit to ask for free text.",
        items: {
          additionalProperties: false,
          properties: { description: { type: "string" }, label: { minLength: 1, type: "string" } },
          required: ["label"],
          type: "object",
        },
        maxItems: 4,
        type: "array",
      },
      question: {
        description: "The question, shown to the user verbatim.",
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
    const chars = [...r.answer];
    const answer = chars.length > 4000 ? chars.slice(0, 3999).join("") + "…" : r.answer;
    return ["the user answered: " + answer, answer];
  },
});
