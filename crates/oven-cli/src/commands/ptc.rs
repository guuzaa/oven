use clap::ValueEnum;
use oven_app::{
    PtcIsolation,
    ptc::{self, Isolation},
};
use std::{
    io::{self, IsTerminal, Write},
    process::ExitCode,
};

const CONFIRM: &str = "ENABLE PTC PROCESS";

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum Choice {
    /// Show the user preference and local isolation capability
    Status,
    /// Reset to the default and revoke Windows process compatibility
    Auto,
    /// Require operating-system isolation
    Required,
    /// Permit Windows process compatibility after a separate confirmation
    Process,
}

fn preference(
    choice: Choice,
    interactive: bool,
    ask: impl FnOnce() -> io::Result<String>,
) -> io::Result<Option<Isolation>> {
    if matches!(choice, Choice::Status) {
        return Ok(None);
    }
    if !interactive {
        return Err(io::Error::other(
            "PTC settings require a local interactive terminal",
        ));
    }
    Ok(Some(match choice {
        Choice::Auto => Isolation::Auto,
        Choice::Required => Isolation::Required,
        Choice::Process if ask()?.trim_end() == CONFIRM => Isolation::Process,
        Choice::Process => return Err(io::Error::other("PTC preference unchanged")),
        Choice::Status => unreachable!(),
    }))
}

fn confirm() -> io::Result<String> {
    println!(
        "On Windows, process compatibility runs model-generated JavaScript in a separate QuickJS process without operating-system isolation."
    );
    println!(
        "A QuickJS vulnerability could expose files, credentials or the network with your user privileges."
    );
    println!(
        "Native, Full Access and MXC settings do not grant this permission. System isolation remains mandatory where supported."
    );
    print!(
        "Type {CONFIRM} to authorize this for all projects on your account. Press Enter to cancel. "
    );
    io::stdout().flush()?;
    let mut input = String::new();
    io::stdin().read_line(&mut input)?;
    Ok(input)
}

fn apply(choice: Choice) -> io::Result<()> {
    let interactive = io::stdin().is_terminal() && io::stdout().is_terminal();
    if !matches!(choice, Choice::Status) {
        let current = ptc::Preference::read()?;
        if let Some(pref) = preference(choice, interactive, confirm)? {
            current.apply(pref)?;
            println!("Saved. Reopen the project to rebuild its tool list.");
        }
    }
    println!("PTC preference = {}", ptc::configured()?.as_str());
    println!(
        "{}",
        match ptc::isolation() {
            Some(PtcIsolation::System) => "Local PTC uses operating-system isolation.",
            Some(PtcIsolation::Process) =>
                "Local PTC uses process compatibility without operating-system isolation. Run `oven ptc required` to revoke it.",
            None if cfg!(windows) =>
                "Local PTC is off. Run `oven ptc process` to review Windows process compatibility.",
            None => "Operating-system isolation is unavailable. Local PTC is off.",
        }
    );
    println!("The running session also requires the PTC mode and compatible read tools.");
    Ok(())
}

pub(super) fn run(choice: Choice) -> ExitCode {
    match apply(choice) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_requires_its_own_terminal_confirmation() {
        assert!(preference(Choice::Process, false, || panic!()).is_err());
        for input in ["", "yes", "Native", "Full Access", "process"] {
            assert!(preference(Choice::Process, true, || Ok(input.into())).is_err());
        }
        assert_eq!(
            preference(Choice::Process, true, || Ok(format!("{CONFIRM}\r\n"))).unwrap(),
            Some(Isolation::Process)
        );
        assert_eq!(
            preference(Choice::Required, true, || panic!()).unwrap(),
            Some(Isolation::Required)
        );
        assert_eq!(
            preference(Choice::Auto, true, || panic!()).unwrap(),
            Some(Isolation::Auto)
        );
        assert_eq!(
            preference(Choice::Status, false, || panic!()).unwrap(),
            None
        );
    }
}
