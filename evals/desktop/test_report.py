import json
from pathlib import Path
import unittest

from report import report


class BatchReport(unittest.TestCase):
    def setUp(self):
        tasks = json.loads(Path(__file__).with_name("tasks.json").read_text(encoding="utf-8"))
        self.rows = [
            dict(id=task["id"], passed=True, usd=1, interventions=0)
            for task in tasks
        ]

    def test_one_attempt_per_task(self):
        self.assertEqual(report(self.rows)["success_rate"], 1)
        with self.assertRaises(ValueError):
            report(self.rows[:-1])
        with self.assertRaises(ValueError):
            report(self.rows[:-1] + self.rows[:1])

    def test_failed_attempts_contribute_to_cost_and_performance(self):
        for row in self.rows:
            row.update(elapsed_ms=100, input_tokens=10, cache_read_tokens=5, tools=2)
        self.rows[0].update(passed=False, elapsed_ms=900, input_tokens=60, cache_read_tokens=0)
        result = report(self.rows)
        self.assertEqual(result["median_elapsed_ms"], 100)
        self.assertEqual(result["tools"], 2 * len(self.rows))
        self.assertEqual(result["usd_per_success"], len(self.rows) / (len(self.rows) - 1))
        self.assertEqual(result["cache_hit_rate"], 5 * (len(self.rows) - 1) / result["input_tokens"])

    def test_missing_data_does_not_count_as_zero(self):
        for row in self.rows:
            row.update(input_tokens=12, cache_read_tokens=0)
        self.assertEqual(report(self.rows)["cache_hit_rate"], 0)
        self.rows[0].update(cache_read_tokens=None, usd=None, elapsed_ms=50)
        result = report(self.rows)
        self.assertIsNone(result["usd_per_success"])
        self.assertNotIn("cache_hit_rate", result)
        self.assertNotIn("median_elapsed_ms", result)

    def test_timeouts_and_invalid_attempts_cannot_pass(self):
        for row in self.rows:
            row["status"] = "completed"
        for row, status in zip(self.rows, ("timeout", "invalid")):
            row["status"] = status
            with self.assertRaises(ValueError):
                report(self.rows)
            row["passed"] = False
        result = report(self.rows)
        self.assertEqual(result["timeouts"], 1)
        self.assertEqual(result["invalid"], 1)
        self.assertEqual(result["successes"], len(self.rows) - 2)

    def test_impossible_counts_are_rejected_for_each_attempt(self):
        for invalid in [dict(tools=1, failed_tools=2), dict(input_tokens=0, cache_read_tokens=1),
                        dict(steps=True), dict(retries=-1)]:
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                report([{**self.rows[0], **invalid}, *self.rows[1:]])
