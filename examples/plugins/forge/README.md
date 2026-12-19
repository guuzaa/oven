# Forge

Forge turns a goal into a dependency-ordered plan, checks each change, and saves progress between turns. It uses the current Oven model and respects the current mode, approvals and step budget.

## Install

Build this checkout of Oven. From the repository root, copy this directory into a project's plugin directory. Replace the path below with your project path and use an empty destination for Forge.

```sh
mkdir -p /path/to/project/.oven/plugins
cp -R examples/plugins/forge /path/to/project/.oven/plugins/forge
```

For one installation across projects, use `~/.oven/plugins/forge` instead. In Oven, run `/plugins reload` and `/plugins inspect forge`. Review the source and capabilities, then approve the displayed version. Terminal users can press **Ctrl+Y** in an empty composer and **Enter**. Desktop users can choose **Approve and enable**.

## Try a task

```text
/forge Fix duplicate submissions on Enter and add a regression test for key repeat.
```

Type `/forge ` and a prefix to see subcommands. Start a goal with `/forge run` if its first word is a subcommand, for example `/forge run review the parser and fix the regression`.

| Command | Behavior | Model turn |
| --- | --- | --- |
| `/forge` or `/forge status` | Show the active goal, phase, tasks, evidence and counters | No |
| `/forge help` | List subcommands | No |
| `/forge run <goal>` | Start a new workspace task | Yes |
| `/forge pause` | Mark a pending task paused at its checkpoint | No |
| `/forge resume` | Re-scan the workspace and resume pending or paused work | Yes |
| `/forge retry` | Resume a blocked task with a fresh retry allowance | Yes |
| `/forge cancel` | Archive the current task as cancelled. Existing edits remain on disk | No |
| `/forge review [focus]` | Read-only review of the active or latest task, or the supplied focus | Yes |
| `/forge history [id]` | List recent completed and cancelled tasks or inspect one report | No |
| `/forge config [retries 0–5]` | Read or change the retry limit for new runs and explicit retries. Default 2 | No |

Oven processes slash commands between turns. **To stop a running turn, use Oven’s interrupt control first.** Check `/forge status` when idle. A queued pause or cancel cannot interrupt a running tool. If the worker stopped, inspect and re-enable Forge before resuming. Resume starts a new turn from the checkpoint and does not restore a running shell command.

## How a run progresses

1. `forge_scan` samples up to 200 root entries through the read-only filesystem API. It records known project markers. The agent can inspect relevant files.
2. `forge_plan` accepts 1–8 tasks with IDs, titles, checks and optional prerequisites. Forge rejects duplicate IDs, cycles and unknown dependencies. Independent tasks run in plan order.
3. Implementation uses the tools available to the current mode. The agent calls `forge_checkpoint` with `verify` to describe the change.
4. Verification allows workspace reads and the normal shell tool. Forge requires an observed successful check tool call in a preceding verification step before accepting `evidence`. The report distinguishes tool names from the model's account of the results. The hook cannot independently verify command output. Shell access still follows Oven’s approvals.
5. The same model reviews the task with file reads and the checkpoint tool. An `issue` reopens the task and invalidates dependent checks. An `accept` advances to the next task. A final read-only pass checks the whole goal before `finish`. The last response has tools disabled.

Repeated findings, an exhausted retry limit, three consecutive tool failures, two premature drafts without progress, or an explicit `block` stop the workflow. Resolve the cause before using `/forge retry`. A separate `/forge review` leaves checkpoints unchanged.

## Storage and limits

The workspace stores one active run and up to ten archived runs. Old reports expire first to keep the record within 58,000 JSON bytes. Forge stores goals, task summaries, findings, checks and tool counters in plaintext. Keep secrets out of these fields. The retry setting is shared across projects that use the same plugin installation via `kv_global`.

Use one client per workspace for Forge. A revision check detects stale checkpoints but cannot make concurrent read-modify-write operations atomic. Use `/plugins storage forge` to inspect usage. Clearing workspace storage deletes the active checkpoint and history. Clearing global storage resets the shared preference.

Run the offline integration tests from the repository root with `cargo test --offline -p oven-app --lib tests::forge::`. They load this package into QuickJS with a scripted model and temporary workspaces.
