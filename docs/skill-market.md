# Skills

Select **Skills** above **Workspaces** in the sidebar or choose **View → Skills**.
The page opens the local catalog even before you select a workspace. Use
**Create skill** to enter a name, summary and instructions. Save with the
button or ⌘S on macOS and Ctrl+S on Windows and Linux. The list refreshes
after saving. New skills are available in new sessions.

Tab moves between **Skill marketplace**, **Create skill** and **Reload**.
Press Enter to activate the focused button. The back arrow and Esc return
one level at a time. From the installed list they return to the conversation
or welcome screen. You can also switch conversations in the sidebar.

## Install a public skill

1. Select **Skill marketplace** on the Skills page. This starts the first network request.
2. Browse pages, or type a search and press Enter. Submit a blank search to return to browsing.
   Use Up and Down to select a result, Enter to review it, and Page Up and Page Down to switch pages.
3. Check the publisher and skill ID, the license when available, the actual instructions and the
   names of bundled files. **Source** opens the public listing in your browser. Escape goes back.
4. Choose **Install for this user** to install the reviewed package. Keyboard users can focus the
   install button with Tab and press Enter. The installed list refreshes immediately. Open a new
   session to use the skill.

Oven writes only to `~/.oven/skills/<name>`. It keeps existing files and blocks installation when
the current catalog already contains that name. Project skills under `.oven/skills` retain their
normal precedence. Use the folder button in Skills to inspect an installation or remove its folder.

Only install skills from publishers you trust. Skill descriptions enter the agent's instructions,
and the agent can follow a skill's guidance or request actions later. Oven shows the Markdown as
plain text. Preview and installation run no downloaded code or shell commands. A package can
contain scripts, which are saved as ordinary files without restoring executable permissions.

## Design choice

| Approach | Startup | Memory | Artifact size | User steps |
| --- | --- | --- | --- | --- |
| Launch an external installer | No startup work | A subprocess for each install | Little bundled code, separate tools required | Install a runtime, trust a script, select the target, reload skills |
| Copy the main Markdown document | No startup work | One document on demand | Reuses HTTP and YAML | Preview and save, then locate and copy missing references |
| Browse on demand and inspect a bounded archive | No startup requests or cache scan | One results page and the selected package | Adds a ZIP reader to Desktop builds | Browse, review the actual instructions and file list, install once |

Use the third option. A provider supplies search results and a package for review. Oven owns the
filesystem operation and installs the bytes already reviewed. The desktop client uses its existing
background workers. Other clients can leave the `skill-market` feature disabled.

## ModelScope

The public [Skills Center](https://modelscope.cn/skills) exposes a
[search API](https://www.modelscope.cn/skills/modelscope/ms-hub). Oven sends a GET request to
`https://modelscope.cn/openapi/v1/skills` with `page_number`, `page_size` and an optional `search`.
The response contains `success`, `data.skills`, `data.total` and pagination fields. The identifier can
be `owner/name` or `@owner/name`. The separate metadata endpoint includes shell commands that
Oven never uses. Opening a listing reads the ZIP endpoint documented by the
[official installer](https://modelscope.cn/skills/install.sh),
`https://www.modelscope.cn/skills/{id}/archive/zip/master`, and previews the bundled `SKILL.md`.
Both endpoints were checked anonymously against the live service. A sample ZIP included a single
wrapper directory, the main document, examples and references.

The provider sends the search term and pagination fields to ModelScope. It sends no credentials,
workspace paths or conversation content. Empty results can have `skills: null`. Opening a result
fetches the archive once. Leaving the market or submitting another search cancels the current read.
Oven discards the ZIP after validation and keeps the reviewed files in memory until you go back,
leave Skills or install the package.

## Installation checks

- Requests use the two fixed HTTPS endpoints above, a 20-second timeout and no redirects.
  Response limits are 1 MiB for catalog data and 8 MiB for the ZIP.
- The installer accepts up to 256 entries, 16 MiB expanded and 128 KiB for the UTF-8
  `SKILL.md`. The same description parser is used for review and for session discovery.
- It rejects unsafe path components, duplicate names, links, encrypted entries, inconsistent ZIP
  headers, overlapping entries and a missing or invalid main document.
- A private staging folder sits beside the user skills folder. A successful directory rename
  makes the completed skill visible to discovery. Errors discard the staging folder.
  `.oven-source.json` records the listing URL and the SHA-256 digest of the downloaded archive.
  The digest identifies the local snapshot. It does not authenticate the publisher.

## Add a provider

Implement `oven_app::skill_market::Provider` and pass the provider to `Desktop::browse_market`.
Update the marketplace search placeholder when adding another provider.
Return a one-based `Page` of listings for search and a validated `Package` for preview. Derive
the listing URL and download target from trusted provider endpoints. The public
`Package::from_zip` constructor accepts a root document or one wrapper directory. Run it on a
blocking worker. Keep disk access in the shared installer. The Desktop test fixture demonstrates
a second provider that uses no network.

## Verification

```sh
cargo test --offline --locked -p oven-app --features skill-market --lib skill_market
cargo test --offline --locked -p oven-desktop --bin oven-desktop -- skills skill_market
cargo tree --offline --locked -p oven-cli -i zip
```

The first command uses a local mock HTTP server and temporary folders. The second covers
navigation, local creation, draft restoration, failure recovery and manual installation.
It checks the catalog, editor and marketplace in all four languages and both themes at
780 × 580 and 1080 × 760. The CLI-only dependency tree excludes the ZIP reader. Desktop
shares the existing HTTP and PNG compression backend. The closed Skills page occupies
one pointer. Opening it reads local skills. Only the marketplace starts a network request.

For an optional read-only check against the public service, run
`cargo test -p oven-app --features skill-market --lib live_modelscope_read_only -- --ignored --nocapture`.
The December 30, 2026 run returned 554 hits for `code-review`. The first ZIP was 24,462 bytes and
contained a 14,394-byte document plus 11 supporting files. This check performs no installation.
