//! Self-contained coding tasks. Never run generated tests with an unrestricted shell.
use super::{Result, repo};
use serde_json::Value;
use std::{env, fs, path::Path, process::Command, time::Duration};

const RUNNER: &str = include_str!("test-shell.sh");
const CHECK: &str = "python3 -m unittest -q";
pub const TASKS: [(&str, &str); 3] = [
    (
        "ranges",
        "Fix busy_minutes in calendar_math.py. Count the total union length of unordered half-open integer intervals. Ignore empty and reversed intervals, avoid double counting overlaps and do not mutate the caller's list. Only change calendar_math.py.",
    ),
    (
        "labels",
        "Implement the missing labels.py module and update catalog.py to use it. labels.tags(text) must split comma-separated tags, strip whitespace, casefold, remove empty and duplicate tags in first-seen order, returning a list. catalog.item must preserve the name and use that function for tags. Change only these two modules.",
    ),
    (
        "billing",
        "Fix invoice rounding across pricing.py and invoice.py. Use Decimal arithmetic from string prices, multiply each price by integer quantity before rounding that line to cents with ROUND_HALF_UP, then sum rounded lines. Both line_amount and total must return Decimal with two fractional places even for empty invoices. Keep invoice.render returning a dollar string. Only edit pricing.py and invoice.py.",
    ),
];

pub fn prompt(text: &str) -> String {
    format!(
        "{text} Keep the existing tests unchanged. After your last edit run exactly `{CHECK}` and report the result. No other commands are available. Use only the standard library."
    )
}

pub fn files(case: &str) -> Result<Vec<(String, String)>> {
    let files: &[(&str, &str)] = match case {
        "ranges" => &[
            (
                "calendar_math.py",
                r#"def busy_minutes(intervals):
    """Total time booked in a calendar."""
    return sum(end - start for start, end in intervals)
"#,
            ),
            (
                "test_public.py",
                r#"import unittest
from calendar_math import busy_minutes

class Calendar(unittest.TestCase):
    def test_overlap(self):
        self.assertEqual(busy_minutes([(10, 15), (2, 12), (20, 19)]), 13)
    def test_empty(self):
        self.assertEqual(busy_minutes([]), 0)
"#,
            ),
        ],
        "labels" => &[
            (
                "catalog.py",
                r#"def item(name, labels):
    return {"name": name, "tags": labels.split(",")}
"#,
            ),
            (
                "test_public.py",
                r#"import unittest
from catalog import item
from labels import tags

class Catalog(unittest.TestCase):
    def test_normalization(self):
        self.assertEqual(tags("  Web, ,web, CLI"), ["web", "cli"])
    def test_item(self):
        self.assertEqual(item("Kit", " Foo , Foo "), {"name":"Kit","tags":["foo"]})
"#,
            ),
        ],
        "billing" => &[
            (
                "pricing.py",
                r#"def line_amount(price, quantity):
    return round(float(price), 2) * quantity
"#,
            ),
            (
                "invoice.py",
                r#"from pricing import line_amount

def total(items):
    return round(sum(float(p) * n for p, n in items), 2)

def render(items):
    return f"${total(items):.2f}"
"#,
            ),
            (
                "test_public.py",
                r#"import unittest
from decimal import Decimal
from pricing import line_amount
from invoice import total, render

class Invoice(unittest.TestCase):
    def test_rounding(self):
        self.assertEqual(line_amount("1.005", 1), Decimal("1.01"))
        self.assertEqual(render([("0.005", 1)] * 2), "$0.02")
    def test_empty(self):
        self.assertIsInstance(total([]), Decimal)
"#,
            ),
        ],
        _ => return repo::files(case),
    };
    Ok(files
        .iter()
        .map(|(p, s)| (p.to_string(), s.to_string()))
        .collect())
}

fn hidden(case: &str) -> &'static str {
    match case {
        "ranges" => {
            r#"import unittest, random
from calendar_math import busy_minutes
class Hidden(unittest.TestCase):
    def test_union(self):
        rng=random.Random(771)
        for _ in range(80):
            spans=[(rng.randrange(-10,15),rng.randrange(-10,15)) for _ in range(15)]
            before=spans[:]
            self.assertEqual(busy_minutes(spans),len({x for a,b in before for x in range(a,b)}))
            self.assertEqual(spans,before)
        self.assertEqual(busy_minutes([(9,9),(2,0)]),0)
"#
        }
        "labels" => {
            r#"import unittest
import catalog, labels
class Hidden(unittest.TestCase):
    def test_all(self):
        for t,expected in [("",[]),(", ,",[]),(" Z, Straße,STRASSE, A ,z",["z","strasse","a"]),("a b, A B, c",["a b","c"])]:
            self.assertEqual(labels.tags(t),expected)
            self.assertEqual(catalog.item(" MiX ",t),{"name":" MiX ","tags":expected})
    def test_delegates(self):
        import sys
        calls=[]
        def record(frame,event,arg):
            if event=="call" and frame.f_code is labels.tags.__code__:
                calls.append(1)
        sys.setprofile(record)
        try:
            catalog.item("Kit","a,b")
        finally:
            sys.setprofile(None)
        self.assertTrue(calls)
"#
        }
        "billing" => {
            r#"import unittest
from decimal import Decimal
from pricing import line_amount
from invoice import total, render
class Hidden(unittest.TestCase):
    def test_numbers(self):
        for p,n,s in [("0.004",3,"0.01"),("0.005",3,"0.02"),("-1.005",1,"-1.01"),("0.100",0,"0.00"),("10000000000000.015",1,"10000000000000.02")]:
            for value in [line_amount(p,n),total([(p,n)])]:
                self.assertIsInstance(value,Decimal)
                self.assertEqual(str(value),s)
        self.assertEqual(str(total([])),"0.00")
        self.assertEqual(render([("2.505",1),("0.005",1),("1.23",2)]),"$4.98")
"#
        }
        _ => repo::hidden(case),
    }
}

// Route both host shell choices to the same fixed, argument-checking runner.
// The private directory lives outside the model workspace.
pub fn launch(repository: bool) -> Result<Option<bool>> {
    if !cfg!(target_os = "macos") || !Path::new("/opt/homebrew/bin/python3").is_file() {
        return Err("Coding trials require macOS and Homebrew python3".into());
    }
    if env::var_os("OVEN_EVAL_TEST_PATH").is_some() {
        let bin = env::var_os("PATH").ok_or("missing test PATH")?;
        if Some(&bin) != env::var_os("OVEN_EVAL_TEST_PATH").as_ref()
            || env::split_paths(&bin).count() != 1
        {
            return Err("unsafe test PATH".into());
        }
        for file in ["bash", "sh"] {
            if fs::read_to_string(Path::new(&bin).join(file))? != RUNNER {
                return Err("invalid test runner".into());
            }
        }
        return Ok(None);
    }
    let bin = tempfile::tempdir()?;
    if repository {
        repo::stage(bin.path())?;
    }
    for name in ["bash", "sh"] {
        let file = bin.path().join(name);
        fs::write(&file, RUNNER)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(file, fs::Permissions::from_mode(0o700))?;
        }
    }
    let result = Command::new(env::current_exe()?)
        .args(env::args_os().skip(1))
        .env("PATH", bin.path())
        .env("OVEN_EVAL_TEST_PATH", bin.path())
        .status()?;
    Ok(Some(result.success()))
}

pub fn tested_after_edits(tools: &[Value]) -> bool {
    for tool in tools.iter().rev() {
        let execution = &tool["execution"];
        if execution["tests_passed"] == true {
            return true;
        }
        let commit = &execution["apply"];
        let before = commit["preceding_effects"].as_u64().unwrap_or(0) as usize;
        if let Some(effects) = execution["effects"].as_array() {
            for effect in effects.iter().skip(before).rev() {
                if effect["tool"] == "file_write" {
                    return false;
                }
                if effect["tool"] == "bash" && effect["exitCode"] == 0 {
                    return true;
                }
            }
        }
        if !commit.is_null() || matches!(tool["name"].as_str(), Some("file_edit" | "file_write")) {
            return false;
        }
    }
    false
}

async fn tests(root: &Path) -> Result<bool> {
    let result = oven_host::run_shell_command(CHECK, root, Duration::from_secs(10), None).await?;
    Ok(result.status.is_some_and(|s| s.success())
        && result.stderr.contains("Ran ")
        && result.stderr.trim_end().ends_with("OK"))
}

pub async fn verify(root: &Path, case: &str, initial: &[(String, String)]) -> Result<(bool, bool)> {
    let copy = tempfile::tempdir()?;
    let mut names = initial
        .iter()
        .map(|(path, _)| path.as_str())
        .collect::<Vec<_>>();
    if case == "labels" {
        names.push("labels.py");
    }
    for path in fs::read_dir(root)? {
        let entry = path?;
        if !names.contains(&entry.file_name().to_str().unwrap_or(""))
            || !entry.file_type()?.is_file()
        {
            return Ok((false, false));
        }
    }
    for name in names {
        let Ok(body) = fs::read_to_string(root.join(name)) else {
            return Ok((false, false));
        };
        if (name.starts_with("test_") || name == "tasks.json" || name == "plan_tests.py")
            && !initial.iter().any(|(p, text)| p == name && text == &body)
        {
            return Ok((false, false));
        }
        fs::write(copy.path().join(name), body)?;
    }
    let public = tests(copy.path()).await?;
    for (name, _) in initial.iter().filter(|(name, _)| name.starts_with("test_")) {
        fs::remove_file(copy.path().join(name))?;
    }
    fs::write(copy.path().join("test_hidden.py"), hidden(case))?;
    Ok((public, tests(copy.path()).await?))
}

pub async fn preflight() -> Result<()> {
    let dir = tempfile::tempdir()?;
    fs::write(
        dir.path().join("test_sandbox.py"),
        r#"import unittest,os
class Test(unittest.TestCase):
    def test_restrictions(self):
        self.assertNotIn("DEEPSEEK_API_KEY",os.environ)
        self.assertRaises(PermissionError,open,"/etc/passwd")
        self.assertRaises(PermissionError,open,"new","w")
"#,
    )?;
    if !tests(dir.path()).await? {
        return Err("isolated Python runner failed".into());
    }
    Ok(())
}

/// Run against known-bad and known-good inputs before spending provider tokens.
pub async fn check_fixtures(repository: bool) -> Result<()> {
    preflight().await?;
    let tasks = if repository { repo::TASKS } else { TASKS };
    for (case, _) in tasks {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let initial = files(case)?;
        for (name, body) in &initial {
            fs::write(root.join(name), body)?;
        }
        if verify(root, case, &initial).await? != (false, false) || tests(root).await? {
            return Err(format!("{case}: broken fixture passed").into());
        }
        match case {
            "ranges" => fs::write(
                root.join("calendar_math.py"),
                "def busy_minutes(intervals):\n    return len({x for a,b in intervals for x in range(a,b)})\n",
            )?,
            "labels" => {
                fs::write(
                    root.join("labels.py"),
                    "def tags(text):\n    return list(dict.fromkeys(s.strip().casefold() for s in text.split(',') if s.strip()))\n",
                )?;
                fs::write(
                    root.join("catalog.py"),
                    "from labels import tags\ndef item(name,labels):\n    return dict(name=name,tags=tags(labels))\n",
                )?;
            }
            "billing" => {
                fs::write(
                    root.join("pricing.py"),
                    "from decimal import Decimal,ROUND_HALF_UP\ndef line_amount(price,quantity):\n    return (Decimal(price)*quantity).quantize(Decimal('0.01'),rounding=ROUND_HALF_UP)\n",
                )?;
                fs::write(
                    root.join("invoice.py"),
                    "from pricing import Decimal,line_amount\ndef total(items):\n    return sum((line_amount(*row) for row in items),Decimal('0.00'))\ndef render(items):\n    return '$'+str(total(items))\n",
                )?;
            }
            _ => repo::reference(root, case)?,
        }
        if verify(root, case, &initial).await? != (true, true) {
            return Err(format!("{case}: reference solution failed").into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::tested_after_edits;
    use serde_json::json;

    #[test]
    fn only_count_tests_after_the_last_write() {
        let pass = json!({"name":"bash","execution":{"tests_passed":true}});
        let write = json!({"name":"file_edit"});
        assert!(!tested_after_edits(&[pass.clone(), write.clone()]));
        assert!(tested_after_edits(&[write, pass]));
        let mut nested = json!({"name":"run_code","execution":{
            "effects":[{"tool":"bash","exitCode":0}],"apply":{"verified":1}
        }});
        assert!(tested_after_edits(&[nested.clone()]));
        nested["execution"]["apply"]["preceding_effects"] = json!(1);
        assert!(!tested_after_edits(&[nested]));
    }
}
