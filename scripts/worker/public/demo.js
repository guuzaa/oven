// Illustrative transcripts only. The Edit transcript doubles as the static fallback.
(() => {
  const stage = document.querySelector(".hero-art");
  const log = document.getElementById("demo-log");
  const scenes = stage.querySelector(".scenes");
  const status = stage.querySelector(".demo-status");
  const play = document.getElementById("play");
  const replay = document.getElementById("replay");
  const reduced = matchMedia("(prefers-reduced-motion: reduce)");
  const examples = {
    Edit: [...log.children].map(line => line.textContent),
    Plan: [
      "› Plan the JSON output change.",
      "✓ Read src/cli.rs",
      "✓ Read tests/ls.rs",
      "1. Add --json to the ls command",
      "2. Serialize the directory entries",
      "3. Test empty and nested directories",
      "Plan ready for review.",
    ],
    Agents: [
      "› Review the new flag in parallel.",
      "↳ explore#1   Check CLI behavior",
      "↳ explore#2   Check test coverage",
      "✓ explore#1   Text output unchanged",
      "✓ explore#2   Missing empty folder case",
      "Add a test for an empty directory.",
    ],
    Memory: [
      "› What’s our rule for CLI changes?",
      "✓ Recalled a workspace memory",
      "  Keep the default text output stable.",
      "  Put new formats behind a flag.",
      "I’ll keep JSON opt-in with --json.",
    ],
    Trace: [
      "$ oven trace show --failed",
      "1 turn · 2 steps · 1 tool",
      "agent 1",
      "└── turn 1",
      "    └── step 1 · tool use",
      "        ✗ bash · exit code 1",
      "Test failed: expected [] for empty dir.",
    ],
  };

  let current = "Edit";
  let count = 0;
  let timer;
  function render() {
    const lines = examples[current];
    const done = count === lines.length;
    const state = done ? ({ Trace: "failed", Plan: "waiting" }[current] || "done")
      : !timer ? "paused" : count === 1 ? "thinking" : "working";
    stage.dataset.state = state;
    const labels = { failed: "Test failed", waiting: "Review plan", done: "Complete",
      paused: "Paused", thinking: "Thinking", working: "Working" };
    const message = current + " · " + labels[state];
    if (status.textContent !== message) status.textContent = message;
    const label = done ? "Play again" : timer ? "Pause demo" : "Resume demo";
    play.title = label;
    play.setAttribute("aria-label", label);
    play.querySelector("path").setAttribute("d", timer ? "M5 3h3v14H5z M12 3h3v14h-3z" : "M6 3l11 7-11 7z");
    while (log.childElementCount < count) {
      const i = log.childElementCount;
      const text = lines[i];
      const line = document.createElement("div");
      const style = i === 0 ? "prompt-line" : text.startsWith("+") ? "added"
        : text.includes("✗") || text.startsWith("Test failed") ? "error"
        : i === lines.length - 1 ? "result" : "";
      line.className = "line " + style;
      if (text.startsWith("✓")) {
        const check = document.createElement("span");
        check.textContent = "✓";
        line.append(check, text.slice(1));
      } else {
        line.textContent = text;
      }
      log.append(line);
    }
  }
  function pause() {
    clearInterval(timer);
    timer = undefined;
    render();
  }
  function resume() {
    timer = setInterval(() => {
      count++;
      if (count === examples[current].length) pause();
      else render();
    }, 720);
    render();
  }
  function select(name, animate) {
    clearInterval(timer);
    timer = undefined;
    current = name;
    for (const button of scenes.children) {
      button.setAttribute("aria-pressed", String(button.textContent === name));
    }
    log.replaceChildren();
    log.setAttribute("aria-label", name + " example");
    count = animate ? 1 : examples[name].length;
    if (animate) resume();
    else render();
  }
  for (const name of Object.keys(examples)) {
    const button = document.createElement("button");
    button.type = "button";
    button.textContent = name;
    button.addEventListener("click", () => select(name, !reduced.matches));
    scenes.append(button);
  }
  play.addEventListener("click", () => {
    if (timer) pause();
    else if (count === examples[current].length) select(current, true);
    else resume();
  });
  replay.addEventListener("click", () => select(current, true));
  reduced.addEventListener("change", () => select(current, false));
  document.addEventListener("visibilitychange", () => {
    if (document.hidden && timer) pause();
  });
  const home = stage.closest("[data-view]");
  new MutationObserver(() => {
    if (home.hidden && timer) pause();
  }).observe(home, { attributes: true, attributeFilter: ["hidden"] });
  scenes.hidden = play.hidden = replay.hidden = false;
  select(current, !home.hidden && !reduced.matches);
})();
