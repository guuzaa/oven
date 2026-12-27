//! Oven repository components from ba8f99e2e8e73f6567827e0f523cac1035dceee7.
//! Only immutable Git blobs are staged. Never send local working-tree edits.
use super::Result;
use std::{env, fs, path::Path, process::Command};

pub const TASKS: [(&str, &str); 3] = [
    (
        "ci_windows",
        "Fix a false positive in Oven's CI job selector. A Rust slice call like buf.windows (2) currently schedules Windows jobs. Ignore slice windows calls with optional spaces or tabs before the opening parenthesis. Keep actual Windows markers, platform paths and mixed patches working. Only edit plan.py.",
    ),
    (
        "report_ids",
        "Fix malformed attempt handling in Oven's desktop evaluation report. report(rows) currently leaks KeyError or TypeError for missing or unhashable attempt IDs. Reject non-dict attempts, missing IDs and non-string IDs with ValueError. Preserve the exact manifest coverage and duplicate checks and all valid output. Only edit report.py.",
    ),
    (
        "report_p95",
        "Add p95_elapsed_ms to Oven's desktop batch report alongside the median. Use nearest rank (ceil(0.95*n), one-based) across all attempts including failures. Omit both latency metrics if any time is null or missing. Keep all validation, medians and other fields unchanged and do not reorder input rows. Only edit report.py.",
    ),
];

const SOURCE: [(&str, &str); 5] = [
    ("plan.py", "c21ce589aa86fa994d13647395e1c617b8bef245"),
    ("plan_tests.py", "bf6cd346853e48f5ff0a451929148b12643c13dc"),
    ("report.py", "1f12c7e15114810abe7e2eb1af9763c8ed673e1a"),
    ("test_report.py", "946bc2812d209e704d1739e29985d0b2fb72cfd9"),
    ("tasks.json", "0aec2f094074724724231a18cf6422004bae3f96"),
];

pub fn stage(dir: &Path) -> Result<()> {
    for (name, hash) in SOURCE {
        let blob = Command::new("git")
            .args(["--no-replace-objects", "cat-file", "blob", hash])
            .current_dir(env!("CARGO_MANIFEST_DIR"))
            .output()?;
        if !blob.status.success() {
            return Err(format!("missing Oven Git blob {hash} for {name}").into());
        }
        fs::write(dir.join(name), blob.stdout)?;
    }
    Ok(())
}

pub fn files(case: &str) -> Result<Vec<(String, String)>> {
    let dir = env::var_os("OVEN_EVAL_TEST_PATH").ok_or("missing runner directory")?;
    let (names, public) = match case {
        "ci_windows" => (
            &SOURCE[..2],
            r#"import unittest, plan_tests
from plan import plan, CLI

def load_tests(loader, tests, pattern):
    # The upstream Git integration test needs writable directories and subprocesses.
    tests.addTests(plan_tests.PlanTest(n) for n in loader.getTestCaseNames(plan_tests.PlanTest)
                   if n != "test_git_diff")
    return tests

class Whitespace(unittest.TestCase):
    def test_spaced_call(self):
        self.assertEqual(plan(["crates/oven-cli/src/main.rs"], "buf.windows (2)")["cli"], CLI[:1])
"#,
        ),
        "report_ids" => (
            &SOURCE[2..],
            r#"import unittest
import test_report
from report import report
class Malformed(unittest.TestCase):
    def test_missing_id(self):
        batch = test_report.BatchReport()
        batch.setUp()
        del batch.rows[0]["id"]
        with self.assertRaises(ValueError):
            report(batch.rows)
"#,
        ),
        "report_p95" => (
            &SOURCE[2..],
            r#"import unittest
from report import performance
class Latency(unittest.TestCase):
    def test_tail(self):
        self.assertEqual(performance([{"elapsed_ms":n} for n in [20,90,10]])["p95_elapsed_ms"], 90)
"#,
        ),
        _ => return Err("unknown repository task".into()),
    };
    let mut files = vec![("test_public.py".into(), public.into())];
    for (name, _) in names {
        files.push((
            name.to_string(),
            fs::read_to_string(Path::new(&dir).join(name))?,
        ));
    }
    Ok(files)
}

pub fn hidden(case: &str) -> &'static str {
    match case {
        "ci_windows" => {
            r#"import unittest
from plan import plan, CLI, DESKTOP
class Jobs(unittest.TestCase):
    def test_platforms(self):
        paths = ["crates/oven-host/src/lib.rs"]
        for gap in ("", " ", "   ", "\t", " \t "):
            code = "+vals.windows" + gap + "(n).count()"
            self.assertEqual(plan(paths, code), dict(cli=CLI[:1], desktop=DESKTOP[:1], bench=False))
            for marker in ('#[cfg(windows)]', "use windows_sys::Win32", "MSVC", "webview2_com"):
                result = plan(paths, code + "\n-" + marker)
                self.assertEqual(result["cli"], CLI[:3])
                self.assertEqual(result["desktop"], DESKTOP[:2])
        self.assertEqual(plan(["crates/oven-host/windows.rs"], "a.windows (1)")["cli"], CLI[:3])
"#
        }
        "report_ids" => {
            r#"import unittest,json
from report import report
from pathlib import Path
class AttemptIDs(unittest.TestCase):
    def test_bad(self):
        rows = [dict(id=t["id"],passed=True,usd=1,interventions=0) for t in json.loads(Path("tasks.json").read_text())]
        self.assertEqual(report(rows[::-1])["successes"],len(rows))
        for bad in [None,False,42,"x",[],{},rows[1]] + [dict(rows[0],id=v) for v in [None,[],{},True,123,"unknown"]]:
            with self.assertRaises(ValueError):
                report([bad]+rows[1:])
"#
        }
        "report_p95" => {
            r#"import unittest, json, statistics
from report import performance, report
from pathlib import Path
class Tail(unittest.TestCase):
    def test_rank(self):
        for size in (1,2,19,20,21,40,101):
            rows = [dict(elapsed_ms=n,passed=False) for n in reversed(range(size))]
            before = list(rows)
            out = performance(rows)
            self.assertEqual(out["p95_elapsed_ms"],(95*size-1)//100)
            self.assertEqual(out["median_elapsed_ms"],statistics.median(range(size)))
            self.assertEqual(rows,before)
        for extra in [{},{"elapsed_ms":None}]:
            self.assertNotIn("p95_elapsed_ms",performance(rows+[extra]))
        for v in (-1, True, 2.5):
            with self.assertRaises(ValueError):
                performance([dict(elapsed_ms=v)])
        tasks = json.loads(Path("tasks.json").read_text())
        rows = [dict(id=t["id"],elapsed_ms=0,passed=True,usd=0,interventions=0) for t in tasks]
        rows[0].update(passed=False, elapsed_ms=999)
        self.assertEqual(report(rows)["p95_elapsed_ms"],999)
"#
        }
        _ => unreachable!(),
    }
}

pub fn reference(root: &Path, case: &str) -> Result<()> {
    let (file, old, new) = match case {
        "ci_windows" => ("plan.py", r"windows(?!\()", r"windows(?![ \t]*\()"),
        "report_ids" => (
            "report.py",
            "    if len(rows) !=",
            "    if any(not isinstance(r, dict) or not isinstance(r.get('id'), str) for r in rows):\n        raise ValueError('invalid attempt')\n    if len(rows) !=",
        ),
        "report_p95" => (
            "report.py",
            "            totals[\"median_elapsed_ms\"]",
            "            totals['p95_elapsed_ms'] = sorted(values)[(95*len(values)-1)//100]\n            totals[\"median_elapsed_ms\"]",
        ),
        _ => unreachable!(),
    };
    let path = root.join(file);
    fs::write(&path, fs::read_to_string(&path)?.replace(old, new))?;
    Ok(())
}
