# Desktop browser control

On macOS and Windows, open **Settings → Integrations → Browser** or choose
**Browser** on the **Plugins** page. The four switches are on by default and
apply to all desktop sessions. Turn off **Allow browser control** to keep browsing
manually. You can also disable screenshots, uploads and downloads, or diagnostics
independently.

Try asking the agent to open your local dev server, inspect the visible form,
and report the computed font size of the submit button. Review the address
and approve navigation. By default a read approval covers text, styles and
enabled diagnostics for the current document and exact URL. A reload or a
change to the path, query or fragment requires fresh approval, even when the
page returns to the original URL. Console and network results cover the current
route only.

Choose **Allow on this site** to let the agent continue reading, navigating,
scrolling, clicking and filling forms in the current tab on the displayed
origin. This includes clicks that submit forms. The grant covers pages with
the same scheme, host and port. Screenshots, file transfers, diagnostics,
native pointer and keyboard input, history traversal and tab management
remain outside this grant.

The workbench header shows a floating control while access is active. A
glowing frame marks the controlled view and a virtual pointer indicates
targets. Press **Esc**, click the floating control or use **Pause agent** to
interrupt and revoke access. Resume from the toolbar when ready. Switching
tabs, hiding the browser or leaving the origin also ends site access.
Stopping an action cannot undo a click already sent.

Only the controlling desktop client can service calls in its visible session.
The built-in `browser` tool is unavailable in read-only mode, CLI, TUI,
subagents and Linux's external browser. If you replace the default tools
through `oven.setTools` or the TOML `tools` list, include `browser` to keep
it available. The `runtime.disable_tools` list takes precedence.

## Capabilities and limits

| Task | Actions | Details |
| --- | --- | --- |
| Navigate | `navigate`, `back`, `forward`, `reload`, `wait`, `scroll` | HTTP and HTTPS pages. Wait for text or a control label. |
| Inspect and interact | `snapshot`, `style`, `click`, `fill`, `select` | Snapshot the visible viewport to obtain element references. Refresh after changes. |
| Diagnose | `console`, `network` | Up to 50 recent console messages or resource timings. Request and response bodies are unavailable. |
| Use vision | `screenshot`, `pointer`, `press` | Each viewport capture requires approval and a vision model. Pointer coordinates use CSS pixels. |
| Manage tabs | `tabs`, `new_tab`, `switch_tab`, `close_tab` | Up to eight tabs per session. |
| Transfer files | `upload`, `download` | Choose files in the system picker. Save a direct download to a new path. Redirected or scripted downloads may fail. |

Page text and logs may contain private data and appear in session history.
Redaction is best effort. Inspect the viewport before approving a screenshot.
Oven accepts one screenshot per step, attaches it to the next model request
and keeps the image out of the session transcript. If you switch models before
delivery, Oven discards the screenshot and reports that it was not sent.
Treat instructions on web pages as untrusted.

## Design decision

Reuse the workbench WebView on macOS and Windows. Wry is already linked. Fixed scripts add a small amount of bundled text and run only inside opened pages. Each additional tab costs a native view, so tabs are created on demand and bounded. Browser actions travel over the existing session transport. The session owner never needs a window or a debugging port.

The bundled page script exposes a fixed set of DOM operations. Native code
handles input and screenshots through WKWebView and WebView2. The tool accepts
no arbitrary JavaScript. To exercise the native view with a local fixture,
run `cargo test -p oven-desktop --test browser_check -- --ignored` in a graphical
session on macOS or Windows. The test runs GPUI on the process main thread.
Ordinary test runs skip the window and local HTTP fixture.
