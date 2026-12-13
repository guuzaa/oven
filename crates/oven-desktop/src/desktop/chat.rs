use super::{Activity, Field, FileList, Reading};
use crate::{
    i18n::{Caption, Key, Locale},
    model::{Frame, Prompt, RowKind},
};
use gpui::{App, Entity, FollowMode, ListAlignment, ListState, ScrollHandle, px};
use oven_app::{AgentMode, AnswerResponse, AppPhase, Command, Input, UserResponse};
use std::{path::PathBuf, sync::Arc};
use tokio::sync::mpsc;

pub(super) const MODES: [AgentMode; 3] = [AgentMode::Agent, AgentMode::Plan, AgentMode::Ask];
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Panel {
    Chat,
    Setup,
    Models,
    Files,
    Trace,
}

#[derive(Default)]
struct Feedback {
    local: Option<Caption>,
    dismissed: Option<Arc<Caption>>,
    replying: Option<oven_app::UserRequestId>,
}
impl Feedback {
    fn visible<'a>(&'a self, error: Option<&'a Arc<Caption>>) -> Option<&'a Caption> {
        self.local.as_ref().or_else(|| {
            error
                .filter(|e| {
                    !self
                        .dismissed
                        .as_ref()
                        .is_some_and(|old| Arc::ptr_eq(old, e))
                })
                .map(Arc::as_ref)
        })
    }

    fn dismiss(&mut self, error: Option<Arc<Caption>>) {
        self.local = None;
        self.dismissed = error;
    }
}

pub(super) struct ProviderForm {
    pub(super) provider: Entity<Field>,
    pub(super) key: Entity<Field>,
    pub(super) endpoint: Entity<Field>,
    pub(super) configuring: bool,
}
pub(super) struct PromptState {
    pub(super) answer: Entity<Field>,
    pub(super) selected: Option<usize>,
    pub(super) question: ScrollHandle,
    pub(super) options: ScrollHandle,
}
pub(super) struct Composer {
    pub(super) mentions: super::mentions::Mentions,
    pub(super) draft: Entity<Field>,
    pub(super) last: String,
    pub(super) images: Vec<oven_llm::ImageRef>,
    pub(super) importing: bool,
    sent_images: Vec<oven_llm::ImageRef>,
}
impl ProviderForm {
    pub(super) fn preset(&mut self, name: &str, cx: &mut App) {
        if self.provider.read(cx).text != name {
            self.endpoint.update(cx, |f, cx| f.set(String::new(), cx));
            self.key.update(cx, |f, cx| f.set(String::new(), cx));
            self.provider.update(cx, |f, cx| f.set(name.into(), cx));
        }
    }
    fn arguments(&self, cx: &App) -> Result<String, Key> {
        let name = self.provider.read(cx).text.trim();
        let key = self.key.read(cx).text.trim();
        if name.is_empty()
            || key.is_empty()
            || name.contains(char::is_whitespace)
            || key.contains(char::is_whitespace)
        {
            return Err(Key::InvalidProvider);
        }
        let endpoint = self.endpoint.read(cx).text.trim();
        if endpoint.contains(char::is_whitespace) {
            return Err(Key::InvalidUrl);
        }
        let mut args = format!("name={name} api_key={key}");
        if !endpoint.is_empty() {
            args.push_str(&format!(" base_url={endpoint}"))
        }
        Ok(args)
    }
}

pub(super) struct Chat {
    pub(super) setup: ProviderForm,
    pub(super) prompt: PromptState,
    pub(super) composer: Composer,
    pub(super) root: PathBuf,
    pub(super) modified: Option<std::time::SystemTime>,
    pub(super) frame: Frame,
    pub(super) tx: mpsc::UnboundedSender<Command>,
    pub(super) done: tokio::sync::oneshot::Receiver<()>,
    pub(super) model: Entity<Field>,
    feedback: Feedback,
    commands_sent: u64,
    pub(super) list: ListState,
    pub(super) activity: Activity,
    pub(super) files: FileList,
    pub(super) trace: super::view::trace::TracePanel,
    pub(super) reading: Reading,
    pub(super) changes: Reading,
    pub(super) panel: Panel,
    pub(super) mode_cursor: Option<usize>,
}
impl Chat {
    pub(super) fn new(
        root: PathBuf,
        modified: Option<std::time::SystemTime>,
        frame: Frame,
        tx: mpsc::UnboundedSender<Command>,
        done: tokio::sync::oneshot::Receiver<()>,
        cx: &mut gpui::Context<super::Desktop>,
    ) -> Self {
        let activity = Activity::new(&frame);
        let list = ListState::new(activity.len(&frame), ListAlignment::Top, px(300.));
        list.set_follow_mode(FollowMode::Tail);
        let weak = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            let _ = weak.update(cx, |_, cx| cx.notify());
        });
        let panel = if frame.levels.provider.needs_setup() {
            Panel::Setup
        } else {
            Panel::Chat
        };
        let model = Field::new(Key::FilterModels, false, cx);
        let provider = Field::new(Key::Provider, false, cx);
        cx.observe(&provider, |_, _, cx| cx.notify()).detach();
        cx.observe(&model, |_, _, cx| cx.notify()).detach();
        if let Some(name) = &frame.levels.provider.name {
            provider.update(cx, |s, cx| s.set(name.clone(), cx))
        }
        Self {
            modified,
            root,
            tx,
            done,
            trace: Default::default(),
            files: FileList::new(&frame.history.files),
            frame,
            list,
            activity,
            panel,
            model,
            mode_cursor: None,
            feedback: Default::default(),
            commands_sent: 0,
            reading: Reading::default(),
            changes: Reading::default(),
            setup: ProviderForm {
                provider,
                key: Field::new(Key::ApiCredential, true, cx),
                endpoint: Field::new(Key::Endpoint, false, cx),
                configuring: false,
            },
            prompt: PromptState {
                answer: Field::new(Key::AnswerHint, false, cx),
                selected: None,
                question: ScrollHandle::new(),
                options: ScrollHandle::new(),
            },
            composer: Composer {
                mentions: Default::default(),
                draft: Field::new(Key::Draft, false, cx),
                last: String::new(),
                images: Vec::new(),
                sent_images: Vec::new(),
                importing: false,
            },
        }
    }

    pub(super) fn title(&self, lang: Locale) -> String {
        self.frame
            .history
            .rows
            .iter()
            .find(|r| r.kind == RowKind::User)
            .map(|r| {
                if r.body.is_empty() && !r.images.is_empty() {
                    lang.get(Key::Image).to_owned()
                } else {
                    crate::model::chat_title(&r.body)
                }
            })
            .filter(|t: &String| !t.is_empty())
            .unwrap_or_else(|| {
                if self.composer.last.is_empty() {
                    lang.get(Key::New).into()
                } else {
                    crate::model::chat_title(&self.composer.last)
                }
            })
    }
    pub(super) fn error(&self) -> Option<&Caption> {
        self.feedback.visible(self.frame.error.as_ref())
    }
    pub(super) fn image_error(&mut self, error: String) {
        self.feedback.local = Some(error.into());
    }
    pub(super) fn dismiss_error(&mut self) {
        self.feedback.dismiss(self.frame.error.clone());
    }
    pub(super) fn pending(&self) -> Option<&Prompt> {
        self.frame
            .pending
            .as_ref()
            .filter(|p| Some(p.id) != self.feedback.replying)
    }
    pub(super) fn can_evict(&self, cx: &App) -> bool {
        self.composer.images.is_empty()
            && !self.composer.importing
            && self.composer.draft.read(cx).text.is_empty()
            && self.setup.key.read(cx).text.is_empty()
            && (self.frame.history.rows.is_empty() || self.frame.levels.session.id.is_some())
            && self.idle()
    }
    pub(super) fn idle(&self) -> bool {
        self.tx.is_closed()
            || (self.frame.levels.phase.is_idle()
                && self.frame.pending.is_none()
                && !self.setup.configuring
                && self.commands_sent == self.frame.commands_processed)
    }
    pub(super) fn update(&mut self, frame: Frame, cx: &mut App) {
        let previous = self.pending().map(|p| p.id);
        let processed = frame.commands_processed == self.commands_sent;
        if processed || frame.pending.as_ref().map(|p| p.id) != self.feedback.replying {
            self.feedback.replying = None;
        }
        if frame.error.is_some()
            && (!self.composer.last.is_empty() || !self.composer.sent_images.is_empty())
            && self.frame.error.is_none()
            && (self.frame.levels.phase.is_active() || !self.composer.sent_images.is_empty())
            && self.composer.images.is_empty()
            && self.composer.draft.read(cx).text.is_empty()
        {
            self.composer.images = std::mem::take(&mut self.composer.sent_images);
            self.composer
                .draft
                .update(cx, |f, cx| f.set(self.composer.last.clone(), cx));
        }
        if frame
            .pending
            .as_ref()
            .map(|p| p.id)
            .filter(|id| Some(*id) != self.feedback.replying)
            != previous
        {
            self.prompt.selected = None;
            self.prompt.question = ScrollHandle::new();
            self.prompt.options = ScrollHandle::new();
            self.prompt
                .answer
                .update(cx, |s, cx| s.set(String::new(), cx));
        }
        // Provider metadata can arrive before model discovery or authentication finishes.
        if self.setup.configuring
            && processed
            && (frame.error.is_some() || frame.notice != self.frame.notice)
        {
            self.setup.configuring = false;
            if frame.error.is_none() && !frame.levels.provider.needs_setup() {
                if self.panel == Panel::Setup {
                    self.switch_panel(Panel::Chat);
                }
                self.setup.key.update(cx, |s, cx| s.set(String::new(), cx));
            }
        }
        if !Arc::ptr_eq(&self.frame.history, &frame.history) && !frame.history.rows.is_empty() {
            self.modified = Some(std::time::SystemTime::now());
        }
        if !Arc::ptr_eq(&self.frame.history.files, &frame.history.files) {
            self.files.refresh(&frame.history.files);
        }
        if frame.pending.is_some() || frame.levels.phase.is_active() {
            self.mode_cursor = None;
        }
        let new_question = frame
            .pending
            .as_ref()
            .is_some_and(|p| p.free && Some(p.id) != previous)
            && self.feedback.replying.is_none();
        if frame.levels.phase.is_idle()
            && (self.frame.levels.phase.is_active()
                || !Arc::ptr_eq(&frame.history, &self.frame.history))
        {
            self.composer.sent_images.clear();
        }
        if frame.levels.phase.is_idle() && !self.frame.levels.phase.is_idle() {
            self.reading.end_turn(self.frame.history.rows.len());
        }
        self.activity
            .update_list(&frame, &self.list, &self.frame, new_question);
        if self.frame.levels.session.id != frame.levels.session.id {
            self.trace = Default::default();
        }
        self.frame = frame;
    }
    pub(super) fn command(&mut self, cmd: Command) -> bool {
        self.dismiss_error();
        if self.tx.send(cmd).is_err() {
            self.setup.configuring = false;
            self.feedback.local = Some(Key::Closed.into());
            false
        } else {
            self.commands_sent += 1;
            true
        }
    }
    fn slash(&mut self, name: &str, args: String) -> bool {
        self.command(Command::Submit {
            input: Input::Slash {
                name: name.into(),
                args,
            },
        })
    }
    pub(super) fn respond(&mut self, response: UserResponse) {
        if let Some(request_id) = self.pending().map(|p| p.id)
            && self.command(Command::Respond {
                request_id,
                response,
            })
        {
            self.feedback.replying = Some(request_id);
            self.list.set_follow_mode(FollowMode::Tail);
        }
    }
    pub(super) fn cancel(&mut self) {
        if let Some(turn_id) = self.frame.levels.phase.turn_id() {
            self.command(Command::Cancel { turn_id });
        } else if self.frame.levels.phase == AppPhase::Compacting {
            self.command(Command::CancelCompaction);
        }
    }
    pub(super) fn select_mode(&mut self, mode: AgentMode) {
        self.mode_cursor = None;
        if self.frame.levels.phase.is_idle() && self.frame.levels.mode != mode {
            self.command(Command::SetMode { mode });
        }
    }
    pub(super) fn switch_panel(&mut self, panel: Panel) {
        self.mode_cursor = None;
        self.panel = panel;
    }

    pub(super) fn select_model(&mut self, model: String) {
        if !model.is_empty() && self.slash("model", model) {
            self.switch_panel(Panel::Chat);
        }
    }

    pub(super) fn send(&mut self, cx: &mut App) {
        match self.panel {
            Panel::Setup => self.submit_setup(cx),
            Panel::Models => self.select_model(self.model.read(cx).text.trim().to_owned()),
            Panel::Chat if self.pending().is_some() => self.submit_answer(cx),
            Panel::Chat => self.submit_message(cx),
            Panel::Files | Panel::Trace => {}
        }
    }

    fn submit_setup(&mut self, cx: &App) {
        if self.setup.configuring || !self.frame.levels.phase.is_idle() {
            return;
        }
        match self.setup.arguments(cx) {
            Ok(args) => self.setup.configuring = self.slash("setup", args),
            Err(key) => self.feedback.local = Some(key.into()),
        }
    }

    fn submit_answer(&mut self, cx: &App) {
        if let Some(p) = self.pending() {
            let text = self.prompt.answer.read(cx).text.trim();
            if p.free && !text.is_empty() {
                self.respond(UserResponse::Answer(AnswerResponse::Answered {
                    answer: text.into(),
                }))
            } else if let Some(i) = self.prompt.selected {
                self.respond(p.options[i].1.clone())
            }
        }
    }

    fn submit_message(&mut self, cx: &mut App) {
        if !self.frame.levels.phase.is_idle() {
            return;
        }
        if self.frame.levels.provider.needs_setup() {
            self.switch_panel(Panel::Setup);
            return;
        }
        let text = self.composer.draft.read(cx).text.clone();
        if self.composer.importing || (text.trim().is_empty() && self.composer.images.is_empty()) {
            return;
        }
        self.mode_cursor = None;
        self.composer.last = text.clone();
        let input = if self.composer.images.is_empty() {
            Input::Chat(text)
        } else {
            Input::Images {
                text,
                images: self.composer.images.clone(),
            }
        };
        if !self.command(Command::Submit { input }) {
            return;
        }
        self.composer.sent_images = std::mem::take(&mut self.composer.images);
        self.composer
            .draft
            .update(cx, |s, cx| s.set(String::new(), cx));
        self.list.set_follow_mode(FollowMode::Tail);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dismissal_is_scoped_to_one_occurrence_across_snapshots() {
        let error = Arc::new(Caption::from(Key::Expired));
        let snapshot = error.clone();
        let mut feedback = Feedback::default();
        assert_eq!(feedback.visible(Some(&error)), Some(error.as_ref()));
        feedback.dismiss(Some(error));
        assert!(feedback.visible(Some(&snapshot)).is_none());
        let repeated = Arc::new(Caption::from(Key::Expired));
        assert_eq!(feedback.visible(Some(&repeated)), Some(repeated.as_ref()));
        feedback.local = Some(Key::InvalidUrl.into());
        assert_eq!(
            feedback.visible(Some(&snapshot)),
            Some(&Key::InvalidUrl.into())
        );
        feedback.dismiss(Some(snapshot.clone()));
        assert!(feedback.visible(Some(&snapshot)).is_none());
    }
}
