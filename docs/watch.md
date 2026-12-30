# Watch a file or set a timer

Use `/watch` in a live conversation. Start a watch, keep chatting and get a
single notification when it fires. No provider key is needed for a manual
watch. The command does not spend a model turn, launch a shell or run a
network request.

| Example | Result |
| --- | --- |
| `/watch change build/report.txt` | Report a change, replacement, creation or removal. `/watch build/report.txt` is equivalent. |
| `/watch create out/new report.txt` | Wait for the file to appear. Include spaces as typed, without quotes. |
| `/watch remove tmp/job.lock` | Wait for an existing file to disappear. |
| `/watch after 10m` | Report once in ten minutes. Use whole seconds, `s`, `m` or `h`. |
| `/watch list` | Show active watches and the eight most recent outcomes. Bare `/watch` also lists them. |
| `/watch stop 2` | Cancel watch 2. Use `/watch stop all` to cancel all active watches in this session. |

Desktop shows active watches above the input field. Use the close button on
a row to stop that watch without changing the draft. A clock marks a session
with an active watch in the sidebar. When a manual watch finishes while you
are away, the desktop can show a system notification with the workspace
name. Open it to return to the conversation. The file path stays out of the
system notification. Use `/watch list` to review recent results.

A watch becomes ready
after the initial file check. Creation requires an absent file and removal
requires a present one. Wait for the ready state before starting work that
could immediately trigger the watch.

## Asking the agent to react

Ask the main agent to use the `watch` tool, for example to check a report
when the build creates it. The call returns a watch number after setup, so
the model can finish its reply. A tool-created watch can send one event back
to the agent, which may incur a model request. During an active turn it can
join the tool results. An idle session can resume on that event. Native mode
keeps the event for the next interactive turn. The event sent to the model
contains the number and outcome. Accessing file contents requires a separate
tool call under the current permissions.

Only the main agent in a user-initiated turn can start a tool watch.
An unattended wake cannot arm another one. A model can list or stop its own
watches. Manually created watches stay private to the user. To turn off both
interfaces, include `"watch"` in `[runtime].disable_tools` and start a new
session.

## Limits

- Each session allows eight active watches. A timer or file deadline must
  be between one second and 24 hours. File watches default to 24 hours.
- Use an ordinary project-relative file. Protected paths, parent traversal,
  links and directories are rejected. Oven checks the workspace and file
  identity on each sample. It reads metadata, including modification time
  and length. It never reads file contents for this check.
- Samples normally run two seconds apart. Changes that leave the same
  metadata or happen entirely between samples can go undetected.
- Watches live in the session owner. Clearing the session, changing
  controllers or shutting down the owner clears them. Changing execution
  permissions can cancel pending watches. Watches do not survive a restart.
