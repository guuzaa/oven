mod view;

use super::{Desktop, Key, LocalSessionId, OpenRequest, runtime::Access};
use gpui::{Context, KeyDownEvent, Window};
use oven_app::SandboxStatus;
use oven_app::trust::{Environment, Grant, Project, checked_root};
use oven_host::GuardedRoot;
use std::{io, path::Path, rc::Rc};

enum Target {
    Open(OpenRequest),
    Edit {
        id: LocalSessionId,
        epoch: u64,
        from_settings: bool,
    },
    Recovery(LocalSessionId, u64),
}

enum Source {
    Verified(Project),
    Temporary(GuardedRoot, Key),
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Cancel,
    Sandbox,
    Limited,
    ReadOnly,
    Native,
    ConfirmNative,
    Forget,
}

pub(super) struct Review {
    token: Rc<()>,
    target: Target,
    source: Source,
    saved: Option<Environment>,
    sandbox: SandboxStatus,
    confirming: bool,
    focus: Choice,
}

impl Review {
    pub(super) fn over_session(&self) -> bool {
        matches!(
            self.target,
            Target::Edit {
                from_settings: false,
                ..
            }
        )
    }

    fn choices(&self) -> &'static [Choice] {
        use Choice::{Cancel, ConfirmNative, Forget, Limited, Native, ReadOnly, Sandbox};
        match (&self.source, self.confirming, self.saved) {
            (Source::Temporary(..), ..) => &[Cancel, ReadOnly],
            (_, true, _) => &[Cancel, ConfirmNative],
            (_, _, Some(_)) if self.sandbox.unavailable() => {
                &[Cancel, Limited, ReadOnly, Native, Forget]
            }
            _ if self.sandbox.unavailable() => &[Cancel, Limited, ReadOnly, Native],
            (_, _, Some(Environment::Limited)) => {
                &[Cancel, Sandbox, Limited, ReadOnly, Native, Forget]
            }
            (_, _, Some(_)) => &[Cancel, Sandbox, ReadOnly, Native, Forget],
            _ => &[Cancel, Sandbox, ReadOnly, Native],
        }
    }

    pub(super) fn update_sandbox(&mut self, status: SandboxStatus) {
        if self.confirming || self.sandbox == status {
            return;
        }
        self.sandbox = status;
        if !self.choices().contains(&self.focus) {
            self.focus = Choice::Cancel;
        }
        // Ignore a click queued for a choice that was replaced by the probe.
        self.token = Rc::new(());
    }
}

fn inspect(path: &Path) -> io::Result<(Project, Option<Environment>)> {
    let project = Project::open(path)?;
    let saved = project.decision()?;
    Ok((project, saved))
}

fn reason(error: &io::Error) -> Key {
    match error.kind() {
        io::ErrorKind::PermissionDenied => Key::ProjectUnsafe,
        io::ErrorKind::InvalidData => Key::ProjectCorrupt,
        _ => Key::ProjectChanged,
    }
}

enum Inspection {
    Current(Access),
    Saved(Grant),
    Review(Source),
    Invalid,
}

fn restricted(path: &Path, error: &io::Error) -> Inspection {
    match checked_root(path) {
        Ok(root) => Inspection::Review(Source::Temporary(root, reason(error))),
        Err(_) => Inspection::Invalid,
    }
}

fn inspect_open(path: &Path, prior: Option<Access>) -> Inspection {
    if let Some(access @ Access::Saved(_)) = &prior
        && access.environment(path).is_ok()
    {
        return Inspection::Current(access.clone());
    }
    match inspect(path) {
        Ok((project, Some(_))) => match project.grant() {
            Ok(grant) => Inspection::Saved(grant),
            Err(error) => restricted(path, &error),
        },
        Ok((project, None)) => Inspection::Review(Source::Verified(project)),
        Err(error) => {
            if let Some(access @ Access::Temporary(_)) = prior
                && access.environment(path).is_ok()
            {
                return Inspection::Current(access);
            }
            restricted(path, &error)
        }
    }
}

impl Desktop {
    pub(super) fn can_recover_project(&self, id: LocalSessionId, epoch: u64) -> bool {
        let Some(session) = self.sessions.get(&id) else {
            return false;
        };
        let p = &session.frame.levels.permissions;
        self.active == Some(id)
            && p.controller_epoch == epoch
            && p.pending == 0
            && (p.settings.approval != oven_app::ApprovalMode::Never || p.approval_locked)
            && session.needs_sandbox_help()
            && !session.tx.is_closed()
            && !self.in_settings()
            && !self.navigation.loading()
            && session.saved_sandbox()
            && !self.sidebar.project_busy(&session.root, &self.sessions)
    }

    pub(super) fn recover_project(
        &mut self,
        id: LocalSessionId,
        epoch: u64,
        choice: Environment,
        cx: &mut Context<Self>,
    ) {
        if self.project_review.is_some() || !self.can_recover_project(id, epoch) {
            return;
        }
        let session = &self.sessions[&id];
        let Access::Saved(grant) = &session.access else {
            return;
        };
        let project = match grant.review() {
            Ok(project) => project,
            Err(error) => {
                self.error = Some(reason(&error).into());
                cx.notify();
                return;
            }
        };
        match choice {
            Environment::Native if session.frame.levels.permissions.native_allowed => {
                self.show_review(
                    Target::Recovery(id, epoch),
                    Source::Verified(project),
                    Some(Environment::Sandbox),
                    cx,
                );
            }
            Environment::Limited => {
                let result = project.remember(choice).and_then(|_| project.grant());
                self.apply_project_change(id, result, cx);
            }
            _ => {}
        }
    }

    fn apply_project_change(
        &mut self,
        id: LocalSessionId,
        grant: io::Result<Grant>,
        cx: &mut Context<Self>,
    ) {
        match grant {
            Ok(grant) => {
                if let Some(mut request) = self.live_request(id) {
                    request.keep_settings = self.preferences.open;
                    self.open_checked(request, Access::Saved(grant), false, cx);
                }
            }
            Err(error) => self.error = Some(reason(&error).into()),
        }
        cx.notify();
    }

    pub(super) fn dismiss_project_review(&mut self, cx: &mut Context<Self>) {
        if self.project_review.take().is_some() {
            self.request_refocus(cx);
        }
    }

    pub(super) fn review_project(
        &mut self,
        request: OpenRequest,
        prior: Option<Access>,
        cx: &mut Context<Self>,
    ) {
        let path = request.root.clone();
        let token = self.navigation.begin_check(&request);
        let job = self
            .workers
            .rt
            .spawn_blocking(move || inspect_open(&path, prior));
        Self::on_task(job, cx, move |s, result, cx| {
            if s.navigation.finish_check(token) {
                s.open_inspected(request, result.unwrap_or(Inspection::Invalid), cx);
            }
        });
        cx.notify();
    }

    fn open_inspected(&mut self, request: OpenRequest, result: Inspection, cx: &mut Context<Self>) {
        if !matches!(result, Inspection::Current(_))
            && let Some(id) = request.reuse
            && self.retain_busy_controller(&request, cx)
        {
            self.present_existing(id, request, cx);
            return;
        }
        match result {
            Inspection::Current(access) => self.open_checked(request, access, true, cx),
            Inspection::Saved(grant) => self.open_checked(request, Access::Saved(grant), false, cx),
            Inspection::Review(source) => self.show_review(Target::Open(request), source, None, cx),
            Inspection::Invalid => {
                self.open_failed(Key::ProjectInvalid, request);
            }
        }
    }

    pub(super) fn edit_project(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let Some(session) = self
            .active_session()
            .filter(|s| self.active == Some(id) && !s.read_only())
        else {
            return;
        };
        let epoch = session.frame.levels.permissions.controller_epoch;
        match inspect(&session.root) {
            Ok((project, saved)) => self.show_review(
                Target::Edit {
                    id,
                    epoch,
                    from_settings: self.in_settings(),
                },
                Source::Verified(project),
                saved,
                cx,
            ),
            Err(error) => self.project_error(id, reason(&error), cx),
        }
    }

    fn project_error(&mut self, id: LocalSessionId, error: Key, cx: &mut Context<Self>) {
        if self.in_settings() {
            self.preferences.project_status = Some((id, error));
        } else {
            self.error = Some(error.into());
        }
        cx.notify();
    }

    fn show_review(
        &mut self,
        target: Target,
        source: Source,
        saved: Option<Environment>,
        cx: &mut Context<Self>,
    ) {
        self.navigation.cancel();
        self.menu = None;
        self.app_menu = None;
        self.preview = None;
        self.text_preview = None;
        self.confirmation = None;
        self.error = None;
        self.refocus = true;
        let confirming = matches!(target, Target::Recovery(..));
        let sandbox = match target {
            Target::Open(_) if cx.is_test() => SandboxStatus::Ready,
            Target::Open(_) => oven_app::sandbox_status(),
            Target::Edit { id, .. } | Target::Recovery(id, _) => {
                self.sessions[&id].frame.levels.permissions.sandbox_status()
            }
        };
        let token = Rc::new(());
        if sandbox == SandboxStatus::Unchecked
            && !confirming
            && matches!(source, Source::Verified(_))
            && !cx.is_test()
        {
            let current = token.clone();
            Self::on_task(
                self.workers.read(oven_client::sandbox_status()),
                cx,
                move |s, result, _| {
                    if let Ok(status) = result
                        && let Some(review) = &mut s.project_review
                        && Rc::ptr_eq(&current, &review.token)
                    {
                        review.update_sandbox(status);
                    }
                },
            );
        }
        self.project_review = Some(Box::new(Review {
            token,
            target,
            source,
            saved,
            sandbox,
            confirming,
            focus: Choice::Cancel,
        }));
        cx.notify();
    }

    fn choose_project(&mut self, choice: Choice, cx: &mut Context<Self>) {
        let Some(mut review) = self.project_review.take() else {
            return;
        };
        self.request_refocus(cx);
        if !review.choices().contains(&choice) || choice == Choice::Cancel {
            return;
        }
        if let Target::Edit {
            id,
            epoch,
            from_settings,
        } = review.target
            && (self.active != Some(id)
                || self.in_settings() != from_settings
                || self.sessions[&id].read_only()
                || self.sessions[&id].frame.levels.permissions.controller_epoch != epoch)
        {
            return;
        }
        if let Target::Recovery(id, epoch) = review.target
            && (!self.can_recover_project(id, epoch)
                || !self.sessions[&id].frame.levels.permissions.native_allowed)
        {
            return;
        }
        if choice == Choice::Native {
            review.confirming = true;
            review.focus = Choice::Cancel;
            review.token = Rc::new(());
            self.project_review = Some(review);
            return;
        }
        let value = match choice {
            Choice::ReadOnly => Some(Environment::ReadOnly),
            Choice::Sandbox => Some(Environment::Sandbox),
            Choice::Limited => Some(Environment::Limited),
            Choice::ConfirmNative => Some(Environment::Native),
            Choice::Forget => None,
            _ => return,
        };
        let Source::Verified(ref project) = review.source else {
            if let Source::Temporary(guard, _) = review.source
                && let Target::Open(request) = review.target
                && guard.still_at(&request.root)
            {
                self.open_checked(request, Access::Temporary(guard), false, cx);
            } else {
                self.error = Some(Key::ProjectChanged.into());
            }
            return;
        };
        if value == review.saved {
            return;
        }
        if let Target::Edit { id, .. } = review.target
            && value.is_some()
            && self.sidebar.project_busy(project.path(), &self.sessions)
        {
            self.project_error(id, Key::ProjectWait, cx);
            return;
        }
        let result = match value {
            Some(environment) => project.remember(environment),
            None => project.forget(),
        };
        match review.target {
            Target::Open(request) => match result.and_then(|_| project.grant()) {
                Ok(grant) => self.open_checked(request, Access::Saved(grant), false, cx),
                Err(error) => {
                    let check = restricted(&request.root, &error);
                    self.open_inspected(request, check, cx);
                }
            },
            Target::Recovery(id, _) => {
                self.apply_project_change(id, result.and_then(|_| project.grant()), cx);
            }
            Target::Edit {
                id, from_settings, ..
            } => match result {
                Err(error) => self.project_error(id, reason(&error), cx),
                Ok(()) if value.is_some() => {
                    if from_settings {
                        self.preferences.project_status = None;
                    }
                    self.apply_project_change(id, project.grant(), cx);
                }
                Ok(()) if from_settings => {
                    self.preferences.project_status = Some((id, Key::ProjectReopen));
                }
                Ok(()) => self.show_confirmation(Key::ProjectForgotten, cx),
            },
        }
    }

    pub(super) fn project_key(
        &mut self,
        event: &KeyDownEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = &mut self.project_review else {
            return;
        };
        cx.stop_propagation();
        let key = &event.keystroke;
        let choices = review.choices();
        let action = match key.key.as_str() {
            "escape" => Choice::Cancel,
            "enter" | "space" if !event.is_held && key.modifiers == Default::default() => {
                review.focus
            }
            "tab" | "up" | "down" | "left" | "right" => {
                let reverse = matches!(key.key.as_str(), "up" | "left") || key.modifiers.shift;
                let at = choices.iter().position(|&choice| choice == review.focus);
                let next =
                    super::keyboard::next_index(choices.len(), at, reverse).unwrap_or_default();
                review.focus = choices[next];
                cx.notify();
                return;
            }
            _ => return,
        };
        self.choose_project(action, cx);
    }
}
