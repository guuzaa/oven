# Programmatic tool calling

Oven starts in Agent. Use `/mode ptc` when a task involves filtering or joining
many workspace reads. Use `/mode agent` to restore direct reads. The TUI cycles
available modes with Shift+Tab. Desktop lists them beside the model.
PTC exposes one tool, `run_code`. It supports reads, edits, file creation
and commands. Use Agent for checklist writes, questions, delegation and
extensions. On Windows, PTC starts disabled and needs a separate
[user decision](#ptc-isolation).
Hybrid was retired after the [P2 comparison](#p2-three-way-results).
See [workflow results](#workflow-results) for the current two-mode evaluation.

| Command | Effect in either mode |
| --- | --- |
| `/plan on` | Enable planning. Checklist writes and read-only delegation are available in Agent |
| `/ask on` | Hide write and external tools and require command approval |
| `/plan`, `/ask` | Inspect the respective setting |
| `/plan off`, `/ask off` | Clear one setting without changing modes |

When both are enabled, Ask takes priority and hides checklist writes. Changing
modes preserves both settings. With the default profile, legacy `plan` and
`ask` mode preferences and client requests enable the corresponding setting.
Desktop mode menus, the default mode picker and TUI mode cycling omit
Plan and Ask. Other custom runtime modes remain available.

## What the model sees

In PTC, `run_code` replaces the direct `file_read`, `grep` and `glob` declarations.
Its sole argument is `code`, the body of an async JavaScript function.
For instance, a model can return just the matching filenames and lines from
a multi-file investigation.

```js
const { matches } = await glob("jobs/*.log", { limit: 31 });
const files = await readMany(matches);
return files.flatMap(({ path, lines, error }) =>
  error ? [{ path, error }] : lines.flatMap((text, i) =>
    text.startsWith("FAIL") && lines[i - 1]?.startsWith("JOB ")
      ? [{ path, line: i + 1, text: text.trim() }]
      : []
  )
);
```

| Host function | Required built-in | Result |
| --- | --- | --- |
| `read(path, {offset, limit})` | `file_read` | Path, 1-based offset (default 1), lines with endings and truncation flag. Defaults to all lines within the byte cap |
| `readMany(paths, options)` | `file_read` | One read result or `{path,error}` per path, in input order. Accepts the same options as read |
| `findRead(glob, pattern?)` | `file_read`, `glob`, plus `grep` for a regex | Up to eight distinct files with path and text or a per-path error, plus a truncation flag |
| `stat(path)` | `file_read` | Byte count and file/directory flags |
| `list(path, {limit})` | `file_read` | `{entries,truncated}` with name, workspace-relative path, is_file, is_dir and is_symlink per entry |
| `grep(regex, {path, include, case_insensitive, limit})` | `grep` | Matches with path, 1-based line and text |
| `glob(pattern, {path, limit})` | `glob` | Matching paths |

Each path in `readMany` consumes one of the 32 calls. With a single glob,
31 slots remain. A denied path or directory leaves the other reads intact.
Keep the batch within the shared request and byte budgets. The host checks
each path individually, including paths from typed directory listings.
Symlinks are listed without following them.

Grep and glob start at the workspace root by default. Grep uses a Rust
regular expression, a case-sensitive search and an optional filename glob.
Positive limits above 100 (list and glob) or 200 (grep) use the default cap
and set `clamped`. Clamping alone leaves `truncated` false. Glob flags truncation only
when another matching path exists. Grep conservatively flags a full result
or any clipped line. Rust regex excludes look-around and backreferences. Invalid limits still fail.
On uncaught host errors the tool reports the function and a bounded argument
preview. Syntax, runtime and async errors include the program line number
when QuickJS supplies a source location.

A successful tool result contains the returned JSON value under `result` and an `execution`
object with `calls`, successful `reads`, `repeated_reads`, `errors` and
`truncated`. Repeats count successful explicit reads of the same path string
within the turn, including calls made by `readMany`. They exclude the host's
proposal, preflight and verification reads. Treat a hit
limit, clipped text or caught error as a reason to check completeness.
Intermediate reads stay out of model history unless the program returns them.
The live tool detail includes source and a per-operation trace.

## Batch API design

| Approach | Startup | Memory | Distribution | Model workflow |
| --- | --- | --- | --- | --- |
| Write a Promise.all loop for every task | Unchanged | One batch | No helper | One rejection discards the batch |
| Compose readMany over read in the worker | Only parsed on a PTC call | One bounded batch plus per-file results | Small embedded helper | One call preserves successful files and reports individual failures |
| Add a host batch operation | Additional host dispatch | Separate batch accounting | Additional Rust API | Requires independent permission and quota handling |

Use a worker helper and retain per-read host checks. Return typed directory
entries in PTC so the model can filter folders before reading. The profile
and plugin directory listing keeps its existing string array.

## First-decision experiment design

| Choice | Startup and size | Memory | Workflow |
| --- | --- | --- | --- |
| Route by keywords | Extra production logic | Small per turn | Can misclassify conditional requests |
| Separate default instructions by mode | Small embedded text, same process | Reuse project instructions | Explicit scopes can go straight to checked replacement |
| Filter receipts on the provider boundary | No startup work | Copy only matching messages | Preserve durable evidence and retry details |
| First-response capture | Example and offline driver only | Bounded requests | Test model decisions without executing generated code |

Measure the current prompt (A), explicit workflows (B), mode-specific base
instructions (C) and a stronger tool description (D). Prioritize avoiding
unsafe substitutions, then correct direct calls, then smaller requests.
Check execution separately on the full task suites.

## P2 evaluation decisions

| Option | Startup and size | Memory | Workflow |
| --- | --- | --- | --- |
| Inline JS compositions | A few KB of embedded code, same lazy worker | Bounded discovery and existing IPC limits | Short edits, optional post-commit command, one model tool |
| New native methods | New Rust protocol and validation paths | Additional host state | More methods and authorization checks to maintain |
| Full repository builds | Additional build tools and setup per run | Compiler and build cache | Broad coverage, untrusted build scripts |
| Isolated repository components | Only the example reads Git blobs | Small temporary projects | Run existing unit tests plus independent regressions |

Use JS compositions and isolated components. Keep the two PTC variants for
the comparison. Retire Hybrid if Single matches or beats its completion rate
on each suite, improves paired successful latency on repository work and
reduces aggregate input and output tokens against Hybrid. Check capability
losses separately and document the migration before switching.

## Short editing programs

For a small project, `return await findRead("*.py")` collects source and tests.
For a larger one, `return await findRead("*.py", "def report")` reads only
matching files. These helpers consume one search and one request per distinct
path. Narrow the search or filter in JS when the result exceeds the 32 KiB cap.

Use `editFile(path, old, replacement, test?)` for a unique literal match or
`editFiles(edits, test?)` for one change per file. Both use the normal batch
checks. The optional command runs only after every replacement verifies.
A missing shell binding rejects the combined request before proposing.
Approval, command failure or a nonzero exit can occur after publication.
Check the receipt before retrying.

```js
return await editFiles([
  {path: "pricing.py", old: "round(x)", new: "round(x, 2)"},
  {path: "invoice.py", old: "sum(values)", new: "sum(values, 0)"}
], "python3 -m unittest -q");
```

## Single file workflow decisions

| Option | Startup and distribution | Memory | Workflow |
| --- | --- | --- | --- |
| Ask the model to emit the loop | No additional bindings | Per-program path list | Repeated discovery and paths in the transcript |
| Compose glob, proposal and commit in JS | Small embedded helper, no new process | Same worker budgets | One expression with per-target Rust validation |
| Add a second bulk writer | More host code | Another batch representation | Duplicate authorization and version checks |
| Delegate create and shell through mounted tools | Two shared tool references when enabled | Bounded worker replies | Existing hooks, command approvals and execution limits |

Use the JS helper and delegate only to enabled built-ins.

## Single-tool workflow

| Choice | Startup | Memory | Distribution | Workflow |
| --- | --- | --- | --- | --- |
| Hybrid | Existing registration | Pending proposal per driver | Existing worker | Model submits the proposal in a separate step |
| Single | Same lazy worker startup | Program-local proposal and host receipt | Embedded JS bindings and prompt | One program can discover, propose, commit and verify |
| General tool proxy | More schemas to bind | Catalog and nested execution state | Additional host dispatch | Also requires command approvals and long-task scheduling |

Use `/mode ptc` in a supported session. PTC limits the provider declaration
and direct tool resolution to `run_code`, even with `discovery = "always"`.
The host still mounts the tools required by Agent.

For a uniform literal substitution in a known scope, start with one expression.
The helper needs `glob` and the batch edit functions. It refuses an empty or
truncated glob. Each file must contain the old text exactly once. Preflight
failure leaves all targets untouched. Publication remains per file.

```js
return await replaceInFiles({glob: "jobs/**/*.rs", old: "old_api()", new: "new_api()"});
```

For narrower scopes, filter the matches or build different replacements
per file before proposing. Replacements require the file reader, editor
and batch edit capability. Ask or disabling `apply_edits` removes all
replacement functions. Use Agent for checklist writes, questions, delegation
and extensions.

```js
const {matches, truncated} = await glob("jobs/**/*.rs");
if (truncated || !matches.length) return {count: matches.length, truncated};
const proposal = await proposeEdits(matches.map(path => ({
  path, old_string: "old_api()", new_string: "new_api()"
})));
return await applyEdits(proposal.proposal);
```

PTC also accepts `applyEdits(proposal)`. Each operation consumes one
worker request. This example uses three of the 32 requests regardless
of file count. Each proposal and commit must be awaited separately.
A program may commit once and the pending proposal expires on exit.
The Rust dispatcher checks the current step, runs the normal batch
permission hook and execution gates, and applies per-file hooks,
preflight, version checks and verification. The 15-second worker exchange
deadline excludes time waiting on shell commands and their approval.
Cancellation or timeout during publication
may require rechecking the affected paths.

The script receives `requested`, `verified` and `failed`. Its return value
is stored under `result`. Only the host supplies the top-level `changes`
and `execution.apply` used for history and verification. An exception
after a completed commit preserves those fields and adds
`execution.program_error`. History keeps the receipt in preference to an
oversized script result. A script cannot submit a proposal from another
program by copying its ID.

For `replaceInFiles`, the host records an untruncated root glob and adds
`glob`, `matched`, `modified` and `scopeComplete` to the commit receipt.
`modified` counts published paths, including any that failed readback.
`scopeComplete` requires one replacement group with exactly the discovered
paths, matching requested and verified counts, and no failures. This covers
the files found at discovery time. A concurrent process can add a file later.
Absent or false scope evidence does not establish full coverage.

When preparing a model request, Oven matches successful `run_code` results
to the original tool call ID. For receipts with `execution.apply`, it omits
the replay-only `changes` list and any duplicate summary in `result`. It keeps
failure details, additional return values, test results and program errors.
The stored message and undo data retain the full evidence.

### Create a file and run tests

```js
await createFile("labels.py", "def tags(text):\n    return text.split(',')\n");
return await bash("python3 -m unittest -q", {timeout_secs: 60});
```

The host checks each operation against the enabled built-ins and current
turn. `createFile` requires `file_write`, accepts up to 64 KiB of UTF-8
and refuses to overwrite an existing path. Ask removes it. Each `bash`
call uses the normal command policy. In Ask the user approves or declines
each actual command separately. Commands run on the host with the same
access as the regular shell tool. The JS sandbox does not isolate them.
The timeout defaults to 60 seconds and accepts 1–300 seconds. Inspect
`exitCode`, including nonzero exits, and `truncated` before using the
last 4096 characters of each of `stdout` and `stderr`.

Await each proposal, commit, creation and command separately. A program can
test after a commit. Completed creations and commands appear in host-owned
`execution.effects`, even when later JS throws. Actions are independent.
A failed command does not roll back earlier writes. The replacement receipt
does not provide undo for creations or arbitrary shell effects.

## Batch edit safeguards

Within one program a proposal may cover 1–100 distinct writable UTF-8 files.
Each workspace-relative target must fit in 64 KiB before and after editing.
The sum of the larger size per file is capped at 2 MiB. Serialized proposals
must fit in 32 KiB. Empty, ambiguous and unchanged matches fail.

A proposal alone makes no changes. Only the latest successful proposal can
be applied, once, within its original program. The host checks all hooks,
identities and versions before writing. It checks identity and version
again under the write lock and reads each published file back. Switching
modes or toggling Ask invalidates a pending proposal.

Check `verified` against `requested`. The `changes` groups contain published
paths and replacements for history and undo previews. Entries in `failed`
include a path, reason and whether the write occurred. Inspect unverified
writes before proposing any retry. After a partial commit, only propose
paths still needing work. Cancellation or timeout can interrupt reporting,
so recheck the workspace in those cases. A preflight conflict leaves the
whole batch unwritten.

## PTC isolation

Run `oven ptc status` for the user preference and local isolation capability.
The active session also needs an enabled PTC mode, `run_code` and at least one
compatible read operation. A profile or the selected model can prevent use.

| User preference | macOS and supported Linux builds | Windows |
| --- | --- | --- |
| `auto` (default) | OS sandbox | Off |
| `required` | OS sandbox | Off |
| `process` | OS sandbox | Single-use process without OS sandbox |

Only authorize Windows process compatibility if you accept the risk.
A QuickJS vulnerability could let model-generated code access your files,
credentials or network with your user privileges. Native, Full Access and
MXC settings grant no PTC authorization. This preference applies to every
project for this user.

1. In a local interactive terminal, run `oven ptc process` and read the warning.
   Press Enter to cancel or type the requested phrase to confirm.
2. Reopen the project and use `/mode ptc` when available.
3. Run `oven ptc required` or `oven ptc auto` to revoke process compatibility.
   The parent rechecks before each worker launch and each batch of host
   operations. Changing the configuration file also invalidates pending
   Windows PTC approvals, even if compatibility is turned back on immediately.
   Already dispatched operations can finish. Check tool results before
   retrying and reopen the session to rebuild the list of tools.

The setting lives in `~/.oven/config.toml`. Project `.oven.toml` files cannot
set it. A malformed or linked user configuration cannot grant process access.

```toml
[ptc]
isolation = "auto"
```

## Execution and limits

| Approach | Startup | Memory | Distribution | User workflow |
| --- | --- | --- | --- | --- |
| Trusted profile callback | No extra process | Shared host | Existing QuickJS | Unsuitable for model code |
| Per-call QuickJS subprocess | Spawn only on run_code | One bounded VM plus parent buffers | Same executable | Stateless JS across providers |
| External interpreter | Interpreter startup per call | Additional runtime | Separate install or bundled interpreter | Platform-dependent APIs |

The parent starts a fresh copy of the executable with an empty environment
for each call. Embedders must call `oven_app::init_plugin_processes()` at
process entry before starting the app. The child enters the macOS sandbox
or a Linux seccomp filter (x86-64 and AArch64) before accepting source.
Sandbox initialization failure aborts execution, even with `process` selected.
On Windows the worker requires a separate startup header on the parent's
private pipe before reading code. It receives no user configuration. Other
targets omit PTC. The JavaScript API exposes no shell, network, module loader
or filesystem access. The parent mediates the enabled functions.

The parent validates operation names, checks step scope and runs the normal
pre-tool hook on each operation before using the workspace service. Pending
requests are processed in batches with up to four concurrent host futures.
Results resume JavaScript in request order once a batch completes. Switching
modes or cancelling the turn drops the worker and cancels pending reads.

- Each program gets 32 host requests, 8 MiB of QuickJS heap, a 512 KiB JS
  stack, two seconds of JS execution excluding host waits and 15 seconds
  for the exchange excluding shell calls and their approval.
- Source and returned JSON each have a 32 KiB limit. Oversized JSON returns
  a UTF-8 preview of at most 512 bytes, the original byte count and a hint,
  with `execution.truncated` set by the host. Worker messages have a 128 KiB
  limit and total bidirectional payload is limited to 2 MiB.
- A read returns up to 64 KiB. List and glob return at most 100 entries.
  Grep returns at most 200 matches with 512 bytes of text each and allows
  8 MiB per file and 64 MiB scanned across the program.

To opt out, set `disable = ["ptc"]` under `[modes]` or
`disable = ["run_code"]` under `[tools]` in the [runtime configuration](runtime.md).
Disabling a built-in removes its functions. With no eligible reads, the
mode is omitted.

## Workflow results

### First decisions

The [144 responses](ptc-first-eval.csv) used DeepSeek V4 Flash, four rounds,
rotating variant order and up to four concurrent requests. Each request
used a fresh non-streaming conversation. All responses contained one
`run_code` call. The driver inspected the code without executing it.
Five positive prompts per round covered the original request and explicit
3, 10, 30 and 100 file scopes in English and Chinese. An exact decision
returns only `replaceInFiles` with the expected glob and both literals.
Four controls covered unknown scope, a first-line condition, an import
refactor and a read-only count.

| Variant (cumulative) | Exact positive | Controls using replaceInFiles | Controls flagged for review | Mean input | Mean output | Median ms |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| A Previous Single | 19/20 | 0/16 | 0/16 | 1,955.1 | 221.5 | 1,014.5 |
| B Explicit workflows | 20/20 | 0/16 | 1/16 | 2,064.1 | 230.3 | 932.5 |
| C PTC base prompt | 20/20 | 0/16 | 1/16 | 1,388.1 | 215.7 | 873 |
| D Stronger tool description | 20/20 | 0/16 | 0/16 | 1,418.1 | 216.5 | 942 |

A searched before acting on one 30-file prompt. B and C each produced one
conditional program that read first lines before a targeted `editFiles`.
The review flag detects potential writes or shell calls in text. It cannot
establish that a program made an incorrect edit. D combined 20 exact
decisions with no flagged controls and used 27.5% less input than A.
We chose D for the live tasks. A single miss and small timing differences
give little evidence for ranking the variants by reliability or speed.

### Agent and PTC

The [60 live sessions](ptc-workflows-eval.csv) used the same model and
fixtures as the [previous comparison](#p2-three-way-results). Each task
ran three times per mode, alternating order in fresh workspaces, with seven
steps, a 60-second provider timeout and no provider retries. Suites ran
concurrently. Seconds sum session durations through final answer or failure,
excluding independent grading. Token counts include all steps. Uncached
input subtracts provider-reported cache reads.

| Suite | Mode | Passed | Seconds | Steps | Input | Uncached | Output |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Batch | Agent | 9/12 | 105.356 | 68 | 320,085 | 83,029 | 36,180 |
| Batch | PTC | 12/12 | 21.286 | 24 | 37,969 | 8,785 | 2,925 |
| Coding | Agent | 9/9 | 36.840 | 46 | 129,891 | 18,019 | 5,856 |
| Coding | PTC | 9/9 | 37.179 | 33 | 70,047 | 18,463 | 6,760 |
| Repository | Agent | 9/9 | 59.534 | 48 | 228,469 | 44,021 | 11,263 |
| Repository | PTC | 9/9 | 39.029 | 29 | 102,462 | 38,718 | 7,401 |
| All | Agent | 27/30 | 201.730 | 162 | 678,445 | 145,069 | 53,299 |
| All | PTC | 30/30 | 97.494 | 86 | 210,478 | 65,966 | 17,086 |

| Task | Median Agent seconds | Median PTC seconds | PTC faster on paired successes |
| --- | ---: | ---: | ---: |
| 3 files | 4.263 | 1.627 | 3/3 |
| 10 files | 5.606 | 1.683 | 3/3 |
| 30 files | 7.620 | 1.460 | 3/3 |
| 100 files | 17.058 (step limit) | 2.067 | No successful pair |
| Calendar intervals | 3.829 | 3.163 | 3/3 |
| Tags module | 3.810 | 3.418 | 3/3 |
| Invoice rounding | 4.425 | 6.131 | 1/3 |
| Oven CI Windows detection | 5.592 | 3.719 | 3/3 |
| Oven report ID validation | 9.170 | 5.461 | 3/3 |
| Oven report p95 latency | 5.122 | 3.513 | 3/3 |

PTC was faster in 25 of 27 pairs where both passed. Their summed durations
were 91.266 s for PTC and 148.727 s for Agent, a 38.6% reduction. On the
nine successful batch pairs the reduction was 71.2% (15.058 vs 52.353 s).
All three Agent runs on 100 files exhausted their steps after editing 75,
100 and 100 files respectively. None delivered a final answer.

Every PTC batch used one program followed by the answer. All 429 files
verified with complete scope and no separate lookup. The previous Single
run used the helper first in 9/12 and finished in one program in 8/12.
Batch time fell from 30.162 to 21.286 s, input fell 42.3% and output fell
37.6%. Total input per task stayed within 3,108–3,255 tokens across sizes.
Commit time summed to 272 ms. Between-run differences also include provider
variability, prompt caching and model sampling.

PTC passed all nine [isolated repository tasks](#repository-tasks-and-decision)
in 34.4% less time than Agent. The coding suite took 0.339 s longer overall.
Invoice rounding accounted for both slower pairs and 2,168 PTC reasoning
tokens against 731 for Agent. In round two a local `const read` collided
with a worker parameter before any writes. The retry succeeded. Round three
used separate edit and test programs. The worker now scopes the program
inside a block, covered by a regression test. These numbers include the
original retry and predate that fix.

## P2 three-way results

[All 90 trials](ptc-p2-eval.csv) ran on DeepSeek V4 Flash before removing
Hybrid. Single became the only PTC implementation. Agent remains the default.
The variants rotated order over three rounds for each task. They used fresh
workspaces, the same prompts within each task, seven steps, a 60-second
provider request timeout and no provider retries. Suites overlapped in time.
Latency covers the prompt through completion or failure and excludes the
independent grader. Totals sum session times. The medians below are in seconds.

| Task | Agent | Hybrid | Single | Passed A / H / S |
| --- | ---: | ---: | ---: | ---: |
| 3 files | 3.897 | 4.830 | 2.407 | 3 / 3 / 3 |
| 10 files | 5.579 | 3.917 | 2.690 | 3 / 3 / 3 |
| 30 files | 10.294 | 5.534 | 1.823 | 3 / 3 / 3 |
| 100 files | 19.324 | 6.632 | 2.610 | 3 / 3 / 3 |
| Calendar intervals | 4.266 | 4.267 | 2.879 | 3 / 3 / 3 |
| Tags module | 3.732 | 4.140 | 2.823 | 3 / 3 / 3 |
| Invoice rounding | 5.238 | 5.825 | 5.498 | 3 / 3 / 3 |
| Oven CI Windows detection | 5.286 | 6.154 | 3.812 | 3 / 2 / 3 |
| Oven report ID validation | 8.578 | 8.722 | 8.521 | 3 / 3 / 3 |
| Oven report p95 latency | 5.298 | 5.369 | 4.066 | 3 / 3 / 3 |

| Suite | Mode | Passed | Total s | Steps | Input | Uncached input | Output |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Batch | Agent | 12/12 | 115.050 | 63 | 332,229 | 97,349 | 40,411 |
| Batch | Hybrid | 12/12 | 65.026 | 59 | 235,526 | 41,094 | 11,044 |
| Batch | Single | 12/12 | 30.162 | 28 | 65,774 | 15,598 | 4,687 |
| Coding | Agent | 9/9 | 41.510 | 47 | 131,673 | 16,985 | 5,966 |
| Coding | Hybrid | 9/9 | 43.101 | 48 | 160,033 | 20,769 | 6,846 |
| Coding | Single | 9/9 | 33.967 | 31 | 82,560 | 17,152 | 6,075 |
| Repository | Agent | 9/9 | 60.733 | 46 | 215,521 | 47,073 | 11,007 |
| Repository | Hybrid | 8/9 | 59.020 | 48 | 251,490 | 48,610 | 10,600 |
| Repository | Single | 9/9 | 49.347 | 37 | 155,985 | 45,521 | 8,982 |
| All | Agent | 30/30 | 217.293 | 156 | 679,423 | 161,407 | 57,384 |
| All | Hybrid | 29/30 | 167.147 | 155 | 647,049 | 110,473 | 28,490 |
| All | Single | 30/30 | 113.476 | 96 | 304,319 | 78,271 | 19,744 |

### Repository tasks and decision

The [repository fixtures](../crates/oven-app/examples/ptc_eval/repo.rs) use
five fixed Git blobs from Oven revision `ba8f99e2e8e73f6567827e0f523cac1035dceee7`.
Each task stages one Python component, its existing tests and a new regression
test. The CI suite omits only `test_git_diff`, which requires writes and
child processes. The grader protects upstream tests and the task manifest,
checks allowed paths and runs independent hidden cases. All original
implementations failed the new checks and reference patches passed.

- Fix false Windows scheduling in `.github/ci/plan.py` for Rust slice calls
  with whitespace. Preserve real platform markers and mixed patches.
- Reject malformed attempt IDs in `evals/desktop/report.py` with ValueError.
  Preserve duplicate checks and complete coverage of the task manifest.
- Add nearest-rank p95 elapsed time to that report. Include failed attempts,
  preserve order and omit incomplete metrics. Check ranks around multiples of 20.

All 27 repository solutions passed public and hidden tests. In the second
CI round Hybrid used five programs for discovery, reading, repeated search
and proposal, followed by a separate commit and test. It ran out of steps
before answering. Single was faster in five of the eight successful pairs
with Hybrid. It used 15.0% less time, 33.9% less input and 13.6% less output
on these pairs. Against Agent it won six of nine. One 16.093 s Agent ID
validation trial accounts for much of the aggregate gap. Excluding that
pair, Single took 39.784 s against 44.640 s for Agent.

Across the full suite Single matched or exceeded Hybrid completion in
every group. It cut elapsed time by 32.1%, input by 53.0% and output by
30.7%. Removing Hybrid met the decision criteria. This sample covers small
components in one repository. It cannot establish performance for full
repository builds, large refactors, plugins or delegation. Those last
two capabilities remain available in Agent.

### Effect of the helpers

- Single used an edit helper in all 18 coding and repository sessions.
  It combined the edit and command in 15, including eight of nine synthetic
  tasks compared with five last time. Six sessions called `findRead`.
- The synthetic suite took 33.967 s compared with 37.993 s in the previous
  run and used 31 steps compared with 35. Relative to Agent this run,
  uncached input rose 1.0% and output rose 1.8% despite lower overall input.
  Cache state, sampling and provider latency vary across runs.
- In the second tags trial Single created the new module, then mistakenly
  included a new import in the old text. The host preserved creation evidence
  and reported a program error. The retry edited only the remaining file and
  tested successfully. Hybrid recovered from a literal mismatch and an
  undeclared direct glob call in two other coding trials.
- All modes changed 429/429 batch targets correctly. Single committed in
  the first program nine times and finished with just one program eight
  times, down from twelve and eleven last run. Batch steps rose from 25 to
  28 even as elapsed time fell from 31.393 s to 30.162 s.

In the CSV, `find_read` and `edit_helper` count programs containing those
calls, including retries. `edit_test` counts programs with a confirmed commit
and shell effect. A recorded `program_errors` event can overlap a nested
`host_errors` event. The 54 coding and repository sessions were checked for a
successful test after the final write. Post-run changes tightened this check
in the harness and removed Hybrid routing and configuration. The timing
data comes from the comparison binaries.

## P0.1, P0.2 and P1 comparison

[All 63 trials](ptc-p1-eval.csv) used DeepSeek V4 Flash. Each task ran three
times per variant, rotating order within each round. Each session had a fresh
workspace, a seven-step limit, a 60-second provider request timeout and zero
provider retries. Timing covers prompt submission through answer or failure,
including tool calls and excluding the independent grader. The table gives
medians in seconds, including failures. Each cell has just three observations.

| Task | Agent | Hybrid | Single | Passed A / H / S |
| --- | ---: | ---: | ---: | ---: |
| Replace in 3 files | 4.953 | 5.815 | 2.290 | 3 / 3 / 3 |
| Replace in 10 files | 5.616 | 4.470 | 1.984 | 3 / 3 / 3 |
| Replace in 30 files | 10.046 | 5.307 | 2.063 | 3 / 3 / 3 |
| Replace in 100 files | 20.775 | 9.598 | 1.898 | 1 / 2 / 3 |
| Merge calendar intervals | 4.238 | 3.753 | 3.907 | 3 / 3 / 3 |
| Create and integrate a tags module | 4.095 | 5.420 | 3.534 | 3 / 3 / 3 |
| Round invoices across two modules | 4.352 | 6.328 | 5.316 | 3 / 2 / 3 |

| Suite | Mode | Passed | Total s | Provider s | Steps | Input | Uncached input | Output | Tool errors |
| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Batch | Agent | 10/12 | 121.716 | 118.063 | 70 | 398,987 | 99,083 | 40,785 | 0 |
| Batch | Hybrid | 11/12 | 91.000 | 87.475 | 58 | 250,323 | 51,027 | 21,543 | 3 |
| Batch | Single | 12/12 | 31.393 | 28.660 | 25 | 60,791 | 14,711 | 5,087 | 0 |
| Coding | Agent | 9/9 | 38.743 | 36.094 | 48 | 134,435 | 20,003 | 5,869 | 0 |
| Coding | Hybrid | 8/9 | 47.431 | 44.367 | 46 | 155,451 | 22,331 | 7,994 | 4 |
| Coding | Single | 9/9 | 37.993 | 34.893 | 35 | 98,372 | 20,676 | 6,567 | 0 |

### Batch findings

The fixture and grader match the P0 comparison below. Single used
`replaceInFiles` first in 12/12 trials. All first programs committed and
verified the entire batch. Eleven went directly to the final answer and
one ran a follow-up grep. Relative to the previous Single run, programs
fell from 30 to 13, steps from 42 to 25 and elapsed time from 67.933 to
31.393 seconds (−53.8%). Commits took 203 ms in total, close to the prior
200 ms. The shorter interaction with the model accounts for most of the
gain. The prompt and API changed together, so their individual effects
cannot be separated.

Agent and Single each changed 429/429 targets correctly. Agent reached
the step limit before answering in two 100-file trials. Hybrid verified
329 targets through batch commits and changed another 50 individually.
In the final 100-file trial it returned a nested proposal and then a
diagnostic summary. Neither staged a proposal. Both commit requests
failed and individual edits covered only half the files. An earlier
100-file trial recovered from exceeding the host request limit.

Single reduced total time by 74.2% against Agent and 65.5% against Hybrid.
Restricting comparisons to pairs where both succeeded, Single was faster
in 10/10 against Agent (−67.6% total) and 10/11 against Hybrid (−53.3%).

### Coding findings

The [three small Python projects](../crates/oven-app/examples/ptc_eval/coding.rs)
exercise runnable code on synthetic fixtures. The harness enables file
creation and the exact command `python3 -m unittest -q` alongside the four
batch tools. Every variant sees the same task and public tests. The grader
checks the allowed file set, rejects edited tests and reruns public and
hidden tests on a separate copy. Hidden cases include 80 randomized interval
sets, Unicode folding and actual delegation, and per-line Decimal rounding
for negative and large values. Completion also requires a successful test
run by the model and a final answer.

All 27 final workspaces passed both sets of tests. Hybrid exhausted its
steps on the second invoice trial after two literal mismatches. It wrote
the corrected modules on the last step and never completed a passing test
run or final answer. Its two other tool errors were recoverable mismatches
in the tags task.

Single combined the edit and test in 5/9 programs that committed changes.
It created the new module in all three tags trials. Compared with Agent it
won six of nine pairs, saving 2.010 s on tags but spending an extra 0.190 s
on intervals and 1.070 s on invoices across the three rounds. The overall
0.750 s difference (1.9%) is small. Invoice answers used 2,929 output tokens
against 2,239 for Agent, including 1,176 vs 494 reasoning tokens. Across
coding tasks Single reduced input by 26.8% but used 3.4% more uncached
input and 11.9% more output. Cache state and provider latency vary. These
samples do not establish a general speed or billing advantage. Relative to
Hybrid, Single saved 19.9% overall and 16.9% on the eight successful pairs.

CSV `files` counts targets for batch and initial project files for coding.
`modified` counts correct targets or changed source modules respectively.
`replace_first` indicates a first program containing the helper call.
`edit_test` counts programs with both a commit receipt and a shell effect.
`bash` and `file_write` include nested effects. `apply_ms` is available for
nested commits only. `tool_errors` counts failed top-level calls. A nonzero
command exit can be returned as data. `tested` records a passing model test
run. In these trials every passing run followed the final edit.

## P0 three-way batch edit comparison

[36 fresh trials](ptc-single-eval.csv) compared Agent, Hybrid and Single
using DeepSeek V4 Flash. The three variants rotated through each order
position once per size. All used the same user prompt, fixture, four base
tools, seven-step ceiling, 60-second request timeout and zero provider
retries. Single used its own mode prompt and API description. Each trial
started with a fresh workspace containing one literal match per target,
12 log files and three unrelated Rust files. Passing required a completed
response, exact contents of all fixture files, and a program call for PTC.
Single also checked that all top-level tool events were for `run_code`.
The medians include failures and recovery steps. Timing starts at prompt
submission and ends when it returns. Each group contains only three trials.

| Files | Agent | Hybrid | Single | Single vs Agent | Single vs Hybrid | Median steps A / H / S |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 3 | 4.248 s | 5.251 s | 3.933 s | −7.4% | −25.1% | 4 / 4 / 3 |
| 10 | 7.498 s | 5.868 s | 4.122 s | −45.0% | −29.8% | 5 / 6 / 3 |
| 30 | 8.698 s | 5.504 s | 6.438 s | −26.0% | +17.0% | 4 / 4 / 4 |
| 100 | 20.621 s | 9.412 s | 4.231 s | −79.5% | −55.0% | 6 / 6 / 3 |

| Total | Agent | Hybrid | Single |
| --- | ---: | ---: | ---: |
| Passed | 12/12 | 11/12 | 12/12 |
| Correct target files | 429 | 330 | 429 |
| Elapsed | 133.358 s | 95.091 s | 67.933 s |
| Provider time | 130.566 s | 91.771 s | 64.983 s |
| Model steps | 60 | 63 | 42 |
| Input tokens | 353,515 | 259,028 | 136,687 |
| Uncached input tokens | 100,843 | 43,348 | 37,743 |
| Output tokens | 41,663 | 14,334 | 11,041 |
| Failed tool calls | 0 | 1 | 4 |

Single reduced total elapsed time by 49.1% against Agent and 28.6% against
Hybrid. Round two at 100 files heavily influenced that second difference.
Hybrid returned a diagnostic wrapper around its first proposal, so the
host never staged it. Its first commit failed. The next proposal and commit
covered just one file. It ran out of steps after proposing the remaining
edits. That trial took 28.930 s. The corresponding Single trial took 3.499 s.
Restricting the comparison to the 11 pairs where both succeeded, Single
won seven and took 64.434 s against 66.161 s (−2.6%). It used 36.3% fewer
input tokens overall on those pairs but 4.8% more uncached input and 22.6%
more output. This sample cannot establish a consistent billing advantage.

Single issued 30 programs. Each session submitted and verified all its
targets inside one program, but every session ran a separate discovery
program first. Eight used exactly two programs and a final response.
None performed a separate verification program after commit. All twelve
nested commits together took 200 ms. In the CSV, `before_commit` and
`after_commit` count programs strictly before the first and after the last
successful commit tool event. Explicit read counters cover programs with
execution metadata. A failed program may have performed reads as well.

Four Single tool errors recovered within the original step ceiling.

- Round one at 30 files and round two at 10 files passed the whole
  proposal to a binding that expected its ID.
- Round two at 30 files used two globs and a read and stat per path.
  The 32-request limit stopped it after 15 paths. The turn took 15.568 s.
- Round three at 100 files submitted a parallel read batch exceeding the
  remaining request budget after one glob. It recovered with grep and a
  batch proposal.

The live suite ran a frozen binary. The final implementation accepts the
proposal object or ID, routes the internal apply through the shared Agent
gate and execution helper, and preserves host evidence when results exceed
the history cap. Local replay of each trial's first program containing
`applyEdits` against the same synthetic fixture verified 429 targets in
12/12 programs. This isolated replay used a mock provider, excluded initial
discovery programs and did not change the live timings or retry counts.

## Earlier batch edit comparison

[24 live trials](ptc-batch-eval.csv) used DeepSeek V4 Flash on fresh
synthetic workspaces. Each mode had the same user prompt, four base tools,
seven model steps, no provider retries and a 60-second request timeout.
Mode order alternated by round and size. Each target under `jobs/` was a
one-line Rust file with one `old_api()` call. The task was to rename it
to `new_api()`. A pass required a completed response, exact contents of
all targets and 15 unchanged fixture files, plus use of `run_code` in PTC.
Timings cover the prompt through completion or failure. Each median
includes all three trials, including the failed Agent attempt.

| Files | Passed Agent / PTC | Agent median | PTC median | PTC elapsed change | Median input Agent / PTC | Median output Agent / PTC |
| ---: | --- | ---: | ---: | ---: | ---: | ---: |
| 3 | 3/3 · 3/3 | 3.971 s | 4.824 s | +21.5% | 9,881 / 13,331 | 680 / 704 |
| 10 | 3/3 · 3/3 | 5.864 s | 3.439 s | −41.4% | 15,985 / 11,774 | 1,197 / 575 |
| 30 | 3/3 · 3/3 | 9.325 s | 6.089 s | −34.7% | 30,696 / 19,102 | 2,911 / 1,045 |
| 100 | 2/3 · 3/3 | 17.812 s | 6.929 s | −61.1% | 53,232 / 27,237 | 7,360 / 1,101 |

PTC used one commit per session and verified 429/429 target files.
Agent made 379 individual edits. Its second 100-file trial read all 100
and edited 50 before the step limit. The two successful Agent trials
took 15.848 s and 17.812 s. PTC recovered from one failed program in
round three at 100 files. Its grep used a negative look-ahead. The tool
description now explicitly mentions the regex restriction. This clarification,
the file identity recheck and desktop history changes followed the live
trials and were tested locally.

Total elapsed time was 110.022 s for Agent and 68.109 s for PTC. Provider
steps accounted for 107.001 s and 64.632 s respectively. PTC used 230,950
input tokens (42,022 uncached) and 11,420 output tokens. Agent used 321,099
input tokens (90,187 uncached) and 37,397 output tokens. Cache behavior
and service latency vary. Three trials per size on uniform files cannot
establish a crossover point for arbitrary edits.

The 100-file commits took 55–71 ms each. Only one PTC trial proposed in
its first program. Five ran another program after successful verification.
One 30-file trial read all 30 targets twice. For small changes, extra model
turns and generated JavaScript can outweigh batching. The CSV counts
programs before the proposal and after apply, and reports explicit reads
from successful programs. A useful next comparison would measure the
share of discovery-and-proposal programs and redundant verification calls
against mixed files with zero, one and multiple matches.

## Initial live comparison

One DeepSeek V4 Flash run per case and mode on temporary synthetic projects.
The example limits the profile to file reads, grep, glob and file edits.
Steps count completed model steps. Input and output tokens are summed over
usage events, including retries within the turn.

| Case | Mode | Passed | Seconds | Steps | Input | Output | Tool errors |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: |
| Review logs | Agent | Yes | 1.99 | 3 | 6,965 | 241 | 0 |
| Review logs | PTC | Yes | 4.89 | 5 | 11,677 | 624 | 1 |
| Migrate three files | Agent | Yes | 4.10 | 5 | 12,835 | 734 | 0 |
| Migrate three files | PTC | Yes | 5.30 | 6 | 14,719 | 884 | 1 |
| Trace startup | Agent | Yes | 3.22 | 5 | 10,953 | 337 | 0 |
| Trace startup | PTC | Yes | 2.34 | 3 | 6,375 | 296 | 0 |

PTC recovered from both errors. It saved two steps on the startup trace
and took more steps on the other cases. These small fixtures and varying
cache hits give no general cost or latency estimate. Agent remains the default.

## Repeated comparison after batch changes

DeepSeek V4 Flash ran each task three times per variant. Each session started
in a new temporary workspace with the same four built-ins and a seven-step
ceiling. The large review used 24 logs containing 960 records, two relevant
failures and 960 decoys. The first pass alternated Agent and PTC A. PTC B
ran later against the same fixtures and reuses the Agent measurements.
The [36 trial records](ptc-eval.csv) include failures and cache misses.

PTC A added readMany, typed entries, error locations, limit clamping and a
batch prompt. Even a small result could be marked incomplete when the model
requested too high a limit. Two programs exceeded the 32 KiB output cap.
PTC B separated clamping from truncation, introduced bounded previews and
tightened the instructions to use the requested scope in one program.

| Variant | Passed | Passed without tool errors | Model steps | Input | Uncached input | Output | Total seconds |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Agent | 10/12 | 9/12 | 62 | 230,921 | 45,961 | 11,720 | 69.20 |
| PTC A | 6/12 | 6/12 | 62 | 198,747 | 39,003 | 9,641 | 67.14 |
| PTC B | 11/12 | 11/12 | 55 | 168,883 | 35,635 | 10,682 | 65.60 |

Per-task values below are medians across all three attempts, including
iteration-limit failures. Each pair is Agent / PTC B.

| Task | Passed | Steps | Input | Uncached input | Output | Seconds |
| --- | --- | --- | --- | --- | --- | --- |
| Review 12 logs | 3 / 2 | 5 / 3 | 14,048 / 7,493 | 2,656 / 2,629 | 866 / 578 | 4.66 / 4.40 |
| Migrate three files | 3 / 3 | 5 / 5 | 12,908 / 13,254 | 1,960 / 2,502 | 716 / 713 | 4.35 / 4.56 |
| Trace startup | 3 / 3 | 4 / 3 | 9,009 / 6,840 | 1,201 / 1,154 | 437 / 398 | 3.54 / 3.29 |
| Review 960 records | 1 / 3 | 7 / 6 | 39,866 / 23,468 | 9,786 / 6,042 | 2,019 / 1,494 | 11.34 / 8.23 |

The large task accounted for most of the input savings. Two Agent attempts
hit the step limit. PTC B used readMany in all 12 attempts. Its 40 run_code
calls took a median 26 ms each. The three-file migration still used five
model steps in both modes. PTC added 542 uncached input tokens at the median.

The review checker requires each expected path and code together on a line,
the expected number of log references and no mention of the decoy label.
All fixture files are checked against the expected contents. The startup
checker looks for the service name and tolerates extra prose. One PTC B
review found the correct pair but repeated the path and discussed decoys.
It remains a failure. In that turn the model also copied an ambiguous
`limit=all` into JavaScript. The worker identified the undefined variable
on line 3 and the model recovered. After measurement the declaration was
clarified to say to omit options, verified with a local model stub.

These samples measure a single model, task mix and cache environment. Timing
includes failed attempts. The later pass may benefit from a warm cache and
the changes were evaluated together. Keep Agent as the default.

## Run the current comparison

The [example](../crates/oven-app/examples/ptc_eval.rs) compares Agent and
the current single-tool PTC. The historical Hybrid implementation and
`--three-way` option are retired. Use the saved CSVs for those results.
Coding and repository checks need macOS and `/opt/homebrew/bin/python3`.
The offline checks exercise isolation, known-bad inputs and reference patches.

```sh
cargo build --offline -p oven-app --example ptc_eval
target/debug/examples/ptc_eval --check-coding
target/debug/examples/ptc_eval --check-repo
```

Capture the current first request with a local mock and check the planned
matrix offline. The baseline is a sanitized capture of the previous Single
prompt. Inspect the candidate for local instructions before a live run.
With `DEEPSEEK_API_KEY` set, append `--live` to the Python invocation for 144
paid requests and redirect stdout to a private JSONL file.

```sh
HOME="$(mktemp -d)" target/debug/examples/ptc_eval --first-template > candidate.json
python3 crates/oven-app/examples/ptc_eval/first.py crates/oven-app/examples/ptc_eval/baseline.json candidate.json
```

For paid runs set `DEEPSEEK_API_KEY`. Each run needs a fresh home. The
repository suite sends the pinned component sources and task context to
the selected model. The test runner clears the environment, denies writes,
network and child processes, and accepts only `python3 -m unittest -q`.

```sh
HOME="$(mktemp -d)" target/debug/examples/ptc_eval --live --edits --extended > edits.jsonl
HOME="$(mktemp -d)" target/debug/examples/ptc_eval --live --coding --extended > coding.jsonl
HOME="$(mktemp -d)" target/debug/examples/ptc_eval --live --repo --extended > repo.jsonl
```

Extended edits run 24 sessions. Coding and repository each run 18.
Add `--ptc-only` to omit Agent or omit `--extended` for one pass.
Without a suite flag the example runs review, migration and startup tasks.
Every JSONL record includes generated programs, tool outcomes, usage and
the answer or failure. A failed task leaves remaining trials running and
makes the suite exit nonzero at the end.
