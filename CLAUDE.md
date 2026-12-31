# Code guidelines

Oven is a lightweight task console for coordinating coding agents. Before making a technical decision, record the alternatives and their expected effects on startup time, memory use, artifact size and ease of use. Verify the trade-offs with measurements and a walkthrough of the user steps. See the [JavaScript plugin decision record](docs/plugin-decisions.md).

- Don't write too much code in `lib.rs`/`mod.rs`. Keep it as small as possible.
- No trivial comments
- Minimal bloat (KISS, DRY, SRP)
- No unnecessary state (variables, fields, arguments)
- Each line of code should justify its existence
- Follow Rust idioms and best practices
- Latest Rust features can be used
- Descriptive variable and function names
- No wildcard imports
- Import types at top of file and use short names everywhere (e.g. `use std::sync::Arc;` then `Arc<T>`, never `std::sync::Arc<T>` inline)
- Keep consts at top of file, right after imports
- Explicit error handling with `Result<T, E>` over panics
- Place unit tests in the same file using `#[cfg(test)]` modules
- Add dependencies to global `Cargo.toml`, and then set workspace=true in specific package
- Try solving with existing dependencies before adding new ones
- Prefer well-maintained crates from crates.io
- Be mindful of allocations in hot paths
- Prefer structured logging (wide logs with a bunch of useful fields)
- Provide helpful error messages
- Make sure tests are not flaky (no weird sleeps)
- No inline magic numbers or strings
- In tests const error/status messages and assert against the shared constant
- Add #[derive(Copy)] only on structs with 1 primitive field
- NO TRIVIAL COMMENTS

# Commit messages

- Follow Conventional Commits for every commit. Use `<type>: <description>` or `<type>(<scope>): <description>`.
- Choose a type that describes the change, such as `feat`, `fix`, `docs`, `refactor`, or `test`. Use a scope when it identifies the affected component, as in `fix(desktop): preserve drafts during provider setup`.
- Mark breaking changes with `!` before the colon or a `BREAKING CHANGE:` footer.

# Desktop UI

- Use the [landing page preview](web/src/components/Preview.astro) as the visual reference for Oven Desktop. Match its proportions, hierarchy and interaction patterns. Populate branch names, context usage, file changes and timelines from live data. Hide unavailable branch names.
- Follow the system appearance. Use neutral grays in both themes and avoid blue-tinted surfaces. Reserve orange for the active workbench tab, enabled send button, inline code and timeline bars. Use red and green for meaningful states and diffs, with labels, icons or signs so color alone never carries the meaning.
- Define colors in `crates/desktop/ui/src/theme.rs` and reuse the typography, spacing, radii and controls exported by `crates/desktop/ui/src/lib.rs`. Use whitespace and subtle surface changes to separate sections. Highlight the current session with a single neutral background.
- Keep the workspace sidebar on the left, the active session in the center and the workbench on the right. Preserve access to the workbench in the session header. Each session contains ordered Pages of Blocks. Keep render slices separate from logical pages. At narrow widths, collapse tab labels to icons with tooltips and accessible names. Preserve native window controls and dragging on macOS.
- Center the composer in an empty session and dock it below an active session. Keep attachments, mode, model and send on one row. Keep tool summaries compact and expandable, with failures and pending requests clearly visible.
- Preserve keyboard navigation, visible focus, localized labels and reduced-motion behavior. Keep animations brief and avoid moving controls while a user is responding to a request.
- For visual changes, compare both themes with the preview at the minimum window size (780 × 580) and the default size (1080 × 760). Check long titles, empty and active sessions, Changes, Trace and Settings. Extend the headless GPUI tests when interactions change.

# Commands
- `cargo run -r` to build in release mode 
- `cargo test` to verify if tests pass 
- `cargo clippy --all-targets 2>&1 | rg "warning|error"` to static-check code style 
- `cargo fmt` to format code style
- `cargo test -p oven-desktop` to run desktop tests
- `cargo test -p oven-ui -p oven-icons` to verify shared components, theme contrast and icon assets
- `cargo test -p oven-desktop scenarios::` to exercise GPUI headlessly with isolated fixtures

# Architectures
- `oven-proto`: protocol vocabulary; events, state, commands
- `oven-agent`: agent loop; the tool protocol
- `oven-host`: host system interaction infrastructure
- `oven-mem`: durable memory; files, index, catalog
- `oven-app`: app layer; service composition, tools, mcp, slash commands
- `oven-desktop`: native GPUI client for workspaces, sessions, the workbench and settings
- `oven-ui`: shared GPUI components, theme and translations
- `oven-icons`: embedded icons and provider logos
- `oven-cli` owns the `oven` entry point, mode selection and subcommands
- `oven-tui` renders events and state and sends commands
