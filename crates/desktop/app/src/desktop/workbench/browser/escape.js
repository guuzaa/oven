(() => {
  // Native child views (including focused subframes) own their key events.
  const ipc = window.ipc || window.webkit?.messageHandlers?.ipc;
  addEventListener("keydown", event => {
    if (event.isTrusted && !event.isComposing && !event.repeat && event.key === "Escape" &&
        !event.altKey && !event.ctrlKey && !event.metaKey && !event.shiftKey)
      ipc?.postMessage("oven:escape");
  }, true);
})();
