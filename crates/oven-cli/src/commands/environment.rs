use std::{io, path::Path, process::ExitCode};

use clap::ValueEnum;
use oven_app::{
    AppError,
    trust::{self, Environment, Project},
};
use oven_host::GuardedRoot;

use super::prompt::{Prompter, Stdin};

const CHOOSE: &str = "Choose project environment (1/2/3, Enter cancels)";
const CONFIRM: &str = "Type trust to allow Native for this directory";
const TTY: &str = "changing the project environment requires an interactive terminal";

#[derive(Clone, Debug, ValueEnum)]
pub(crate) enum Action {
    Show,
    Set,
    Forget,
}

fn name(value: Option<Environment>) -> &'static str {
    match value {
        Some(Environment::Native) => "Native",
        Some(Environment::Sandbox) => "Sandbox",
        Some(Environment::ReadOnly) => "Read Only",
        None => "none",
    }
}

fn choose(prompt: &mut dyn Prompter) -> Result<Option<Environment>, AppError> {
    if !prompt.interactive() {
        return Err(AppError::Runtime(TTY.into()));
    }
    prompt.say("1  Sandbox    Run commands in isolation with restricted files and network.");
    prompt.say("2  Read Only  Prevent model writes, commands and network tools.");
    prompt.say("3  Native     Trust project integrations and run commands as your OS user.");
    prompt.say("Native commands can access your files, credentials, network and Oven settings.");
    prompt.say("There is no OS isolation from other processes running as the same user.");
    loop {
        match prompt.text(CHOOSE, None)?.as_deref() {
            Some("1") => return Ok(Some(Environment::Sandbox)),
            Some("2") => return Ok(Some(Environment::ReadOnly)),
            Some("3") => {
                let accepted = prompt.text(CONFIRM, None)?.as_deref() == Some("trust");
                return Ok(accepted.then_some(Environment::Native));
            }
            Some("") | None => return Ok(None),
            _ => prompt.say("Enter 1, 2 or 3, or press Enter to cancel."),
        }
    }
}

fn failed(error: io::Error) -> AppError {
    AppError::Runtime(format!(
        "cannot verify or save the project environment: {error}"
    ))
}

pub(crate) enum Opening {
    Saved(Project),
    Temporary(GuardedRoot),
}

impl Opening {
    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Saved(project) => project.path(),
            Self::Temporary(root) => root.path(),
        }
    }

    pub(crate) fn environment(&self, requested: &Path) -> Result<Environment, AppError> {
        let choice = match self {
            Self::Saved(project) => project.decision().map_err(failed)?,
            Self::Temporary(root) => root.still_at(requested).then_some(Environment::ReadOnly),
        };
        choice.ok_or_else(|| AppError::Runtime("project changed; open the project again".into()))
    }
}

pub(crate) fn enter(root: &Path) -> Result<Option<Opening>, AppError> {
    let mut prompt = Stdin::new();
    let project = match Project::open(root) {
        Ok(project) => project,
        Err(error) => return temporary(root, failed(error), &mut prompt),
    };
    if project.decision().map_err(failed)?.is_none() {
        match change(&project, &mut prompt) {
            Ok(true) => {}
            Ok(false) => return Ok(None),
            Err(error) => return temporary(root, error, &mut prompt),
        }
    }
    Ok(Some(Opening::Saved(project)))
}

fn temporary(
    root: &Path,
    reason: AppError,
    prompt: &mut dyn Prompter,
) -> Result<Option<Opening>, AppError> {
    let guard = trust::checked_root(root).map_err(failed)?;
    prompt.say(&format!("Warning: {reason}"));
    prompt.say(&format!(
        "Project directory: {}",
        trust::display_root(&guard)
    ));
    Ok(prompt
        .confirm("Open Read Only this time without saving a choice?", false)
        .then_some(Opening::Temporary(guard)))
}

fn change(project: &Project, prompt: &mut dyn Prompter) -> Result<bool, AppError> {
    prompt.say(&format!("Project directory: {}", project.display_path()));
    let Some(value) = choose(prompt)? else {
        prompt.say("Cancelled. No project choice saved.");
        return Ok(false);
    };
    project.remember(value).map_err(failed)?;
    prompt.say(&format!(
        "Saved {} for this directory. Use oven environment set to change it.",
        name(Some(value))
    ));
    prompt.say("Policy may limit this choice. Check /permissions in the session.");
    Ok(true)
}

pub(crate) fn run(root: &Path, action: Action) -> ExitCode {
    match manage(root, action, &mut Stdin::new()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

fn manage(root: &Path, action: Action, prompt: &mut dyn Prompter) -> Result<(), AppError> {
    if !matches!(action, Action::Show) && !prompt.interactive() {
        return Err(AppError::Runtime(TTY.into()));
    }
    let project = Project::open(root).map_err(failed)?;
    let current = project.decision().map_err(failed)?;
    prompt.say(&format!("Saved choice: {}", name(current)));
    if matches!(action, Action::Set) {
        if change(&project, prompt)? {
            prompt.say("Reopen the project to start a session with this choice.");
        }
    } else {
        prompt.say(&format!("Project directory: {}", project.display_path()));
        if matches!(action, Action::Forget) && current.is_some() {
            if prompt.confirm("Forget the choice for this directory?", false) {
                project.forget().map_err(failed)?;
                prompt.say("Choice removed. Oven will ask again when you reopen the project.");
            }
        } else {
            prompt
                .say("Use oven environment set or oven environment forget to change this choice.");
            prompt.say("Check /permissions in the session for active permissions.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Environment, choose};
    use crate::commands::prompt::scripted::Scripted;

    #[test]
    fn native_requires_an_explicit_second_answer() {
        for values in [vec![""], vec!["3", ""], vec!["3", "y"], vec!["3", "yes"]] {
            assert_eq!(choose(&mut Scripted::new().texts(values)).unwrap(), None);
        }
        assert!(choose(&mut Scripted::silent()).is_err());
        let mut prompt = Scripted::new().texts(["3", "trust"]);
        assert_eq!(choose(&mut prompt).unwrap(), Some(Environment::Native));
        let notice = prompt.said.join(" ");
        for word in [
            "integrations",
            "files",
            "credentials",
            "network",
            "same user",
        ] {
            assert!(notice.contains(word));
        }
    }

    #[test]
    fn invalid_input_never_selects_an_environment() {
        for (key, value) in [("1", Environment::Sandbox), ("2", Environment::ReadOnly)] {
            let mut prompt = Scripted::new().texts(["yes", "4", key]);
            assert_eq!(choose(&mut prompt).unwrap(), Some(value));
            assert!(prompt.texts.is_empty());
        }
    }
}
