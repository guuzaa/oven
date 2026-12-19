function check(ok, message) {
  if (!ok) throw Error(message);
}
const trim = (s) => (typeof s === "string" ? s.trim() || undefined : undefined);
const limit = (n, fallback) => (Number.isInteger(n) ? Math.max(0, n) : fallback);
const text = (s) => (typeof s === "string" ? s.trim() : "");
function lines(sign, s) {
  const parts = s.split(/\r?\n/);
  if (parts.at(-1) === "") parts.pop();
  return parts.map((line) => sign + " " + line);
}

function label(verb, arg) {
  return { summary: text(arg) ? verb + " " + text(arg) : verb };
}
function memoryLabel(verb, a) {
  const scope = text(a.scope),
    id = text(a.id);
  return label(verb, scope && id ? scope + "/" + id : "");
}
function searchLabel(verb, a, include) {
  let summary = verb;
  if (typeof a.pattern === "string") {
    summary += " " + a.pattern;
    if (text(a.path)) summary += " in " + text(a.path);
    if (text(include)) summary += " (" + text(include) + ")";
  }
  return { summary };
}
function searchResults(lines, limit) {
  if (!lines.length) return ["(no matches)"];
  if (lines.length >= limit) lines.push("[truncated at " + limit + " results]");
  return [lines.join("\n")];
}

const tools = Object.create(null);
function register(name, tool) {
  if (tools[name] || typeof tool.execute !== "function" || typeof tool.preview !== "function")
    throw Error("invalid tool " + name);
  if (typeof tool.configure === "function") tool.configurable = true;
  tools[name] = tool;
}

// Metadata and previews run in a separate VM without a host bridge.
function inspect(name, method, input) {
  if (method === "catalog") return JSON.stringify(tools);
  const tool = tools[name];
  if (!tool) throw Error("unknown tool " + name);
  const [a, preview, ctx] = JSON.parse(input);
  if (method === "parse") return JSON.stringify(tool.parse(a));
  if (method === "configure") return JSON.stringify(tool.configure(a));
  return JSON.stringify({ collapse: true, ...tool.preview(a, preview, ctx) });
}

function init(send, webPage, bytes) {
  function request(op, args) {
    let body;
    if (op === "text.batch") {
      body = args.text;
      delete args.text;
    }
    if (op === "fs.write") {
      body = args.content;
      delete args.content;
    }
    const [data, text] = send(op, JSON.stringify(args), body);
    const [error, value] = JSON.parse(data);
    check(error === null, error);
    if (text !== undefined) value[op === "fs.snapshot" ? "content" : "text"] = text;
    return value;
  }

  return {
    async run(name, input, raw) {
      const [a, ctx] = JSON.parse(input);
      const tool = tools[name];
      if (!tool) throw Error("unknown tool " + name);
      function required(k) {
        check(typeof a[k] === "string", name + ": missing '" + k + "' string argument");
        return a[k];
      }
      const [output, detail] = tool.execute(a, ctx, { request, required, raw, webPage, bytes });
      return JSON.stringify([output, detail]);
    },
  };
}
