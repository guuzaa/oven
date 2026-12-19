import type en from "../i18n/en";
import { typesafeI18nObject } from "typesafe-i18n";
import { desktopName, files, platform } from "./assets";
const os = platform(navigator.userAgent, navigator.maxTouchPoints);
const list = document.querySelector<HTMLElement>("#packages");
const hero = document.querySelector<HTMLAnchorElement>("#primary");
const badge = document.querySelector<HTMLElement>("#badge");
const notice = document.querySelector<HTMLElement>("#notice");

const messages: typeof en.live = JSON.parse((badge ?? notice)!.dataset.messages!);
const m = typesafeI18nObject(document.documentElement.lang, messages);
const cards = document.querySelectorAll<HTMLElement>("[data-package]");
const size = (bytes: number) => (bytes / 1048576).toFixed(1) + " MiB";

function renderDesktop(apps: ReturnType<typeof files>) {
  for (const card of cards) {
    const file =
      apps.find((asset) => asset.name === card.dataset.package) ??
      apps.find((asset) => desktopName(asset.name) === card.dataset.package);
    const action = card.querySelector<HTMLAnchorElement>("[data-download]")!;
    const state = card.querySelector<HTMLElement>("[data-state]")!;
    if (!file) {
      state.textContent = m.missing();
      continue;
    }
    card.querySelector("code")!.textContent = file.name;
    action.href = file.href;
    action.download = file.name;
    action.hidden = false;
    state.hidden = true;
    card.querySelector<HTMLElement>("[data-size]")!.textContent = " · " + size(file.size);
    if (os === card.dataset.os || (card.dataset.os === "Ubuntu" && /Ubuntu/.test(navigator.userAgent))) {
      action.classList.remove("outline-action");
      card.classList.add("border-brand!");
    }
  }
}

// The standalone CLI also covers Linux distributions without a desktop package.
if (hero && os === "Linux" && !/Ubuntu/.test(navigator.userAgent)) {
  const cli = hero.parentElement?.querySelector<HTMLAnchorElement>('a[href="#install"]');
  if (cli) {
    hero.before(cli);
    cli.classList.remove("outline-action");
    hero.classList.add("outline-action");
  }
}

async function load() {
  const response = await fetch("/latest", { signal: AbortSignal.timeout(8000) });
  if (!response.ok) throw Error("Release unavailable");
  const release = await response.json();
  const assets = files(release);
  const apps = assets.filter((a) => a.group === "Desktop");
  if (badge) badge.textContent = m.badge({ tag: release.tag_name });
  if (!list || !notice) return;
  notice.textContent = release.tag_name;
  renderDesktop(apps);
  for (const group of ["CLI", "Other"]) {
    const rows = assets
      .filter((a) => a.group === group)
      .sort(
        (a, b) =>
          Number(b.label.startsWith(os)) - Number(a.label.startsWith(os)) || a.label.localeCompare(b.label),
      );
    if (!rows.length) continue;
    const heading = document.createElement("h2");
    heading.className = "mb-4 mt-10 text-xl font-semibold";
    heading.id = group.toLowerCase();
    heading.textContent = group === "CLI" ? m.cli() : m.other();
    list.append(heading);
    for (const file of rows) {
      const link = document.createElement("a");
      link.href = file.href;
      link.className = "flex flex-wrap items-center justify-between gap-2 border-t border-rule py-4 text-sm";
      const title = document.createElement("span");
      title.className = "break-all font-medium";
      title.textContent = file.label;
      const detail = document.createElement("small");
      detail.className = "mt-1 block font-mono text-secondary";
      if (group !== "Other") detail.textContent = file.name;
      title.append(detail);
      link.append(title, m.download() + " ↓  " + size(file.size));
      list.append(link);
    }
  }
}
load().catch(() => {
  if (notice) notice.textContent = m.unavailable();
  for (const card of cards) {
    card.querySelector<HTMLElement>("[data-state]")!.textContent = m.github();
  }
});
