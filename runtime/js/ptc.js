(source, allowed) => {
  const calls = [], waiting = [];
  const api = {};
  for (const [name, key] of [
    ["read", "path"], ["grep", "pattern"], ["glob", "pattern"],
    ["stat", "path"], ["list", "path"],
    ["bash", "command"], ["createFile", "path"],
    ["proposeEdits", "edits"], ["applyEdits", "proposal"],
  ]) {
    if (!allowed.includes(name)) continue;
    api[name] = (arg, options) => new Promise((resolve, reject) => {
      calls.push([name, { ...options, [key]: arg }]);
      const site = new Error();
      waiting.push([resolve, message => {
        site.message = message;
        reject(site);
      }]);
    });
  }
  if (api.read) {
    api.readMany = async (paths, options) => {
      if (!Array.isArray(paths)) throw new TypeError("readMany expects an array of paths");
      return Promise.all(paths.map(async path => {
        try {
          return await api.read(path, options);
        } catch (error) {
          return { path, error: error.message };
        }
      }));
    };
  }
  if (api.createFile) {
    const create = api.createFile;
    api.createFile = (path, content) => create(path, {content});
  }
  if (api.read && api.glob) {
    api.findRead = async (glob, pattern) => {
      if (pattern !== undefined && !api.grep) throw new Error("grep unavailable");
      const hits = pattern === undefined
        ? await api.glob(glob, {limit: 8})
        : await api.grep(pattern, {include: glob});
      const paths = [...new Set(hits.matches.map(m => m.path ?? m))];
      const files = await api.readMany(paths.slice(0, 8));
      return {
        files: files.map((f, i) => f.error ? f : {
          path: paths[i], text: f.lines.join(""), ...(f.truncated && {truncated: true})
        }),
        truncated: hits.truncated || paths.length > 8 || files.some(f => f.truncated)
      };
    };
  }
  if (api.applyEdits && api.glob) {
    api.replaceInFiles = async ({glob, old, new: replacement}) => {
      if (!glob || typeof old !== "string" || !old || typeof replacement !== "string")
        throw new Error("replaceInFiles requires {glob, old, new}");
      const {matches, truncated} = await api.glob(glob, {replacement_scope: true});
      if (truncated) throw new Error("More than 100 files. Narrow the glob before retrying.");
      if (!matches.length) throw new Error("No matching files");
      return api.editFiles(matches.map(path => ({path, old, new: replacement})));
    };
  }
  if (api.applyEdits) {
    const apply = api.applyEdits;
    api.applyEdits = proposal => apply(proposal?.proposal ?? proposal);
    api.editFile = (path, old, replacement, test) =>
      api.editFiles([{path, old, new: replacement}], test);
    api.editFiles = async (edits, test) => {
      if (test !== undefined && (!api.bash || typeof test !== "string" || !test.trim()))
        throw new Error("Expected an available bash command");
      const proposal = await api.proposeEdits(edits.map(({path, old, new: replacement}) =>
        ({path, old_string: old, new_string: replacement})));
      const change = await api.applyEdits(proposal);
      if (test === undefined || change.failed.length || change.verified !== change.requested)
        return change;
      return {verified: change.verified, test: await api.bash(test)};
    };
  }
  const AsyncFunction = (async () => {}).constructor;
  // Allow local bindings such as "const read = await readMany(...)" to
  // shadow API parameters without shifting the source line numbers.
  const run = new AsyncFunction(...Object.keys(api), '"use strict";{\n' + source + '\n}');
  return {
    result: run(...Object.values(api)).then(value => JSON.stringify(value ?? null)),
    take() {
      return JSON.stringify(calls.splice(0));
    },
    resume(text) {
      for (const [error, value] of JSON.parse(text)) {
        const [resolve, reject] = waiting.shift();
        if (error !== null) reject(error);
        else resolve(value);
      }
    },
  };
}
