use crate::{cargo, command, execute};
use clap::ValueEnum;
use std::{env, io};

const DESKTOP_PACKAGES: &[&str] = &[
    "-p",
    "oven-desktop",
    "-p",
    "oven-editor",
    "-p",
    "oven-ui",
    "-p",
    "oven-icons",
];

const HOST_CHECKS: &[Check] = &[
    Check::Quick,
    Check::Editor,
    Check::Clippy,
    Check::Tui,
    #[cfg(windows)]
    Check::DesktopClippy,
    Check::Desktop,
    Check::Bench,
];

#[derive(Clone, Debug, PartialEq, ValueEnum)]
pub enum Check {
    /// Check workspace formatting and test xtask.
    Quick,
    /// Run standalone editor tests.
    Editor,
    /// Lint the default workspace members.
    Clippy,
    /// Build, smoke-test and test the CLI, TUI and JavaScript fixtures.
    Tui,
    /// Test Desktop, editor, UI and icons.
    Desktop,
    /// Lint Desktop and its tests with warnings denied (Windows CI).
    DesktopClippy,
    /// Compile the render benchmark without launching it.
    Bench,
    /// Launch the packaged app on macOS or a disposable Windows runner.
    Package,
}

pub fn run(checks: &[Check]) -> io::Result<()> {
    let checks = if checks.is_empty() {
        HOST_CHECKS
    } else {
        checks
    };
    for check in checks {
        check.run()?;
    }
    Ok(())
}

impl Check {
    fn run(&self) -> io::Result<()> {
        match self {
            Self::Quick => {
                execute(cargo("fmt").args(["--all", "--check"]))?;
                execute(cargo("test").args(["-p", "xtask"]))
            }
            Self::Editor => execute(cargo("test").args(["-p", "oven-editor"])),
            Self::Clippy => execute(cargo("clippy").arg("--all-targets")),
            Self::Tui => tui(),
            Self::Desktop => execute(cargo("test").args(DESKTOP_PACKAGES)),
            Self::DesktopClippy => execute(cargo("clippy").args(DESKTOP_PACKAGES).args([
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ])),
            Self::Bench => {
                execute(cargo("test").args(["-p", "oven-desktop", "--bench", "render", "--no-run"]))
            }
            Self::Package => {
                if !cfg!(any(target_os = "macos", windows)) {
                    return Err(io::Error::other(
                        "the package check requires macOS or Windows",
                    ));
                }
                execute(cargo("build").args(["--release", "-p", "oven-cli"]))?;
                execute(
                    cargo("test")
                        .args(["--release", "-p", "oven-desktop", "--test", "window"])
                        .args(["--", "--ignored", "packaged_window"]),
                )
            }
        }
    }
}

fn tui() -> io::Result<()> {
    execute(&mut cargo("build"))?;

    // The cargo xtask alias and the default workspace build share Cargo's
    // debug directory, including when CARGO_TARGET_DIR is set.
    let mut debug = env::current_exe()?;
    debug.pop();
    let oven = debug.join(if cfg!(windows) { "oven.exe" } else { "oven" });
    execute(command(&oven).arg("-h"))?;
    execute(command(&oven).arg("-V"))?;
    let python = if cfg!(windows) { "python" } else { "python3" };
    execute(
        command(python)
            .arg("crates/desktop/app/package/package_check.py")
            .arg(debug),
    )?;
    execute(
        cargo("run")
            .args(["-p", "oven-js", "--example", "js_test", "--"])
            .args([
                "examples/js-tests/commands.json",
                "examples/js-tests/tools.json",
                "examples/js-tests/review.json",
            ]),
    )?;
    execute(&mut cargo("test"))
}

#[cfg(test)]
mod tests {
    use super::{Check, HOST_CHECKS};
    use crate::Task;
    use clap::Parser;

    #[test]
    fn host_checks_keep_packaging_opt_in_and_match_platform_lints() {
        assert!(!HOST_CHECKS.contains(&Check::Package));
        assert_eq!(HOST_CHECKS.contains(&Check::DesktopClippy), cfg!(windows));
        assert!(HOST_CHECKS.contains(&Check::Tui));
        assert!(HOST_CHECKS.contains(&Check::Desktop));
    }

    #[test]
    fn selected_checks_preserve_order() {
        let Task::Ci { checks } = Task::parse_from(["xtask", "ci", "desktop", "bench"]) else {
            panic!("expected ci");
        };
        assert_eq!(checks, [Check::Desktop, Check::Bench]);
        assert!(Task::try_parse_from(["xtask", "ci", "unknown"]).is_err());
    }
}
