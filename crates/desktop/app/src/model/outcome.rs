//! Project execution evidence once, when matching the tool result to its call.
//! Never infer successful writes or shell commands from assistant prose.
use oven_llm::ToolUse;
use std::{path::PathBuf, sync::Arc};

pub type Edits = Arc<[(String, String)]>;

#[derive(Debug)]
pub enum Outcome {
    Edit {
        added: usize,
        removed: usize,
        undo: Option<Edits>,
    },
    Commits(Vec<String>),
    Tests {
        passed: usize,
        failed: usize,
        skipped: usize,
        error: bool,
    },
    Findings(Vec<Finding>),
}

#[derive(Debug)]
pub struct Finding {
    pub severity: &'static str,
    pub path: PathBuf,
    pub line: usize,
}

fn git_rows(command: &str, output: &str) -> Vec<String> {
    let mut full = None;
    output
        .lines()
        .filter_map(|line| {
            if let Some(hash) = line
                .strip_prefix("commit ")
                .and_then(|s| s.split_whitespace().next())
            {
                full = Some(hash);
                return None;
            }
            let (hash, subject) = if command == "commit" {
                let (head, subject) = line.strip_prefix('[')?.split_once("] ")?;
                (head.split_whitespace().last()?, subject)
            } else if let Some(subject) = line.strip_prefix("    ") {
                (full.take()?, subject)
            } else {
                line.split_once(' ')?
            };
            if !(7..=64).contains(&hash.len()) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let hash = if hash.len() > 12 { &hash[..8] } else { hash };
            Some(format!(
                "{hash}  {}",
                subject.chars().take(180).collect::<String>()
            ))
        })
        .take(8)
        .collect()
}

impl Outcome {
    pub fn bytes(&self) -> usize {
        match self {
            Self::Edit {
                undo: Some(edits), ..
            } => edits
                .iter()
                .map(|(a, b)| a.len() + b.len() + std::mem::size_of::<(String, String)>())
                .sum(),
            Self::Commits(rows) => rows.iter().map(String::len).sum(),
            Self::Findings(rows) => rows.iter().map(|r| r.path.as_os_str().len()).sum(),
            _ => 0,
        }
    }

    pub fn edit(call: &ToolUse, added: usize, removed: usize) -> Self {
        let undo = call.input()["edit"]
            .as_array()
            .filter(|e| call.name() == "file_edit" && !e.is_empty() && e.len() <= 128)
            .and_then(|edits| {
                let mut budget = 256 * 1024usize;
                edits
                    .iter()
                    .map(|e| {
                        let before = e["old_string"].as_str()?;
                        let after = e["new_string"].as_str()?;
                        budget = budget.checked_sub(before.len() + after.len())?;
                        (!after.is_empty()).then(|| (before.to_owned(), after.to_owned()))
                    })
                    .collect::<Option<Edits>>()
            });
        Self::Edit {
            added,
            removed,
            undo,
        }
    }

    pub fn shell(command: &str, output: &str, failed: bool) -> Option<Self> {
        let mut args = command.split_whitespace();
        let program = args.next()?.rsplit('/').next()?;
        let action = args.next();
        if program == "git" && matches!(action, Some("commit" | "log" | "show")) {
            if failed || output.contains("[exit code:") {
                return None;
            }
            let rows = git_rows(action?, output);
            return (!rows.is_empty()).then_some(Self::Commits(rows));
        }
        let rust = program == "cargo" && action == Some("test");
        let python = program == "pytest"
            || matches!(program, "python" | "python3")
                && action == Some("-m")
                && args.next() == Some("pytest");
        if !rust && !python {
            return None;
        }
        let (mut passed, mut failures, mut skipped) = (0usize, 0usize, 0usize);
        let mut seen = false;
        let mut suites = 0usize;
        for line in output.lines() {
            let counts = if rust {
                // Isolated tests can run libtest again in child processes.
                // Their parent already includes them in its own summary.
                if let Some((count, "test" | "tests")) = line
                    .strip_prefix("running ")
                    .and_then(|s| s.split_once(' '))
                    && count.parse::<usize>().is_ok()
                {
                    suites += 1;
                    continue;
                }
                let Some(body) = line
                    .strip_prefix("test result: ok. ")
                    .or_else(|| line.strip_prefix("test result: FAILED. "))
                else {
                    continue;
                };
                suites = suites.saturating_sub(1);
                if suites > 0 {
                    continue;
                }
                body
            } else {
                let Some((body, _)) = line.trim_matches(['=', ' ']).rsplit_once(" in ") else {
                    continue;
                };
                body
            };
            for pair in counts.split([';', ',']) {
                let Some((n, kind)) = pair.trim().split_once(' ') else {
                    continue;
                };
                let Ok(n) = n.parse::<usize>() else { continue };
                let target = match kind {
                    "passed" => &mut passed,
                    "failed" | "error" | "errors" => &mut failures,
                    "ignored" | "skipped" => &mut skipped,
                    _ => continue,
                };
                *target = target.checked_add(n)?;
                seen = true;
            }
        }
        seen.then_some(Self::Tests {
            passed,
            failed: failures,
            skipped,
            error: failed || output.contains("[exit code:") || failures > 0,
        })
    }

    pub fn review(text: &str) -> Option<Self> {
        if !text.contains("[P") {
            return None;
        }
        let mut fenced = false;
        let rows = text
            .lines()
            .filter_map(|line| {
                let line = line.trim_start();
                if line.starts_with("```") || line.starts_with("~~~") {
                    fenced = !fenced;
                    return None;
                }
                if fenced {
                    return None;
                }
                let line = line.trim_start_matches(['-', ' ', '*', '#']);
                let severity = ["[P0]", "[P1]", "[P2]", "[P3]"]
                    .into_iter()
                    .find(|p| line.starts_with(p))?;
                line.split_whitespace().find_map(|token| {
                    let token = token.trim_matches(['`', '*', '(', ')', '[', ']', ',', '，', '。']);
                    let token = token.split_once("](").map_or(token, |(_, path)| path);
                    let (name, loc) = token.rsplit_once(':').or_else(|| token.rsplit_once("#L"))?;
                    let line = loc.split('-').next()?.parse().ok()?;
                    let path = PathBuf::from(name);
                    if path
                        .components()
                        .any(|c| matches!(c, std::path::Component::ParentDir))
                        || name.contains("://")
                    {
                        return None;
                    }
                    (line > 0 && path.extension().is_some()).then_some(Finding {
                        severity,
                        path,
                        line,
                    })
                })
            })
            .take(32)
            .collect::<Vec<_>>();
        (!rows.is_empty()).then_some(Self::Findings(rows))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn git_results_are_limited_to_recognized_commands_and_hashes() {
        let output = "[main 1af2be8] Fix rendering\n 1 file changed";
        assert!(
            matches!(Outcome::shell("git commit -m fix", output, false),Some(Outcome::Commits(v)) if v == ["1af2be8  Fix rendering"])
        );
        assert_eq!(
            git_rows(
                "show",
                "commit abc12345ef001122\nAuthor: Example\n\n    Update examples"
            ),
            ["abc12345  Update examples"]
        );
        assert!(Outcome::shell("echo git commit", output, false).is_none());
        assert!(Outcome::shell("git commit", output, true).is_none());
        assert!(Outcome::shell("git log --oneline", "not-a-hash summary", false).is_none());
        assert!(
            matches!(Outcome::shell("git log -2 --oneline", "cafef00 first\n1234567 second", false), Some(Outcome::Commits(rows)) if rows.len() == 2)
        );
    }

    #[test]
    fn cargo_counts_isolated_tests_once_across_parallel_children_and_suites() {
        let output = "running 2 tests
running 1 test
running 1 test
test result: ok. 1 passed; 0 failed; 0 ignored; 1 filtered out
test result: ok. 1 passed; 0 failed; 0 ignored; 1 filtered out
test result: ok. 2 passed; 0 failed; 0 ignored; 0 filtered out
running 1 test
test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 filtered out";
        assert!(matches!(
            Outcome::shell("cargo test", output, false),
            Some(Outcome::Tests {
                passed: 2,
                failed: 1,
                skipped: 0,
                error: true
            })
        ));
    }

    #[test]
    fn combines_test_suites_without_counting_filtered_tests() {
        let output = "test result: ok. 2 passed; 0 failed; 1 ignored; 2 filtered out\ntest result: FAILED. 3 passed; 1 failed; 0 ignored; 0 filtered out\n[exit code: 101]";
        assert!(matches!(
            Outcome::shell("cargo test --workspace", output, false),
            Some(Outcome::Tests {
                passed: 5,
                failed: 1,
                skipped: 1,
                error: true
            })
        ));
        assert!(matches!(
            Outcome::shell("pytest -q", "==== 5 passed, 1 skipped in 0.42s ====", false),
            Some(Outcome::Tests {
                passed: 5,
                failed: 0,
                skipped: 1,
                error: false
            })
        ));
        assert!(Outcome::shell("cargo test", "compile error", true).is_none());
    }

    #[test]
    fn review_requires_an_explicit_priority_and_location_outside_code() {
        let text = "- **[P1]** fix `src/one.rs:15`\n[P3] [two](src/two.rs#L8)\n[P0] ../escape.rs:9\n[P2] no file\n```\n[P2] a.rs:1\n```";
        let Some(Outcome::Findings(rows)) = Outcome::review(text) else {
            panic!()
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].line, 15);
        assert_eq!(rows[1].path, PathBuf::from("src/two.rs"));
    }
}
