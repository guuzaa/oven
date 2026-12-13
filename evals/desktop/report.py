"""Aggregate one JSONL batch. Each task must have exactly one recorded attempt."""
import json
import math
from pathlib import Path
import sys


def report(rows):
    tasks = json.loads(Path(__file__).with_name("tasks.json").read_text(encoding="utf-8"))
    expected = {task["id"] for task in tasks}
    if len(rows) != len(expected) or {row["id"] for row in rows} != expected:
        raise ValueError("Include exactly one attempt for each desktop task")
    for row in rows:
        cost = row["usd"]
        if cost is not None and (type(cost) not in (float, int) or not math.isfinite(cost) or cost < 0):
            raise ValueError("usd must be a nonnegative number or null")
        if type(row["passed"]) is not bool or type(row["interventions"]) is not int or row["interventions"] < 0:
            raise ValueError("Expected boolean passed and nonnegative integer interventions")
    successes = sum(row["passed"] for row in rows)
    known = all(row["usd"] is not None for row in rows)
    return {
        "attempts": len(rows),
        "successes": successes,
        "success_rate": successes / len(rows),
        "usd_per_success": sum(row["usd"] for row in rows) / successes if successes and known else None,
        "interventions": sum(row["interventions"] for row in rows),
    }


if __name__ == "__main__":
    with open(sys.argv[1], encoding="utf-8") as source:
        print(json.dumps(report([json.loads(line) for line in source if line.strip()])))
