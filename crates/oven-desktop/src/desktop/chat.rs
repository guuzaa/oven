use super::{Field, FileList, Reading};
use crate::{
    i18n::{Key, Locale},
    model::{Frame, RowKind},
};
use gpui::{App, Entity, FollowMode, ListState, ScrollHandle};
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
}

pub(super) struct Chat {
    pub(super) root: PathBuf,
    pub(super) modified: Option<std::time::SystemTime>,
    pub(super) frame: Frame,
    pub(super) tx: mpsc::UnboundedSender<Command>,
    pub(super) draft: Entity<Field>,
    pub(super) answer: Entity<Field>,
    pub(super) provider: Entity<Field>,
    pub(super) key: Entity<Field>,
    pub(super) endpoint: Entity<Field>,
    pub(super) model: Entity<Field>,
    pub(super) selected: Option<usize>,
    pub(super) replied: Option<oven_app::UserRequestId>,
    pub(super) question: ScrollHandle,
    pub(super) options: ScrollHandle,
    pub(super) configuring: bool,
    pub(super) list: ListState,
    pub(super) files: FileList,
    pub(super) reading: Reading,
    pub(super) changes: Reading,
    pub(super) last: String,
    pub(super) panel: Panel,
    pub(super) mode_cursor: Option<usize>,
}
impl Chat {
    pub(super) fn title(&self, lang: Locale) -> String {
        self.frame
            .history
            .rows
            .iter()
            .find(|r| r.kind == RowKind::User)
            .map(|r| r.body.chars().take(48).collect())
            .filter(|t: &String| !t.is_empty())
            .unwrap_or_else(|| {
                if self.last.is_empty() {
                    lang.get(Key::New).into()
                } else {
                    self.last.chars().take(48).collect()
                }
            })
    }
    pub(super) fn update(&mut self, mut frame: Frame, cx: &mut App) {
        if frame
            .pending
            .as_ref()
            .is_some_and(|p| Some(p.id) == self.replied)
            && frame.error.is_none()
        {
            frame.pending = None;
        }
        if frame.error.is_some()
            && !self.last.is_empty()
            && self.frame.error.is_none()
            && self.frame.levels.phase.is_active()
            && self.draft.read(cx).text.is_empty()
        {
            self.draft.update(cx, |f, cx| f.set(self.last.clone(), cx));
        }
        if frame.pending.as_ref().map(|p| p.id) != self.frame.pending.as_ref().map(|p| p.id) {
            self.selected = None;
            self.question = ScrollHandle::new();
            self.options = ScrollHandle::new();
            self.answer.update(cx, |s, cx| s.set(String::new(), cx));
        }
        // Provider metadata can arrive before model discovery or authentication finishes.
        if self.configuring && (frame.error.is_some() || frame.notice != self.frame.notice) {
            self.configuring = false;
            if frame.error.is_none() && !frame.levels.provider.needs_setup() {
                if self.panel == Panel::Setup {
                    self.panel = Panel::Chat;
                }
                self.key.update(cx, |s, cx| s.set(String::new(), cx));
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
        self.frame = frame;
        let len = self.frame.history.rows.len() + usize::from(self.frame.levels.phase.is_active());
        let old = self.list.item_count();
        if len != old {
            self.list.splice(old.min(len)..old, len.saturating_sub(old))
        }
        if len > 0 {
            self.list
                .remeasure_items(old.min(len).saturating_sub(1)..len)
        }
    }
    pub(super) fn command(&mut self, cmd: Command) {
        if self.tx.send(cmd).is_err() {
            self.configuring = false;
            self.frame.error = Some(Key::Closed.into())
        }
    }
    pub(super) fn slash(&mut self, name: &str, args: String) {
        self.command(Command::Submit {
            input: Input::Slash {
                name: name.into(),
                args,
            },
        })
    }
    pub(super) fn respond(&mut self, response: UserResponse) {
        if let Some(p) = self.frame.pending.take() {
            self.replied = Some(p.id);
            self.command(Command::Respond {
                request_id: p.id,
                response,
            })
        }
    }
    pub(super) fn cancel(&mut self) {
        if let Some(turn_id) = self.frame.levels.phase.turn_id() {
            self.command(Command::Cancel { turn_id })
        } else if self.frame.levels.phase == AppPhase::Compacting {
            self.command(Command::CancelCompaction)
        }
    }
    pub(super) fn select_mode(&mut self, mode: AgentMode) {
        self.mode_cursor = None;
        if self.frame.levels.phase.is_idle() && self.frame.levels.mode != mode {
            self.command(Command::SetMode { mode });
        }
    }
    pub(super) fn send(&mut self, cx: &mut App) {
        if self.panel == Panel::Setup {
            if self.configuring || !self.frame.levels.phase.is_idle() {
                return;
            }
            let name = self.provider.read(cx).text.trim();
            let key = self.key.read(cx).text.trim();
            if name.is_empty()
                || key.is_empty()
                || name.contains(char::is_whitespace)
                || key.contains(char::is_whitespace)
            {
                self.frame.error = Some(Key::InvalidProvider.into());
                return;
            }
            let endpoint = self.endpoint.read(cx).text.trim();
            if endpoint.contains(char::is_whitespace) {
                self.frame.error = Some(Key::InvalidUrl.into());
                return;
            }
            let mut args = format!("name={name} api_key={key}");
            if !endpoint.is_empty() {
                args.push_str(&format!(" base_url={endpoint}"))
            }
            self.frame.error = None;
            self.configuring = true;
            self.slash("setup", args);
            return;
        }
        if self.panel == Panel::Models {
            let model = self.model.read(cx).text.trim().to_string();
            if !model.is_empty() {
                self.slash("model", model);
                self.panel = Panel::Chat
            }
            return;
        }
        if self.panel != Panel::Chat {
            return;
        }
        if let Some(p) = &self.frame.pending {
            let text = self.answer.read(cx).text.trim();
            if p.free && !text.is_empty() {
                self.respond(UserResponse::Answer(AnswerResponse::Answered {
                    answer: text.into(),
                }))
            } else if let Some(i) = self.selected {
                self.respond(p.options[i].1.clone())
            }
            return;
        }
        if !self.frame.levels.phase.is_idle() {
            return;
        }
        if self.frame.levels.provider.needs_setup() {
            self.panel = Panel::Setup;
            return;
        }
        let text = self.draft.read(cx).text.clone();
        if text.trim().is_empty() {
            return;
        }
        self.mode_cursor = None;
        self.last = text.clone();
        self.command(Command::Submit {
            input: Input::Chat(text),
        });
        self.draft.update(cx, |s, cx| s.set(String::new(), cx));
        self.list.set_follow_mode(FollowMode::Tail);
    }
}
