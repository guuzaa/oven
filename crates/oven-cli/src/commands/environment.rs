use std::{io, path::Path, process::ExitCode};

use clap::ValueEnum;
use oven_app::{
    AppError, SandboxStatus,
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
        Some(Environment::Limited) => "Limited",
        Some(Environment::ReadOnly) => "Read Only",
        None => "none",
    }
}

fn choose(
    prompt: &mut dyn Prompter,
    sandbox: SandboxStatus,
) -> Result<Option<Environment>, AppError> {
    if !prompt.interactive() {
        return Err(AppError::Runtime(TTY.into()));
    }
    let limited = if sandbox.unavailable() {
        prompt.say(if sandbox == SandboxStatus::Unsupported {
            "This system does not support the command sandbox. Only choose Native for a trusted project."
        } else {
            "The command sandbox check failed. You can still edit workspace files."
        });
        prompt.say("1  Limited    Edit project files. Review each host command before it can run.");
        Environment::Limited
    } else {
        prompt.say("1  Sandbox    Run commands in isolation with restricted files and network.");
        Environment::Sandbox
    };
    prompt.say("2  Read Only  Prevent model writes, commands and network tools.");
    prompt.say("3  Native     Trust project integrations and run commands as your OS user.");
    prompt.say("Native commands can access your files, credentials, network and Oven settings.");
    prompt.say("There is no OS isolation from other processes running as the same user.");
    loop {
        match prompt.text(CHOOSE, None)?.as_deref() {
            Some("1") => return Ok(Some(limited)),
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

pub(crate) async fn enter(root: &Path) -> Result<Option<Opening>, AppError> {
    let mut prompt = Stdin::new();
    let project = match Project::open(root) {
        Ok(project) => project,
        Err(error) => return temporary(root, failed(error), &mut prompt),
    };
    if project.decision().map_err(failed)?.is_none() {
        match change(&project, &mut prompt).await {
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

async fn change(project: &Project, prompt: &mut dyn Prompter) -> Result<bool, AppError> {
    prompt.say(&format!("Project directory: {}", project.display_path()));
    // Known unsupported platforms return immediately. Reuse a live owner's
    // probe if available, without stalling the prompt on a slow check.
    let status = tokio::time::timeout(
        std::time::Duration::from_millis(300),
        oven_client::sandbox_status(),
    )
    .await
    .unwrap_or_default();
    let Some(value) = choose(prompt, status)? else {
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

#[tokio::main(flavor = "current_thread")]
pub(crate) async fn run(root: &Path, action: Action) -> ExitCode {
    match manage(root, action, &mut Stdin::new()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn manage(root: &Path, action: Action, prompt: &mut dyn Prompter) -> Result<(), AppError> {
    if !matches!(action, Action::Show) && !prompt.interactive() {
        return Err(AppError::Runtime(TTY.into()));
    }
    let project = Project::open(root).map_err(failed)?;
    let current = project.decision().map_err(failed)?;
    prompt.say(&format!("Saved choice: {}", name(current)));
    if matches!(action, Action::Set) {
        if change(&project, prompt).await? {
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
    use super::{Environment, SandboxStatus, choose};
    use crate::commands::prompt::scripted::Scripted;

    #[test]
    fn native_requires_an_explicit_second_answer() {
        for values in [vec![""], vec!["3", ""], vec!["3", "y"], vec!["3", "yes"]] {
            assert_eq!(
                choose(&mut Scripted::new().texts(values), SandboxStatus::Ready).unwrap(),
                None
            );
        }
        assert!(choose(&mut Scripted::silent(), SandboxStatus::Ready).is_err());
        let mut prompt = Scripted::new().texts(["3", "trust"]);
        assert_eq!(
            choose(&mut prompt, SandboxStatus::Ready).unwrap(),
            Some(Environment::Native)
        );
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
            assert_eq!(
                choose(&mut prompt, SandboxStatus::Ready).unwrap(),
                Some(value)
            );
            assert!(prompt.texts.is_empty());
        }
    }

    #[test]
    fn unavailable_sandbox_never_turns_a_safe_choice_into_native() {
        for status in [SandboxStatus::Unsupported, SandboxStatus::Failed] {
            for (answers, value) in [
                (vec!["1"], Some(Environment::Limited)),
                (vec!["2"], Some(Environment::ReadOnly)),
                (vec!["3", "yes"], None),
                (vec!["3", "trust"], Some(Environment::Native)),
            ] {
                let mut prompt = Scripted::new().texts(answers);
                assert_eq!(choose(&mut prompt, status).unwrap(), value);
                let text = prompt.said.join(" ");
                assert!(text.contains("Limited"));
                assert!(!text.contains("1  Sandbox"));
            }
        }
    }
}
