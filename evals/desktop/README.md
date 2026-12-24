# Desktop regression tasks

The five entries in [tasks.json](tasks.json) describe historical changes. Use
a fresh copy of the indicated base commit for each attempt. Keep the model,
Oven build, operating system, time limit and intervention policy fixed for
a batch. Give the agent only the prompt, with a fresh session and no access
to later commits. Keep grading data and live logs outside the agent's readable
directories. Restrict outbound connections to the model endpoint and local
test fixtures. Disabling web tools alone still leaves network access through
shell commands. Mark an attempt invalid if it reads later commits and document
the reason. Record the run ID with the candidate patch.

Use a separate `CARGO_TARGET_DIR` for each attempt and reference checkout.
Archives can carry older timestamps than a different revision's compiled
artifacts. Sharing a target directory can silently run the wrong binary.
In a sandbox, check that `realpath Cargo.toml` and a file read both succeed
from the workspace before starting the timer.

Run `cargo test --locked -p oven-desktop` on the candidate. The named tests
in the manifest identify reference cases in the maintained tree. They were
added after the base commits. Apply equivalent checks to the candidate and
review each acceptance condition in the native app. A test filter that runs
zero tests is insufficient. Count a timeout or unmet condition as a failure.
These are manually graded tasks, with no automated agent execution.

For GPUI cases, copy the tests and their `debug_selector` calls into a
separate grading copy after the attempt. Missing selectors can make
visibility assertions pass or fail for the wrong reason. Leave the
candidate's layout and event handling unchanged.

| Task | Reference commit | Selectors needed by the tests |
| --- | --- | --- |
| `reply-actions` | `9cecb4c8` | `message-copy-{index}` on the copy button |
| `sidebar-resume` | `4bc3bce6` | `workspace-row-{i}` and `session-row-{index}` on the sidebar rows |

Record one JSON object per line in a separate file for each batch.
For example, a single attempt might look like this.

```json
{"id":"turn-activity","passed":true,"usd":null,"interventions":0}
```

Sum the estimates for all turns in the attempt, using null if any is
unknown. Count each human correction, answer or approval after the initial
prompt once. Run `python3 evals/desktop/report.py results.jsonl` for the
complete batch. Cost per success includes failed attempts in the numerator.
It is null for zero successes or any unknown cost. Keep the run settings
and raw records with the report.

Include `status` on every row to count timeouts and invalid attempts separately.
Both `timeout` and `invalid` require `passed: false` and contribute to batch totals.
If a replacement is run, keep the invalid record outside the scored batch.

For performance comparisons, include optional nonnegative integer fields
`elapsed_ms`, `provider_ms`, `steps`, `retries`, `tools`, `failed_tools`, `input_tokens`,
`output_tokens` and `cache_read_tokens` in each row. Measure elapsed time
from launch to exit, excluding grading. Sum provider time over finished
and rejected steps, including retries. Count each provider response once,
including usage from rejected steps. The turn completion event repeats
cumulative usage. Use null for unknown values.

The report gives median elapsed time and sums the counters across all
attempts, including failures. It omits a metric if any attempt lacks it.
Cache hit rate divides total cached input by total input when nonzero.
Run `python3 -m unittest discover -s evals/desktop` to check aggregation.
