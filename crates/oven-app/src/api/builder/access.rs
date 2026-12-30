use crate::{
    config::{AppConfig, PermissionConfig, PermissionInputs, SandboxPolicy, StartupProfile},
    trust::{Environment, Project, checked_root},
};
use oven_agent::ProjectGuard;
use oven_proto::{ApprovalMode, PermissionProfile, PermissionSettings};
use std::path::Path;

pub(super) struct Access {
    pub guard: ProjectGuard,
    saved: Result<Option<Environment>, ()>,
    requested: Option<Environment>,
    pub inputs: Option<PermissionInputs>,
}

impl Access {
    pub fn capture(root: &Path, requested: Option<Environment>) -> Self {
        let decision = Project::open(root).and_then(|project| {
            let grant = project.grant()?;
            Ok((grant.decision()?, grant))
        });
        let (saved, guard) = match decision {
            Ok((saved, grant)) => (
                Ok(saved),
                ProjectGuard::new(move || grant.decision().is_ok_and(|now| now == saved)),
            ),
            // Startup may create a missing home. A real choice or revocation
            // invalidates temporary read-only access, an empty store does not.
            Err(_) => {
                let path = root.to_owned();
                let directory = checked_root(root).ok();
                let guard = ProjectGuard::new(move || {
                    directory.as_ref().is_some_and(|dir| dir.still_at(&path))
                        && !Project::open(&path).as_ref().is_ok_and(Project::has_record)
                });
                (Err(()), guard)
            }
        };
        Self {
            guard,
            saved,
            requested,
            inputs: None,
        }
    }

    pub fn description(&self, config: &AppConfig) -> String {
        let saved = match self.saved {
            Ok(Some(env)) => name(env),
            Ok(None) => "none",
            Err(()) => "unavailable (Read Only required)",
        };
        let request = self.requested.map_or("no interactive grant", name);
        let sources = match self.inputs {
            Some(inputs) => format!(
                "User {} · Project {}",
                policy(inputs.user),
                policy(inputs.project)
            ),
            None => format!("Supplied settings {}", policy(config.permissions)),
        };
        format!("Saved directory choice {saved} · Requested {request}\n{sources}")
    }

    fn ceiling(&self) -> Environment {
        match self.saved {
            Ok(saved) => ceiling(saved, self.requested),
            Err(()) => Environment::ReadOnly,
        }
    }

    pub fn settings(&self, config: &AppConfig) -> PermissionSettings {
        let mut settings = config.startup_permissions();
        let ceiling = self.ceiling();
        if ceiling == Environment::ReadOnly {
            settings.profile = PermissionProfile::ReadOnly;
        } else if ceiling == Environment::Limited && settings.profile != PermissionProfile::ReadOnly
        {
            // Selecting Limited consents only to being asked. Neither a stale
            // client, a background run nor a project file can opt in.
            let policy = config.permissions.unwrap_or_default();
            let review = self.saved == Ok(Some(Environment::Limited))
                && self.requested == Some(Environment::Limited)
                && policy.permits_limited_review();
            settings.profile = if review {
                PermissionProfile::Limited
            } else {
                PermissionProfile::FilesOnly
            };
        } else if ceiling == Environment::Native
            && settings.profile != PermissionProfile::ReadOnly
            && config.permissions.unwrap_or_default().permits_native()
        {
            settings.profile = PermissionProfile::Native;
        }
        settings
    }
}

fn name(env: Environment) -> &'static str {
    match env {
        Environment::Native => "Native",
        Environment::Sandbox => "Sandbox",
        Environment::Limited => "Limited",
        Environment::ReadOnly => "Read Only",
    }
}

fn policy(config: Option<PermissionConfig>) -> String {
    let config = config.unwrap_or_default();
    let mut entries = Vec::new();
    if let Some(profile) = config.profile {
        entries.push(match profile {
            StartupProfile::ReadOnly => "profile=read_only",
            StartupProfile::Workspace => "profile=workspace",
        });
    }
    if let Some(sandbox) = config.sandbox {
        entries.push(match sandbox {
            SandboxPolicy::On => "sandbox=on",
            SandboxPolicy::Off => "sandbox=off",
        });
    }
    if let Some(approval) = config.approval {
        entries.push(match approval {
            ApprovalMode::OnRequest => "approval=on-request",
            ApprovalMode::Never => "approval=never",
        });
    }
    if let Some(allowed) = config.allow_host_exception {
        entries.push(if allowed {
            "allow_host_exception=true"
        } else {
            "allow_host_exception=false"
        });
    }
    if entries.is_empty() {
        "no environment or approval override".to_owned()
    } else {
        entries.join(", ")
    }
}

fn ceiling(saved: Option<Environment>, requested: Option<Environment>) -> Environment {
    use Environment::{Limited, Native, ReadOnly, Sandbox};
    match (saved, requested) {
        (Some(ReadOnly), _) | (_, Some(ReadOnly)) => ReadOnly,
        (Some(Limited), _) | (_, Some(Limited)) => Limited,
        (Some(Native), Some(Native)) => Native,
        _ => Sandbox,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Environment::{Native, ReadOnly, Sandbox};

    #[tokio::test]
    async fn permission_report_keeps_saved_choice_and_config_caps_separate() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user.toml");
        let project = dir.path().join("project.toml");
        std::fs::write(&user, "[permissions]\nsandbox='off'\napproval='on_request'").unwrap();
        std::fs::write(&project, "[permissions]\nsandbox='on'\napproval='never'").unwrap();
        let (cfg, inputs) = AppConfig::load_with_inputs(Some(&user), Some(&project))
            .await
            .unwrap();
        let mut access = Access {
            guard: ProjectGuard::default(),
            saved: Ok(Some(Native)),
            requested: Some(Native),
            inputs: Some(inputs),
        };
        assert_eq!(access.settings(&cfg).profile, PermissionProfile::Workspace);
        let report = access.description(&cfg);
        assert!(report.contains("Saved directory choice Native · Requested Native"));
        assert!(report.contains(
            "User sandbox=off, approval=on-request · Project sandbox=on, approval=never"
        ));

        let (cfg, inputs) = AppConfig::load_with_inputs(None, None).await.unwrap();
        access.inputs = Some(inputs);
        access.saved = Ok(Some(ReadOnly));
        access.requested = None;
        assert_eq!(access.settings(&cfg).profile, PermissionProfile::ReadOnly);
        assert!(
            access
                .description(&cfg)
                .contains("Saved directory choice Read Only · Requested no interactive grant")
        );
        access.saved = Err(());
        assert!(
            access
                .description(&cfg)
                .contains("unavailable (Read Only required)")
        );
    }

    #[test]
    fn read_only_is_a_ceiling_and_native_requires_both_decisions() {
        for request in [None, Some(Sandbox), Some(ReadOnly), Some(Native)] {
            assert_eq!(ceiling(Some(ReadOnly), request), ReadOnly);
            assert_eq!(ceiling(request, Some(ReadOnly)), ReadOnly);
        }
        for saved in [None, Some(Sandbox), Some(Native)] {
            assert_eq!(ceiling(saved, None), Sandbox);
            assert_eq!(ceiling(saved, Some(Sandbox)), Sandbox);
        }
        assert_eq!(ceiling(None, Some(Native)), Sandbox);
        assert_eq!(ceiling(Some(Sandbox), Some(Native)), Sandbox);
        assert_eq!(ceiling(Some(Native), Some(Native)), Native);
    }

    #[test]
    fn limited_survives_noninteractive_runs_and_cannot_override_read_only() {
        use Environment::Limited;
        for other in [None, Some(Sandbox), Some(Native), Some(Limited)] {
            assert_eq!(ceiling(Some(Limited), other), Limited);
            assert_eq!(ceiling(other, Some(Limited)), Limited);
        }
        assert_eq!(ceiling(Some(Limited), Some(ReadOnly)), ReadOnly);
        assert_eq!(ceiling(Some(ReadOnly), Some(Limited)), ReadOnly);
        let mut access = Access {
            guard: ProjectGuard::default(),
            saved: Ok(Some(Limited)),
            requested: None,
            inputs: None,
        };
        let cfg = toml::from_str("[permissions]\nsandbox='off'").unwrap();
        assert_eq!(access.settings(&cfg).profile, PermissionProfile::FilesOnly);
        access.requested = Some(Limited);
        assert_eq!(access.settings(&cfg).profile, PermissionProfile::Limited);
        for policy in [
            "sandbox='on'",
            "allow_host_exception=false",
            "approval='never'",
        ] {
            let cfg = toml::from_str(&format!("[permissions]\n{policy}")).unwrap();
            assert_eq!(access.settings(&cfg).profile, PermissionProfile::FilesOnly);
        }
        let cfg = toml::from_str("[permissions]\nprofile='read_only'").unwrap();
        assert_eq!(access.settings(&cfg).profile, PermissionProfile::ReadOnly);
    }

    #[test]
    fn configuration_can_only_lower_the_project_ceiling() {
        for (policy, expected) in [
            ("profile='workspace'", PermissionProfile::Native),
            ("sandbox='off'", PermissionProfile::Native),
            ("sandbox='on'", PermissionProfile::Workspace),
            (
                "profile='read_only'\nsandbox='off'",
                PermissionProfile::ReadOnly,
            ),
        ] {
            let cfg = toml::from_str(&format!("[permissions]\n{policy}")).unwrap();
            let mut access = Access {
                guard: ProjectGuard::default(),
                saved: Ok(Some(Native)),
                requested: Some(Native),
                inputs: None,
            };
            assert_eq!(access.settings(&cfg).profile, expected);
            access.requested = Some(Sandbox);
            assert!(access.settings(&cfg).restricted());
        }
    }
}
