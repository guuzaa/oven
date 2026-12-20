(() => {
  "use strict";
  const refs = new Map();
  const logs = [];
  let route = location.href, revision = 0, routeSince = -1;
  let cursor, lastPoint, timer;
  function syncRoute(restored = false) {
    if (!restored && route === location.href) return;
    route = location.href;
    revision++;
    routeSince = performance.now();
    refs.clear();
    logs.length = 0;
    clearCursor();
  }
  // Wry doesn't receive document load events for same-document navigation.
  for (const name of ["pushState", "replaceState"]) {
    const original = history[name];
    history[name] = function (...args) {
      const result = original.apply(this, args);
      syncRoute();
      return result;
    };
  }
  addEventListener("popstate", () => syncRoute(), true);
  addEventListener("hashchange", () => syncRoute(), true);
  addEventListener("pageshow", e => syncRoute(e.persisted), true);
  window.navigation?.addEventListener("currententrychange", () => syncRoute());
  const clean = (s, n = 180) => String(s ?? "").slice(0, n)
    .replace(/(bearer\s+|(?:cookie|password|token|api[-_]?key|secret|authorization)\s*[:=]\s*)[^\n]+/ig, "$1[redacted]")
    .replace(/(https?:\/\/[^\s?#]+)[?#][^\s]*/g, "$1")
    .replace(/[\w-]{32,}/g, "[redacted]").replace(/\s+/g, " ").trim();
  const log = (kind, args) => {
    syncRoute();
    const text = args.slice(0, 6).map(v => typeof v === "object" ? "[object]" : clean(v)).join(" ");
    logs.push(kind + " " + text.slice(0, 400));
    if (logs.length > 50) logs.shift();
  };
  for (const level of ["log", "info", "warn", "error"]) {
    const original = console[level].bind(console);
    console[level] = (...args) => { log(level, args); original(...args); };
  }
  addEventListener("error", e => log("error", [e.message, e.lineno]));
  addEventListener("unhandledrejection", e => log("rejection", [e.reason?.message ?? e.reason]));
  const visible = el => el.isConnected && el.getClientRects().length &&
    !el.closest("[hidden],[inert],[aria-hidden=true]") && getComputedStyle(el).visibility === "visible";
  // Intersect each scrollport separately on its clipped axes. The element's
  // own overflow clips its text and descendants, but not its border box.
  function clipFor(el, text = false) {
    const box = {left:0, top:0, right:innerWidth, bottom:innerHeight};
    for (let n = el; n; n = n.parentElement) {
      const style = getComputedStyle(n);
      if (Number(style.opacity) === 0 || style.contentVisibility === "hidden") return null;
      if (!text && n === el || style.overflowX === "visible" && style.overflowY === "visible") continue;
      const rect = n.getBoundingClientRect();
      if (style.overflowX !== "visible") {
        const left = rect.left + n.clientLeft;
        box.left = Math.max(box.left, left);
        box.right = Math.min(box.right, left + n.clientWidth);
      }
      if (style.overflowY !== "visible") {
        const top = rect.top + n.clientTop;
        box.top = Math.max(box.top, top);
        box.bottom = Math.min(box.bottom, top + n.clientHeight);
      }
      if (box.left >= box.right || box.top >= box.bottom) return null;
    }
    return box;
  }
  const inView = (r, box) => box && r.width > 0 && r.height > 0 && r.bottom > box.top &&
    r.top < box.bottom && r.right > box.left && r.left < box.right;
  function viewportText(root, limit) {
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    const range = document.createRange();
    let text = "", budget = limit;
    // Split only at the viewport edges. A single text node can span many lines.
    function slice(node, start, end, box) {
      if (start >= end || --budget < 0) return "";
      range.setStart(node, start);
      range.setEnd(node, end);
      const rects = Array.from(range.getClientRects());
      if (!rects.some(r => inView(r, box))) return "";
      if (end - start === 1 || rects.every(r => inView(r, box) && r.left >= box.left && r.right <= box.right))
        return node.data.slice(start, end);
      const mid = start + Math.floor((end - start) / 2);
      return slice(node, start, mid, box) + slice(node, mid, end, box);
    }
    for (let node; (node = walker.nextNode()) && text.length < limit && budget-- > 0;) {
      const el = node.parentElement;
      if (!el || el.closest("script,style,textarea,select,[contenteditable],input,noscript") || !visible(el)) continue;
      const box = clipFor(el, true);
      if (!box) continue;
      const part = clean(slice(node, 0, node.length, box), Math.min(600, limit - text.length));
      if (part) text += part + " ";
    }
    return text.trim();
  }
  const protectedField = el => el.matches("input[type=password],input[type=hidden],input[type=file]") ||
    /pass(word|code)?|otp|one-time|cc-|secret|token|cvv|cvc|card.?number/i.test(
      [el.name, el.id, el.autocomplete, el.placeholder, el.getAttribute("aria-label")].join(" "));
  const label = el => clean(el.getAttribute("aria-label") ||
    (el.labels?.[0] && viewportText(el.labels[0], 180)) || el.placeholder || el.title ||
    (el.matches("input,textarea,select,[contenteditable]") ? el.name : viewportText(el, 180)) || el.alt);
  const describe = el => [el.getAttribute("role") || el.localName, el.type || "",
    JSON.stringify(label(el)), el.disabled ? "disabled" : "",
    protectedField(el) ? "protected" : "", el.checked ? "checked" : ""].filter(Boolean).join(" ");
  const find = ref => {
    const entry = refs.get(ref);
    if (!entry || !visible(entry.el) || describe(entry.el) !== entry.label ||
        entry.href !== entry.el.href || entry.page !== location.href) {
      throw Error("Stale element. Take another snapshot.");
    }
    return entry.el;
  };
  function snapshot(prefix) {
    refs.clear();
    const lines = [clean(document.title), clean(location.origin + location.pathname),
      "CSS viewport " + innerWidth + "x" + innerHeight + " scrollY " + Math.round(scrollY)];
    const nodes = document.querySelectorAll("a[href],button,input,select,textarea,summary,[role],[contenteditable=true],[tabindex],h1,h2,h3");
    let size = 0;
    for (const el of nodes) {
      if (!visible(el)) continue;
      const rect = el.getBoundingClientRect();
      if (!inView(rect, clipFor(el))) continue;
      const ref = prefix + "-" + (refs.size + 1);
      const name = describe(el);
      refs.set(ref, { el, label: name, href: el.href, page: location.href });
      const choices = el.localName === "select" ? Array.from(el.options).slice(0, 20).map(o => clean(o.label, 48)).join("|") : "";
      lines.push("[" + ref + "] " + name + (choices ? " choices " + choices : ""));
      size += lines.at(-1).length;
      if (refs.size >= 160 || size > 14000) { lines.push("… truncated"); break; }
    }
    return lines.join("\n") + "\nVisible text: " + viewportText(document.body, 6000);
  }
  const reduced = () => matchMedia("(prefers-reduced-motion: reduce)").matches;
  function clearCursor() {
    clearTimeout(timer);
    cursor?.remove();
    cursor = null;
  }
  function aim(a) {
    let {x, y} = a;
    if (a.ref) {
      const el = find(a.ref);
      el.scrollIntoView({block:"nearest", inline:"nearest", behavior:"instant"});
      const r = el.getBoundingClientRect();
      x = (Math.max(0, r.left) + Math.min(innerWidth, r.right)) / 2;
      y = (Math.max(0, r.top) + Math.min(innerHeight, r.bottom)) / 2;
    }
    if (!(x >= 0 && x < innerWidth && y >= 0 && y < innerHeight)) return "skip";
    clearCursor();
    // Keep decorations outside the page's accessibility tree and hit testing.
    const host = document.createElement("div");
    host.setAttribute("aria-hidden", "true");
    host.style.cssText = "all:initial!important;position:fixed!important;pointer-events:none!important;" +
      "z-index:2147483647!important;top:0!important;left:0!important;width:0!important;height:0!important;";
    const root = host.attachShadow({mode:"closed"});
    const layer = document.createElement("div");
    layer.style.cssText = "position:absolute;pointer-events:none;will-change:transform;";
    const ring = document.createElement("div");
    ring.style.cssText = "position:absolute;left:-14px;top:-14px;width:26px;height:26px;" +
      "border-radius:50%;border:1px solid #70efff;background:#7061ff45;box-shadow:0 0 12px #734aff88";
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    svg.setAttribute("viewBox", "0 0 26 28");
    svg.style.cssText = "position:absolute;top:-3px;left:-3px;width:26px;height:28px;" +
      "filter:drop-shadow(0 2px 3px #15143877) drop-shadow(0 0 5px #737affbb)";
    const arrow = document.createElementNS(svg.namespaceURI, "path");
    arrow.setAttribute("d","M3 3 L22 14 L13.5 15.5 L9 24 Z");
    arrow.setAttribute("stroke-linejoin","round");
    arrow.setAttribute("stroke-width","2");
    arrow.setAttribute("stroke","white");
    arrow.setAttribute("fill","#6651ee");
    svg.append(arrow);
    const label = document.createElement("div");
    label.style.cssText = "position:absolute;font:600 11px/18px system-ui;color:white;padding:0 8px;" +
      "border-radius:12px;background:linear-gradient(115deg,#333cad,#7944dd);box-shadow:0 2px 9px #4934d73d;" +
      "left:" + (x > innerWidth-75 ? -56 : 15) + "px;top:" + (y > innerHeight-45 ? -22 : 18) + "px";
    label.textContent = "Oven";
    layer.append(ring, svg, label);
    root.append(layer);
    cursor = host;
    document.documentElement.append(host);
    const point = (x,y) => "translate3d(" + x + "px," + y + "px,0)";
    const to = point(x,y);
    const from = lastPoint || point(innerWidth * .58, innerHeight * .53);
    layer.style.transform = to;
    lastPoint = to;
    timer = setTimeout(clearCursor, 950);
    if (!layer.animate || reduced() || a.reduced) return "still";
    layer.animate([{transform:from,opacity:.2},{transform:to,opacity:1}],
      {duration:220,easing:"cubic-bezier(.2,.75,.25,1)"});
    ring.animate([{transform:"scale(.35)",opacity:0},{transform:"scale(.65)",opacity:1},
      {transform:"scale(1.8)",opacity:0}], {delay:175,duration:405,fill:"both"});
    layer.animate([{opacity:1},{opacity:0}],{delay:730,duration:200,fill:"forwards"});
    return "moving";
  }
  addEventListener("pagehide", clearCursor);
  function highlight(el) {
    if (el.animate && !reduced())
      el.animate([{outline:"3px solid #735cff"}, {outline:"3px solid transparent"}], {duration:700});
  }
  function run(a, prefix) {
    switch (a.action) {
      case "aim": return aim(a);
      case "clear_cursor": clearCursor(); return "cleared";
      case "snapshot": return snapshot(prefix);
      case "console": return logs.join("\n") || "No console messages";
      case "network": return performance.getEntriesByType("resource")
        .filter(r => r.startTime > routeSince).slice(-50).map(r => {
        const url = new URL(r.name);
        return [r.initiatorType, r.responseStatus || "?", Math.round(r.duration) + "ms",
          /^https?:$/.test(url.protocol) ? clean(url.origin + url.pathname) : url.protocol].join(" ");
      }).join("\n") || "No resource timings";
      case "wait": {
        if (document.body.innerText.includes(a.text)) return "Found";
        const candidates = document.querySelectorAll("input,textarea,button,select,[aria-label]");
        for (const el of candidates) if (visible(el) && label(el).includes(a.text)) return "Found";
        return null;
      }
      case "scroll": scrollBy(0, a.delta); return "Scrolled";
      case "back": history.back(); return "Back requested";
      case "forward": history.forward(); return "Forward requested";
      case "pointer":
        if (a.x >= innerWidth || a.y >= innerHeight) throw Error("Outside viewport");
        return target(document.elementFromPoint(a.x, a.y));
      case "press": return target(document.activeElement);
    }
    const el = find(a.ref);
    if (a.action === "style") {
      const style = getComputedStyle(el), rect = el.getBoundingClientRect();
      const result = { x:rect.x, y:rect.y, width:rect.width, height:rect.height };
      for (const prop of ["display","position","color","backgroundColor","fontSize","fontWeight",
        "fontFamily","lineHeight","margin","padding","border","borderRadius","overflow","opacity","zIndex"])
        result[prop] = clean(style[prop]);
      return JSON.stringify(result);
    }
    if (el.disabled || el.closest('[aria-disabled="true"]')) throw Error("Disabled element");
    if (a.action === "upload") {
      if (!el.matches("input[type=file]")) throw Error("Choose a file input");
      el.scrollIntoView({block:"nearest", inline:"nearest", behavior:"instant"});
      highlight(el);
      const rect = el.getBoundingClientRect(), x = rect.x + rect.width/2, y = rect.y + rect.height/2;
      if (document.elementFromPoint(x,y) !== el) throw Error("File input obscured");
      return JSON.stringify({x,y});
    }
    if (a.action === "download_url") {
      if (!el.matches("a[href]") || !/^https?:$/.test(el.protocol)) throw Error("Choose an HTTP download link");
      return el.href;
    }
    if (protectedField(el) || (el.control && protectedField(el.control)))
      throw Error("User must operate protected fields");
    el.scrollIntoView({block:"nearest", inline:"nearest", behavior:"instant"});
    highlight(el);
    switch (a.action) {
      case "click":
      case "download":
        if (a.action === "download" && el.href !== a.url) throw Error("Link changed");
        el.click();
        return "Click dispatched";
      case "fill": {
        if (!el.matches("input,textarea") || /^(submit|button|checkbox|radio|image|reset)$/.test(el.type) || el.readOnly) throw Error("Expected editable input");
        const proto = el.localName === "textarea" ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
        Object.getOwnPropertyDescriptor(proto,"value").set.call(el,a.value);
        break;
      }
      case "select": {
        if (el.localName !== "select") throw Error("Expected select");
        const option = Array.from(el.options).find(o => !o.disabled && (o.value === a.value || o.label === a.value));
        if (!option) throw Error("Choice unavailable");
        el.selectedIndex = option.index;
        break;
      }
      default: throw Error("Unknown browser action");
    }
    for (const event of ["input","change"]) el.dispatchEvent(new Event(event,{bubbles:true}));
    return "Updated";
  }
  function target(el) {
    if (!el || protectedField(el) || (el.control && protectedField(el.control)) || el.closest("iframe,object,embed")) throw Error("Unavailable or protected target");
    highlight(el);
    return describe(el);
  }
  Object.defineProperty(window, "__ovenBrowser", {value: (a, prefix, expected, expectedRevision) => {
    try {
      syncRoute();
      if (location.href !== expected) throw Error("Page changed");
      if (a.action === "route") return {value: String(revision)};
      if (expectedRevision !== undefined && expectedRevision !== revision)
        throw Error("Page changed. Take another snapshot.");
      return {value: run(a, prefix)};
    } catch (e) { return {error: clean(e.message)}; }
  }});
})();
