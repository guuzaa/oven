# Desktop regression tasks

Each entry in [tasks.json](tasks.json) describes a historical change. Use
a fresh copy of the indicated base commit for each attempt. Keep the model,
Oven build, operating system, time limit and intervention policy fixed for
a batch. Give the agent only the prompt, with a fresh session and no access
to later commits. Keep the candidate patch and record the run ID separately.

Run `cargo test --locked -p oven-desktop` on the candidate. The named tests
in the manifest identify reference cases in the maintained tree. They were
added after the base commits. Apply equivalent checks to the candidate and
review each acceptance condition in the native app. A test filter that runs
zero tests is insufficient. Count a timeout or unmet condition as a failure.
These are manually graded tasks, with no automated agent execution.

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
