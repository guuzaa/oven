// Shared by the standalone docs and the routed landing page.
(() => {
  const toggle = document.querySelector(".menu-toggle");
  const nav = document.getElementById("navigation");
  const close = () => toggle.setAttribute("aria-expanded", "false");
  toggle.addEventListener("click", () => {
    toggle.setAttribute("aria-expanded", String(toggle.getAttribute("aria-expanded") !== "true"));
  });
  document.addEventListener("click", (event) => {
    if (!toggle.contains(event.target)) close();
  });
  document.addEventListener("keydown", (event) => {
    if (event.key === "Escape" && toggle.getAttribute("aria-expanded") === "true") {
      close();
      toggle.focus();
    }
  });
  document.addEventListener("focusin", (event) => {
    if (!nav.contains(event.target) && event.target !== toggle) close();
  });
  window.matchMedia("(max-width: 48rem)").addEventListener("change", close);
  toggle.classList.add("ready");
})();
