(page) => {
  const media = page.content_type.split(";")[0].trim().toLowerCase();
  if (
    media
      ? !["text/html", "application/xhtml+xml"].includes(media)
      : !/^\s*<(?:!doctype\s+html|(?:html|head|body)[\s>])/i.test(page.body)
  )
    return page.body;
  const entities = {
    amp: "&",
    lt: "<",
    gt: ">",
    apos: "'",
    nbsp: " ",
    ensp: " ",
    emsp: " ",
    copy: "©",
    reg: "®",
    trade: "™",
    hellip: "…",
    ndash: "–",
    mdash: "—",
    bull: "•",
    lsquo: "‘",
    rsquo: "’",
    ldquo: "“",
    rdquo: "”",
    laquo: "«",
    raquo: "»",
    times: "×",
    divide: "÷",
    euro: "€",
    pound: "£",
    yen: "¥",
    middot: "·",
    rarr: "→",
    quot: '"',
  };
  function decode(s) {
    return s.replace(/&(#x[0-9a-f]+|#\d+|\w+);/gi, (all, key) => {
      if (!key.startsWith("#")) return Object.hasOwn(entities, key) ? entities[key] : all;
      const n = Number(key.slice(1).replace(/^x/i, "0x"));
      return n > 0 && n <= 0x10ffff && (n < 0xd800 || n > 0xdfff) ? String.fromCodePoint(n) : "�";
    });
  }
  const marks = { strong: "**", b: "**", i: "*", em: "*", del: "~~", s: "~~", code: "\x60" };
  const out = [],
    lists = [];
  let pending = 0,
    link,
    pre,
    columns = 0,
    first = false;
  function gap(n) {
    pending = Math.max(n, pending);
  }
  function emit(s) {
    if (!s) return;
    if (out.length && pending) out.push(["", " ", "\n", "\n\n"][pending]);
    pending = 0;
    out.push(s);
  }
  function text(s) {
    s = decode(s);
    if (pre) {
      pre.push(s);
      return;
    }
    s = s.replace(/\s+/g, " ");
    if (s.startsWith(" ") && !out.at(-1)?.endsWith(" ")) gap(1);
    emit(s.trim());
    if (s.endsWith(" ")) gap(1);
  }
  function endPre() {
    const code = pre.join("").replace(/^\r?\n/, "");
    const size = (code.match(/\x60+/g) ?? []).reduce((n, m) => Math.max(n, m.length + 1), 3);
    const fence = "\x60".repeat(size);
    emit(fence + "\n" + code + (code.endsWith("\n") ? "" : "\n") + fence);
    pre = undefined;
    gap(3);
  }
  function tag(name, close, a) {
    if (pre) {
      if (name === "pre" && close) endPre();
      else if (name === "br") text("\n");
    } else if (name === "pre" && !close) {
      gap(3);
      pre = [];
    } else if (
      /^(title|p|div|article|section|main|header|footer|aside|nav|figure|figcaption|address|h[1-6]|blockquote)$/.test(
        name,
      )
    ) {
      gap(3);
      if (!close && name === "blockquote") emit("> ");
      if (!close && /^h\d$/.test(name)) emit("#".repeat(Number(name[1])) + " ");
    } else if (name === "br") gap(2);
    else if (name === "hr") {
      gap(3);
      emit("---");
      gap(3);
    } else if (Object.hasOwn(marks, name)) {
      if (close) pending = 0;
      emit(marks[name]);
    } else if (name === "a") {
      if (close && link) {
        pending = 0;
        emit("](" + link + ")");
        link = undefined;
      } else if (!close && a.href) {
        link = a.href;
        emit("[");
      }
    } else if (name === "img" && !close) emit(a.src ? "![" + (a.alt ?? "") + "](" + a.src + ")" : a.alt);
    else if (name === "ul" || name === "ol") {
      if (close) lists.pop();
      gap(lists.length ? 2 : 3);
      if (!close) lists.push({ n: name === "ol" ? Number(a.start) || 1 : null });
    } else if (name === "li" && !close) {
      gap(2);
      const list = lists.at(-1);
      emit(
        "  ".repeat(Math.max(0, Math.min(16, lists.length - 1))) + (list?.n ? list.n++ + ". " : "- "),
      );
    } else if (name === "table") {
      gap(3);
      first = !close;
    } else if (name === "tr") {
      if (close && columns) {
        pending = 0;
        emit(" |");
        if (first) {
          gap(2);
          emit("|" + " --- |".repeat(columns));
        }
        first = false;
      }
      columns = 0;
      gap(2);
    } else if (!close && (name === "th" || name === "td")) {
      if (columns) pending = 0;
      emit(columns++ ? " | " : "| ");
    }
  }
  const html = page.body;
  const tags = /<\/?([a-z][\w:-]*)|<!--|<!/gi;
  let pos = 0,
    m;
  while ((m = tags.exec(html))) {
    text(html.slice(pos, m.index));
    if (!m[1]) {
      const end = m[0] === "<!--" ? "-->" : ">";
      const i = html.indexOf(end, tags.lastIndex);
      pos = tags.lastIndex = i < 0 ? html.length : i + end.length;
      continue;
    }
    const name = m[1].toLowerCase(),
      close = m[0][1] === "/";
    const attrs = Object.create(null);
    let i = tags.lastIndex;
    const attr = /\s*([^\s=<>/]+)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s<>"']+))/y;
    while (i < html.length && html[i] !== ">" && html[i] !== "<") {
      attr.lastIndex = i;
      const match = attr.exec(html);
      if (match) {
        attrs[match[1].toLowerCase()] = decode(match[2] ?? match[3] ?? match[4]);
        i = attr.lastIndex;
      } else if (html[i] === '"' || html[i] === "'") {
        const end = html.indexOf(html[i], i + 1);
        i = end < 0 ? html.length : end + 1;
      } else {
        i++;
        while (i < html.length && !/[\s<>"']/.test(html[i])) i++;
      }
    }
    pos = tags.lastIndex = html[i] === ">" ? i + 1 : i;
    if (!close && /^(script|style|template|noscript)$/.test(name)) {
      const end = new RegExp("</" + name + "\\s*>", "ig");
      end.lastIndex = pos;
      pos = tags.lastIndex = end.exec(html) ? end.lastIndex : html.length;
    } else tag(name, close, attrs);
  }
  text(html.slice(pos));
  if (pre) endPre();
  return out.length ? out.join("") + "\n" : "";
};
