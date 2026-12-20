"""Aggregate one JSONL batch. Each task must have exactly one recorded attempt."""
import json
import math
from pathlib import Path
import statistics
import sys


def performance(rows):
    totals = {}
    for field in (
        "elapsed_ms", "provider_ms", "steps", "retries", "tools", "failed_tools",
        "input_tokens", "output_tokens", "cache_read_tokens",
    ):
        values = [row.get(field) for row in rows]
        if any(v is not None and (type(v) is not int or v < 0) for v in values):
            raise ValueError(f"{field} must be a nonnegative integer or null")
        if None in values:
            continue
        if field == "elapsed_ms":
            totals["median_elapsed_ms"] = statistics.median(values)
        else:
            totals[field] = sum(values)
    for row in rows:
        for part, whole in (("failed_tools", "tools"), ("cache_read_tokens", "input_tokens")):
            if row.get(part) is not None and row.get(whole) is not None and row[part] > row[whole]:
                raise ValueError(f"{part} exceeds {whole} for {row['id']}")
    if totals.get("input_tokens") and "cache_read_tokens" in totals:
        totals["cache_hit_rate"] = totals["cache_read_tokens"] / totals["input_tokens"]
    return totals


def report(rows):
    tasks = json.loads(Path(__file__).with_name("tasks.json").read_text(encoding="utf-8"))
    expected = {task["id"] for task in tasks}
    if not tasks or len(tasks) != len(expected):
        raise ValueError("Expected a nonempty task manifest with unique IDs")
    if len(rows) != len(expected) or {row["id"] for row in rows} != expected:
        raise ValueError("Include exactly one attempt for each desktop task")
    for row in rows:
        cost = row["usd"]
        if cost is not None and (type(cost) not in (float, int) or not math.isfinite(cost) or cost < 0):
            raise ValueError("usd must be a nonnegative number or null")
        if type(row["passed"]) is not bool or type(row["interventions"]) is not int or row["interventions"] < 0:
            raise ValueError("Expected boolean passed and nonnegative integer interventions")
        if row["passed"] and row.get("status") in ("timeout", "invalid"):
            raise ValueError(f"Cannot pass a timed-out or invalid attempt: {row['id']}")
    successes = sum(row["passed"] for row in rows)
    known = all(row["usd"] is not None for row in rows)
    result = {
        "attempts": len(rows),
        "successes": successes,
        "success_rate": successes / len(rows),
        "usd_per_success": sum(row["usd"] for row in rows) / successes if successes and known else None,
        "interventions": sum(row["interventions"] for row in rows),
        **performance(rows),
    }
    if all("status" in row for row in rows):
        result["timeouts"] = sum(row["status"] == "timeout" for row in rows)
        result["invalid"] = sum(row["status"] == "invalid" for row in rows)
    return result


if __name__ == "__main__":
    with open(sys.argv[1], encoding="utf-8") as source:
        print(json.dumps(report([json.loads(line) for line in source if line.strip()])))
