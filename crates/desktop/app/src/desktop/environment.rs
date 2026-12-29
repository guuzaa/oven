mod view;

use super::{Desktop, Key, LocalSessionId, OpenRequest, runtime::Access};
use gpui::{Context, KeyDownEvent, Window};
use oven_app::trust::{Environment, Project};
use oven_host::GuardedRoot;
use std::{io, path::Path, rc::Rc};

enum Target {
    Open(OpenRequest),
    Settings(LocalSessionId, u64),
}

enum Source {
    Verified(Project),
    Temporary(GuardedRoot, Key),
}

#[derive(Clone, Copy, PartialEq)]
enum Choice {
    Cancel,
    Sandbox,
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
    confirming: bool,
    focus: Choice,
}

impl Review {
    fn choices(&self) -> &'static [Choice] {
        use Choice::{Cancel, ConfirmNative, Forget, Native, ReadOnly, Sandbox};
        match (&self.source, self.confirming, self.saved) {
            (Source::Temporary(..), ..) => &[Cancel, ReadOnly],
            (_, true, _) => &[Cancel, ConfirmNative],
            (_, _, Some(_)) => &[Cancel, Sandbox, ReadOnly, Native, Forget],
            _ => &[Cancel, Sandbox, ReadOnly, Native],
        }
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

impl Desktop {
    pub(super) fn dismiss_project_review(&mut self, cx: &mut Context<Self>) {
        if self.project_review.take().is_some() {
            self.refocus = true;
            cx.notify();
        }
    }

    pub(super) fn review_project(&mut self, request: OpenRequest, cx: &mut Context<Self>) {
        match inspect(&request.root) {
            Ok((project, Some(_))) => match project.grant() {
                Ok(grant) => self.open_checked(request, Access::Saved(grant), cx),
                Err(error) => self.restricted_project(request, error, cx),
            },
            Ok((project, None)) => {
                self.show_review(Target::Open(request), Source::Verified(project), None, cx)
            }
            Err(error) => self.restricted_project(request, error, cx),
        }
    }

    fn restricted_project(
        &mut self,
        request: OpenRequest,
        error: io::Error,
        cx: &mut Context<Self>,
    ) {
        if let Ok(root) = oven_app::trust::checked_root(&request.root) {
            self.show_review(
                Target::Open(request),
                Source::Temporary(root, reason(&error)),
                None,
                cx,
            );
        } else {
            self.navigation.cancel();
            self.error = Some(Key::ProjectInvalid.into());
            self.failed_open = Some(request);
            cx.notify();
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
                Target::Settings(id, epoch),
                Source::Verified(project),
                saved,
                cx,
            ),
            Err(error) => {
                self.preferences.project_status = Some((id, reason(&error)));
                cx.notify();
            }
        }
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
        self.error = None;
        self.failed_open = None;
        self.refocus = true;
        self.project_review = Some(Box::new(Review {
            token: Rc::new(()),
            target,
            source,
            saved,
            confirming: false,
            focus: Choice::Cancel,
        }));
        cx.notify();
    }

    fn choose_project(&mut self, choice: Choice, cx: &mut Context<Self>) {
        let Some(mut review) = self.project_review.take() else {
            return;
        };
        self.refocus = true;
        cx.notify();
        if !review.choices().contains(&choice) || choice == Choice::Cancel {
            return;
        }
        if let Target::Settings(id, epoch) = review.target
            && (self.active != Some(id)
                || !self.in_settings()
                || self.sessions[&id].read_only()
                || self.sessions[&id].frame.levels.permissions.controller_epoch != epoch)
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
            Choice::ConfirmNative => Some(Environment::Native),
            Choice::Forget => None,
            _ => return,
        };
        let Source::Verified(project) = review.source else {
            if let Source::Temporary(guard, _) = review.source
                && let Target::Open(request) = review.target
                && guard.still_at(&request.root)
            {
                self.open_checked(request, Access::Temporary(guard), cx);
            } else {
                self.error = Some(Key::ProjectChanged.into());
            }
            return;
        };
        if value == review.saved {
            return;
        }
        let result = match value {
            Some(environment) => project.remember(environment),
            None => project.forget(),
        };
        match review.target {
            Target::Open(request) => match result.and_then(|_| project.grant()) {
                Ok(grant) => self.open_checked(request, Access::Saved(grant), cx),
                Err(error) => self.restricted_project(request, error, cx),
            },
            Target::Settings(id, _) => {
                let status = result.map_or_else(|error| reason(&error), |()| Key::ProjectReopen);
                self.preferences.project_status = Some((id, status));
            }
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
