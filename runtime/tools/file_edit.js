({
  description:
    "Edit a file by replacing text. `edit` is an array of {old_string, new_string} objects applied in order; a single-element array is one edit. Each old_string must match exactly once, so include enough surrounding context to make it unique.",
  parameters: {
    properties: {
      edit: {
        description: "Edits to apply to the file, in order.",
        items: {
          properties: {
            new_string: { description: "The replacement text.", type: "string" },
            old_string: {
              description: "The exact text to replace; it must match exactly once.",
              type: "string",
            },
          },
          required: ["old_string", "new_string"],
          type: "object",
        },
        type: "array",
      },
      path: { description: "File path relative to the workspace root.", type: "string" },
    },
    required: ["path", "edit"],
    type: "object",
  },
  operations: ["fs.snapshot", "text.batch", "fs.write"],
  gates: ["text.batch"],
  exclusive: true,
  preview(a) {
    const view = label("Edited", a.path);
    if (
      Array.isArray(a.edit) &&
      a.edit.length &&
      a.edit.every((e) => typeof e?.old_string === "string" && typeof e.new_string === "string")
    )
      view.detail = a.edit
        .flatMap((e) => [...lines("-", e.old_string), ...lines("+", e.new_string)])
        .join("\n");
    return view;
  },
  execute(a, ctx, { request, required, bytes }) {
    const path = required("path"),
      edits = a.edit;
    check(Array.isArray(edits), "file_edit: 'edit' must be an array");
    check(edits.length, "file_edit: 'edit' must hold at least one edit");
    edits.forEach((e, i) => {
      for (const k of ["old_string", "new_string"])
        check(
          typeof e?.[k] === "string",
          "file_edit: edit[" + i + "] is missing '" + k + "' string argument",
        );
    });
    const file = request("fs.snapshot", { path });
    let text = file.content,
      lines = [];
    const before = bytes(text);
    const batch =
      edits.length >= 8 && before >= 65536 && request("text.batch", { text, edit: edits });
    if (batch) ({ text, lines } = batch);
    else
      edits.forEach(({ old_string: old, new_string: next }, i) => {
        const pos = text.indexOf(old);
        check(pos >= 0, "edit[" + i + "]: old_string not found in " + file.path);
        let count = 1;
        if (!old) count = [...text].length + 1;
        else for (let p = pos; (p = text.indexOf(old, p + old.length)) >= 0;) count++;
        check(
          count === 1,
          "edit[" +
            i +
            "]: old_string matched " +
            count +
            " times in " +
            file.path +
            "; add more surrounding context so it matches exactly once",
        );
        const prefix = text.slice(0, pos);
        lines.push((prefix.match(/\n/g) ?? []).length + 1);
        text = prefix + next + text.slice(pos + old.length);
      });
    const diff = [];
    edits.forEach((e, i) => {
      for (const [sign, s] of [
        ["-", e.old_string],
        ["+", e.new_string],
      ]) {
        const parts = s.split(/\r?\n/);
        if (parts.at(-1) === "") parts.pop();
        parts.forEach((line, j) => diff.push(sign + " " + (lines[i] + j) + ":" + line));
      }
    });
    const output =
      "edited " +
      file.path +
      ": " +
      edits.length +
      " edit(s), " +
      before +
      " bytes -> " +
      bytes(text) +
      " bytes";
    request("fs.write", { path, content: text, expected_version: file.version });
    return [output, diff.join("\n")];
  },
});
