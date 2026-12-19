(caps, send, notify) => {
  const callbacks = new Map(),
    states = new Map(),
    entries = [];
  const oven = { skills: Object.create(null) };
  const parse = JSON.parse,
    stringify = JSON.stringify;
  const has = (name) => caps.includes(name);
  let open = true;
  function register(kind, spec, fn) {
    const { name, description = "", exposure = "auto", keywords = [] } = spec;
    const key = kind === "hook" ? name : kind + ":" + name;
    if (!open || callbacks.has(key) || typeof fn !== "function")
      throw Error("invalid or duplicate registration " + key);
    callbacks.set(key, fn);
    entries.push({
      kind,
      name,
      description,
      exposure,
      keywords,
      parameters: kind === "tool" ? spec.parameters : null,
      command_only: kind === "tool" && (spec.commandOnly ?? false),
      panel: kind === "command" ? spec.panel : undefined,
      subcommands: kind === "command"
        ? (spec.subcommands ?? []).map(({name, description = ""}) => [name, description])
        : [],
    });
  }
  if (has("notify")) oven.notify = notify;
  if (has("command")) oven.registerCommand = (s) => register("command", s, s.run);
  if (has("tool")) oven.registerTool = (s) => register("tool", s, s.execute);
  if (has("prompt"))
    oven.registerPrompt = (s) => {
      const template = s.template;
      if (typeof template !== "string") throw Error("missing template");
      register("prompt", s, (_, args) => {
        const pieces = template.split("$ARGUMENTS");
        if (pieces.length > 1 && (pieces.length - 1) * args.length > 65536)
          throw Error("expanded prompt exceeds 64 KiB");
        return pieces.join(args);
      });
    };
  oven.on = (name, fn) => register("hook", { name }, fn);
  async function request(op, key, data) {
    const [error, value] = parse(send(op, key, stringify(data ?? null)));
    if (error !== null) throw Error(error);
    return value;
  }
  function storage(scope) {
    return {
      get: async (k) => (await request(scope + ".get", k))?.value ?? null,
      set: (k, v) => request(scope + ".set", k, v),
      delete: (k) => request(scope + ".delete", k),
      increment: (k, delta = 1) => request(scope + ".increment", k, delta),
      keys: () => request(scope + ".keys", ""),
      clear: () => request(scope + ".clear", ""),
    };
  }
  if (has("kv")) oven.kv = storage("kv");
  if (has("kv_global")) (oven.kv ??= {}).global = storage("kv_global");
  if (has("emit")) oven.emit = (k, v) => request("emit", k, v);
  if (has("status")) oven.status = (text) => request("status", "", text);
  if (has("call_tool")) oven.callTool = (k, v) => request("call_tool", k, v);
  for (const [group, names, key] of [
    ["fs", ["read", "stat", "list"], "path"],
    ["search", ["glob", "grep"], "pattern"],
  ]) {
    if (!has(group)) continue;
    oven[group] = {};
    for (const name of names)
      oven[group][name] = (arg, opts) => {
        const data = typeof arg === "string" ? { ...opts, [key]: arg } : { ...arg };
        if (name === "glob") data.limit ??= 100;
        if (name === "grep") {
          data.limit ??= 200;
          data.line_bytes ??= 200;
        }
        return request(group, name, data);
      };
  }
  globalThis.oven = oven;
  return {
    close() {
      open = false;
      return stringify(entries);
    },
    async call(key, input) {
      if (!key) {
        states.delete("turn");
        return "null";
      }
      let [ctx, args] = parse(input);
      ctx ??= {};
      for (const scope of ["session", "agent", "turn"]) {
        const obj = (ctx[scope] ??= {});
        if (!states.has(scope) || states.get(scope).id !== obj.id)
          states.set(scope, { id: obj.id, data: {} });
        obj.state = states.get(scope).data;
      }
      const fn = callbacks.get(key);
      const value = key.startsWith("tool:") ? await fn(args, ctx) : await fn(ctx, args);
      return stringify(value ?? null);
    },
  };
};
