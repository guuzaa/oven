({
  description:
    "Fetch an http(s) URL and return the page as markdown. Non-HTML responses are returned unchanged. Nothing is written to disk.",
  parameters: {
    properties: { url: { description: "Absolute http or https URL to fetch.", type: "string" } },
    required: ["url"],
    type: "object",
  },
  operations: ["http.get"],
  preview(a) {
    return label("Fetched", a.url);
  },
  execute(a, ctx, { request, required, webPage }) {
    return [webPage(request("http.get", { url: required("url") }))];
  },
});
