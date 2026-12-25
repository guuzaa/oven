use crate::{Clients, cargo, execute};
use clap::Args;
use std::{io, process::Command};

#[derive(Args)]
pub struct Options {
    #[command(flatten)]
    clients: Clients,
    /// Build optimized binaries.
    #[arg(short, long)]
    release: bool,
}

impl Options {
    pub fn run(self) -> io::Result<()> {
        execute(&mut self.command())
    }

    fn command(&self) -> Command {
        let mut build = cargo("build");
        if self.release {
            build.arg("--release");
        }
        if !self.clients.tui {
            build.args(["-p", "oven-desktop"]);
        }
        if !self.clients.desktop {
            build.args(["-p", "oven-cli"]);
        }
        build
    }
}

#[cfg(test)]
mod tests {
    use crate::Task;
    use clap::Parser;

    #[test]
    fn build_selects_executable_packages_in_one_invocation() {
        for (args, expected) in [
            ("", "build --locked -p oven-desktop -p oven-cli"),
            ("--desktop -r", "build --locked --release -p oven-desktop"),
            ("--tui", "build --locked -p oven-cli"),
        ] {
            let Task::Build(options) = Task::parse_from(
                ["xtask", "build"]
                    .into_iter()
                    .chain(args.split_whitespace()),
            ) else {
                panic!("expected build");
            };
            assert!(options.command().get_args().eq(expected.split_whitespace()));
        }
        assert!(Task::try_parse_from(["xtask", "build", "--desktop", "--tui"]).is_err());
    }
}
