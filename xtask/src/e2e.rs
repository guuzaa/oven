use clap::Args;
use std::{
    env, io,
    path::Path,
    process::{Command, ExitCode, Stdio},
};

#[derive(Args)]
pub struct Options {
    /// Run only the headless GPUI tests.
    #[arg(long, conflicts_with = "tui")]
    desktop: bool,
    /// Run only the terminal tests.
    #[arg(long)]
    tui: bool,
    /// Case name prefix, e.g. markdown.
    prefix: Option<String>,
}

impl Options {
    pub fn run(self) -> ExitCode {
        let targets = [
            (
                "desktop",
                !self.tui,
                ["-p", "oven-desktop", "--bin", "oven-desktop"],
            ),
            ("tui", !self.desktop, ["-p", "oven-cli", "--test", "e2e"]),
        ];
        let filter = format!("e2e::{}", self.prefix.as_deref().unwrap_or_default());
        let mut result = ExitCode::SUCCESS;
        for (client, selected, args) in targets {
            if !selected {
                continue;
            }
            println!("\n== {client} ==");
            if let Err(error) = run_tests(args, &filter) {
                eprintln!("{client} failed: {error}");
                result = ExitCode::FAILURE;
            }
        }
        result
    }
}

fn run_tests(target: [&str; 4], filter: &str) -> io::Result<()> {
    let output = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join(".."))
        .args(["test", "--locked"])
        .args(target)
        .args([filter, "--", "--color=never"])
        .stderr(Stdio::inherit())
        .output()?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    print!("{stdout}");
    if !output.status.success() {
        return Err(io::Error::other(output.status.to_string()));
    }
    if !passed_tests(&stdout) {
        return Err(io::Error::other(format!("no tests passed for {filter:?}")));
    }
    Ok(())
}

// libtest succeeds on empty filters. Desktop child processes print their
// own summaries before the outer test harness reports the suite result.
fn passed_tests(stdout: &str) -> bool {
    stdout
        .lines()
        .rev()
        .find_map(|line| line.strip_prefix("test result: ok. "))
        .and_then(|counts| counts.split_once(" passed"))
        .and_then(|(passed, _)| passed.parse::<usize>().ok())
        .is_some_and(|passed| passed > 0)
}

#[cfg(test)]
mod tests {
    use super::passed_tests;
    use crate::Task;
    use clap::Parser;

    #[test]
    fn client_filters_are_optional_and_mutually_exclusive() {
        assert!(Task::try_parse_from(["xtask", "e2e"]).is_ok());
        let Task::E2e(options) =
            Task::try_parse_from(["xtask", "e2e", "--desktop", "bold"]).unwrap();
        assert!(options.desktop && !options.tui);
        assert_eq!(options.prefix.as_deref(), Some("bold"));
        assert!(Task::try_parse_from(["xtask", "e2e", "--desktop", "--tui"]).is_err());
    }

    #[test]
    fn only_a_nonempty_outer_suite_passes() {
        let one = "test result: ok. 1 passed; 0 failed; 0 ignored";
        let zero = "test result: ok. 0 passed; 0 failed; 1 ignored";
        assert!(passed_tests(one));
        assert!(!passed_tests(""));
        assert!(!passed_tests(zero));
        assert!(!passed_tests(&format!("{one}\n{zero}\n")));
    }
}
