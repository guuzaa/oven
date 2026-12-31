pub(super) mod activity;
pub(super) mod agents;
pub(super) mod archive;
pub(super) mod attachments;
mod changes;
pub(super) mod images;
pub(super) mod links;
mod mentions;
mod notices;
pub(super) mod panels;
mod patch;
mod prompt;
mod queue;
pub(super) mod trace;

use super::preferences::{
    memory::Notes,
    provider::{ProviderForm, SetupMode},
};
use super::{
    Desktop, Dock, Field, FileList, LocalSessionId, Reading, Tool, runtime,
    view::session_view::{ReplyFollow, Transcript},
};
use crate::ui::input::inline::Fragment;
use crate::{
    i18n::{Caption, Key, Locale},
    model::{Block, BlockKind, Frame, History, Prompt},
};
use activity::Activity;
use gpui::{App, Entity, FocusHandle, FollowMode, ListAlignment, ListState, ScrollHandle, px};
use links::{Chat, Citation, Citations};
use oven_app::{AgentMode, AppPhase, Command, Delivery, Input, UserResponse};
use oven_client::TurnEnd;
use oven_llm::ReasoningEffort;
use panels::{Panel, PanelNavigation};
use std::{
    cell::Cell,
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::Arc,
    time::Instant,
};
use tokio::sync::mpsc;

#[derive(Default)]
struct Feedback {
    local: Option<Caption>,
    dismissed: Option<Arc<Caption>>,
    notices: notices::Notices,
    dismissed_sandbox_help: bool,
    replying: Option<oven_app::UserRequestId>,
    cancel_sent: Option<oven_app::TurnId>,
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
        if self.local.take().is_none() {
            self.dismissed = error;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ModelAction {
    Use,
    Effort(ReasoningEffort),
}

pub(super) struct ModelDetail {
    pub(super) action: ModelAction,
    pub(super) scroll: ScrollHandle,
}

pub(super) struct PromptState {
    pub(super) answer: Entity<Field>,
    pub(super) skip: FocusHandle,
    pub(super) selected: Option<usize>,
    pub(super) question: ScrollHandle,
    pub(super) options: ScrollHandle,
}
pub(super) struct MessageEdit {
    pub(super) index: usize,
    pub(super) history: Arc<History>,
    pub(super) field: Entity<Field>,
}

impl Composer {
    pub(super) fn input(&self) -> &Entity<Field> {
        self.edit.as_ref().map_or(&self.draft, |edit| &edit.field)
    }
}

#[derive(Clone, Copy)]
enum Arrival {
    Pending,
    Started(Instant),
    Skipped,
}

struct Submission {
    // None once confirmed failed. Keep the draft until it can be restored.
    command: Option<u64>,
    before: usize,
    draft: Fragment,
    citations: Option<Citations>,
    arrival: Cell<Arrival>,
}

pub(super) struct Composer {
    pub(super) expanded: bool,
    pub(super) edit: Option<MessageEdit>,
    pub(super) suggestion_scroll: ScrollHandle,
    pub(super) command_cursor: Option<usize>,
    pub(super) commands_hidden: bool,
    pub(super) mentions: mentions::Mentions,
    pub(super) draft: Entity<Field>,
    pub(super) last: String,
    sent: VecDeque<Submission>,
    submission: Option<u64>,
    recalled: Fragment,
}
pub(super) struct Session {
    pub(super) backup: Option<super::drafts::Backup>,
    pub(super) chat: Chat,
    pub(super) dock: Dock,
    pub(super) notes: Notes,
    pub(super) setup: ProviderForm,
    pub(super) prompt: PromptState,
    pub(super) composer: Composer,
    pub(super) root: PathBuf,
    pub(super) access: runtime::Access,
    pub(super) access_changed: bool,
    pub(super) modified: Option<std::time::SystemTime>,
    pub(super) frame: Frame,
    pub(super) tx: mpsc::UnboundedSender<Command>,
    pub(super) viewport: Option<tokio::sync::watch::Sender<usize>>,
    pub(super) visible: Option<tokio::sync::watch::Sender<bool>>,
    pub(super) reconnecting: bool,
    pub(super) retry_writer: Option<Arc<tokio::sync::Notify>>,
    pub(super) rename: Option<mpsc::UnboundedSender<runtime::Rename>>,
    pub(super) done: tokio::sync::oneshot::Receiver<()>,
    pub(super) model: Entity<Field>,
    pub(super) provider_filter: Entity<Field>,
    pub(super) provider_cursor: Option<oven_llm::ProviderName>,
    pub(super) provider_scroll: ScrollHandle,
    pub(super) model_menu: bool,
    pub(super) effort_cursor: Option<usize>,
    pub(super) model_cursor: Option<String>,
    pub(super) model_detail: Option<ModelDetail>,
    pub(super) model_scroll: ScrollHandle,
    feedback: Feedback,
    commands_sent: u64,
    pub(super) list: ListState,
    pub(super) reply_follow: ReplyFollow,
    pub(super) transcript: Entity<Transcript>,
    pub(super) activity: Activity,
    pub(super) archive: archive::ArchiveView,
    pub(super) patch: patch::Patch,
    pub(super) files: FileList,
    pub(super) workspace_changes: Option<changes::WorkspacePanel>,
    pub(super) manifests: changes::Manifests,
    pub(super) trace: trace::TracePanel,
    pub(super) reading: Reading,
    pub(super) changes: Reading,
    panels: PanelNavigation,
    pub(super) permission_menu: Option<super::permissions::Menu>,
    pub(super) mode_cursor: Option<usize>,
    pub(super) mode_scroll: ScrollHandle,
}
impl Session {
    pub(super) fn shown_files(&self) -> &Arc<Vec<crate::model::FileChange>> {
        self.workspace_changes
            .as_ref()
            .map_or(&self.frame.history.files, |w| &w.files)
    }

    pub(super) fn show_files(&mut self, scope: Option<changes::WorkspacePanel>) {
        if self.workspace_changes.is_none() && scope.is_none() {
            return;
        }
        self.workspace_changes = scope;
        self.changes.clear_selection();
        let mut files = FileList::new(self.shown_files());
        files.split = self.files.split;
        self.files = files;
    }

    pub(super) fn new(
        id: LocalSessionId,
        root: PathBuf,
        modified: Option<std::time::SystemTime>,
        mut frame: Frame,
        (tx, done): (
            mpsc::UnboundedSender<Command>,
            tokio::sync::oneshot::Receiver<()>,
        ),
        memory: Option<Arc<oven_mem::MemoryStore>>,
        cx: &mut gpui::Context<Desktop>,
    ) -> Self {
        frame.prepare_waiting(None, false);
        let activity = Activity::new(&frame, cx.global());
        let list = ListState::new(activity.len(), ListAlignment::Top, px(300.));
        list.set_follow_mode(FollowMode::Tail);
        let weak = cx.weak_entity();
        list.set_scroll_handler(move |_, _, cx| {
            let _ = weak.update(cx, |app, cx| {
                if let Some(session) = app.sessions.get(&id) {
                    session.pause_reply_follow();
                }
                cx.notify();
            });
        });
        let answer = Field::new(Key::AnswerHint, false, cx);
        cx.observe(&answer, move |s, field, cx| {
            if let Some(c) = s.sessions.get_mut(&id)
                && c.prompt.answer == field
                && c.pending().is_some_and(|p| p.free)
            {
                if !field.read(cx).text.is_empty() {
                    c.prompt.selected = None;
                }
                cx.notify();
            }
        })
        .detach();
        let provider_filter = Field::new(Key::FilterProviders, false, cx);
        cx.observe(&provider_filter, |s, field, cx| {
            if let Some(session) = s.active_session_mut()
                && session.provider_filter == field
            {
                session.provider_cursor = None;
                session.provider_scroll.set_offset(Default::default());
            }
            cx.notify();
        })
        .detach();
        let setup = ProviderForm::new(cx);
        cx.observe(&setup.model, |_, _, cx| cx.notify()).detach();
        cx.observe(&setup.provider, |_, _, cx| cx.notify()).detach();
        cx.observe(&setup.endpoint, |_, _, cx| cx.notify()).detach();
        let model = Field::new(Key::FilterModels, false, cx);
        cx.observe(&model, |s, field, cx| {
            if let Some(session) = s.active_session_mut()
                && session.model == field
            {
                session.model_cursor = None;
                session.model_detail = None;
                session.model_scroll.set_offset(Default::default());
            }
            cx.notify();
        })
        .detach();
        Self {
            backup: None,
            chat: Chat::default(),
            dock: Dock::new(cx),
            modified,
            root,
            access: runtime::Access::Sandbox,
            access_changed: false,
            tx,
            visible: None,
            viewport: None,
            reconnecting: false,
            retry_writer: None,
            rename: None,
            done,
            trace: Default::default(),
            patch: Default::default(),
            files: FileList::new(&frame.history.files),
            workspace_changes: None,
            manifests: Default::default(),
            reply_follow: ReplyFollow::new(&frame, &list),
            frame,
            list,
            transcript: Transcript::new(id, cx),
            activity,
            archive: Default::default(),
            panels: PanelNavigation::new(Panel::Session),
            model,
            provider_filter,
            provider_cursor: None,
            provider_scroll: ScrollHandle::new(),
            model_menu: false,
            effort_cursor: None,
            model_cursor: None,
            model_detail: None,
            model_scroll: ScrollHandle::new(),
            permission_menu: None,
            mode_cursor: None,
            mode_scroll: ScrollHandle::new(),
            feedback: Default::default(),
            commands_sent: 0,
            reading: Reading::default(),
            changes: Reading::default(),
            notes: Notes::new(memory, cx),
            setup,
            prompt: PromptState {
                answer,
                skip: cx.focus_handle(),
                selected: None,
                question: ScrollHandle::new(),
                options: ScrollHandle::new(),
            },
            composer: Composer {
                expanded: false,
                suggestion_scroll: ScrollHandle::new(),
                command_cursor: None,
                commands_hidden: false,
                mentions: Default::default(),
                draft: Field::draft(cx),
                edit: None,
                last: String::new(),
                submission: None,
                sent: Default::default(),
                recalled: Default::default(),
            },
        }
    }

    pub(super) fn title(&self, lang: Locale) -> String {
        self.frame
            .levels
            .session
            .title
            .clone()
            .unwrap_or_else(|| self.default_title(lang))
    }

    pub(super) fn default_title(&self, lang: Locale) -> String {
        if let Some(archive) = &self.frame.levels.session.archive {
            let title = crate::model::session_title(&archive.first_prompt);
            return if title.is_empty() {
                lang.get(Key::Image).into()
            } else {
                title
            };
        }
        self.frame
            .pages()
            .filter(|page| page.is_input())
            .filter_map(|page| page.blocks().next())
            .find(|row| row.kind == BlockKind::User)
            .map(|r| {
                if r.body.is_empty() && !r.images.is_empty() {
                    lang.get(Key::Image).to_owned()
                } else {
                    crate::model::session_title(&r.body)
                }
            })
            .filter(|t: &String| !t.is_empty())
            .unwrap_or_else(|| {
                if self.composer.last.is_empty() {
                    lang.get(if self.chat.origin.is_some() {
                        Key::SideChat
                    } else {
                        Key::New
                    })
                    .into()
                } else {
                    crate::model::session_title(&self.composer.last)
                }
            })
    }
    pub(super) fn saved_sandbox(&self) -> bool {
        matches!(&self.access, runtime::Access::Saved(grant)
            if grant.original() == Some(oven_app::trust::Environment::Sandbox))
    }

    pub(super) fn needs_sandbox_help(&self) -> bool {
        self.sandbox_unavailable()
            && !self.feedback.dismissed_sandbox_help
            && !self.frame.levels.permissions.settings.allow_host_exception
            && !self.frame.levels.ask_restricted
            && !self.frame.levels.planning
            && !self.access_changed
            && !self.reconnecting
            && !self.read_only()
            && !self.detached()
            && self.pending().is_none()
            && !self.picker_open()
    }

    pub(super) fn dismiss_sandbox_help(&mut self) {
        self.feedback.dismissed_sandbox_help = self.sandbox_unavailable();
    }

    pub(super) fn error(&self) -> Option<&Caption> {
        self.feedback.visible(self.frame.error.as_ref())
    }
    pub(super) fn local_error(&mut self, error: impl Into<Caption>) {
        self.feedback.local = Some(error.into());
    }
    pub(super) fn clear_draft_error(&mut self) {
        if matches!(
            self.feedback.local,
            Some(Caption::Local(Key::DraftLoadFailed))
        ) {
            self.feedback.local = None;
        }
    }
    pub(super) fn dismiss_error(&mut self) {
        self.setup.invalid = None;
        self.feedback.dismiss(self.frame.error.clone());
    }
    pub(super) fn pending(&self) -> Option<&Prompt> {
        self.frame
            .pending
            .as_ref()
            .filter(|p| !self.access_changed && Some(p.id) != self.feedback.replying)
    }
    pub(super) fn saved_id(&self) -> Option<&str> {
        let session = &self.frame.levels.session;
        session.id.as_deref().filter(|_| session.persisted)
    }

    pub(super) fn unsaved_input(&self, cx: &App) -> bool {
        let draft = self.composer.draft.read(cx);
        draft.importing()
            || draft.composing()
            || self.draft_unsaved(cx)
            || self.composer.edit.is_some()
            || !self.composer.sent.is_empty()
            || self.dock.agents.unsaved(cx)
            || (self.pending().is_some() && !self.prompt.answer.read(cx).text.is_empty())
    }

    pub(super) fn can_drop_local_state(&self, cx: &App) -> bool {
        !self.draft_unsaved(cx)
            && self.dock.terminal.is_none()
            && !self.dock.unsaved(cx)
            && !self.dock.agents.unsaved(cx)
            && self.composer.edit.is_none()
            && self.composer.sent.is_empty()
            && !self.notes.busy
            && self.notes.selected.is_none()
            && self.composer.draft.read(cx).items.is_empty()
            && !self.composer.draft.read(cx).importing()
            && self.composer.draft.read(cx).text.is_empty()
            && self.setup.key.read(cx).text.is_empty()
            && (self.frame.history.blocks.is_empty() || self.saved_id().is_some())
    }

    // Waiting for a mode or model command does not start a session.
    pub(super) fn is_new_session(&self) -> bool {
        self.background_panel() == Panel::Session
            && self.saved_id().is_none()
            && self.show_empty_session()
    }

    pub(super) fn unsent_draft(&self) -> bool {
        self.saved_id().is_none() && self.show_empty_session() && self.composer.last.is_empty()
    }

    pub(super) fn show_empty_session(&self) -> bool {
        self.frame.levels.subagents.is_empty()
            && self.list.item_count() == 0
            && self.frame.levels.phase.is_idle()
            && self.frame.pending.is_none()
    }

    pub(super) fn locally_idle(&self) -> bool {
        !self.reconnecting
            && (self.tx.is_closed()
                || !self.setup.configuring && self.commands_sent == self.frame.commands_processed)
    }

    pub(super) fn idle(&self) -> bool {
        self.locally_idle()
            && (self.tx.is_closed() || self.frame.settled() && self.frame.pending.is_none())
    }

    fn can_detach(&self) -> bool {
        self.locally_idle()
            && (self.tx.is_closed() || self.frame.can_detach() && !self.pending_citations())
    }

    // Hiding a busy writer would revoke its approvals and cancel the turn.
    // The next background frame retries the handoff after settlement.
    pub(super) fn set_visible(&self, shown: bool) {
        if !shown {
            for sent in &self.composer.sent {
                sent.arrival.set(Arrival::Skipped);
            }
        }
        if let Some(visible) = &self.visible
            && (shown || self.can_detach())
        {
            visible.send_if_modified(|old| std::mem::replace(old, shown) != shown);
        }
    }

    // Timestamp the actual echo once. Virtual rows can unmount and render again.
    fn record_arrivals(&self, frame: &Frame, live_from: usize, cx: &App) {
        if self.composer.sent.is_empty() {
            return;
        }
        // A new turn echoes at the history tail. A follow-up at a tool
        // boundary appends to the live rows instead.
        let mut echoes = frame
            .history
            .blocks
            .last()
            .filter(|_| !Arc::ptr_eq(&self.frame.history, &frame.history))
            .into_iter()
            .chain(&frame.live[live_from..])
            .filter_map(|row| row.local_command.map(|id| id.get()));
        let Some(first) = echoes.next() else {
            return;
        };
        // The common single echo needs no allocation. A batch scans the queue once.
        let rest: HashSet<_> = echoes.collect();
        for sent in &self.composer.sent {
            let Some(command) = sent.command else {
                continue;
            };
            if matches!(sent.arrival.get(), Arrival::Pending)
                && (command == first || rest.contains(&command))
            {
                let play = !cx.reduce_motion()
                    && self.list.is_following_tail()
                    && !frame.failed_submissions.contains(&command);
                sent.arrival.set(if play {
                    Arrival::Started(cx.background_executor().now())
                } else {
                    Arrival::Skipped
                });
            }
        }
    }

    pub(super) fn bubble_start(&self, row: &Block) -> Option<Instant> {
        let command = row.local_command?.get();
        let sent = self
            .composer
            .sent
            .iter()
            .find(|s| s.command == Some(command))?;
        match sent.arrival.get() {
            Arrival::Started(start) => Some(start),
            Arrival::Pending | Arrival::Skipped => None,
        }
    }

    pub(super) fn update(&mut self, mut frame: Frame, cx: &mut App) {
        frame.prepare_waiting(Some(&self.frame), self.access_changed);
        self.apply_returns(&frame, cx);
        self.refresh_permission_menu(&frame);
        if frame.levels.session.read_only && (self.model_menu || self.effort_cursor.is_some()) {
            self.close_pickers();
        }
        if self.effort_cursor.is_some()
            && (frame.levels.provider.needs_setup()
                || frame.levels.model != self.frame.levels.model
                || frame.levels.effort_support() != self.frame.levels.effort_support())
        {
            self.close_pickers();
        }
        // A reply in flight hides the card, but the draft still belongs to
        // the same request until the runtime confirms a different ID.
        let previous = self.frame.pending.as_ref().map(|p| p.id);
        if frame.levels.phase.turn_id() != self.feedback.cancel_sent {
            self.feedback.cancel_sent = None;
        }
        if frame.levels.session.archive.is_some()
            && self.frame.levels.session.archive != frame.levels.session.archive
        {
            for pending in &mut self.composer.sent {
                pending.before = 1;
            }
        }
        let processed = frame.commands_processed == self.commands_sent;
        if processed || frame.pending.as_ref().map(|p| p.id) != self.feedback.replying {
            self.feedback.replying = None;
        }
        // A fast refusal can reach the window before it ever sees Running.
        let submitted = self
            .composer
            .submission
            .is_some_and(|n| frame.commands_processed >= n);
        if submitted {
            self.composer.submission = None;
        }
        let ended = frame.end != self.frame.end && frame.end.is_some();
        if frame.settled()
            && self.composer.submission.is_none()
            && (ended
                || self.frame.levels.phase.is_active()
                || self.frame.awaiting_turn
                || submitted)
        {
            let failed = if ended {
                matches!(frame.end, Some(TurnEnd::Failed(_)))
            } else {
                frame.error.is_some()
            };
            self.settle_submission(
                failed,
                frame.history.message_count,
                &frame.failed_submissions,
                cx,
            );
        }
        if frame.pending.as_ref().map(|p| p.id) != previous {
            self.composer.expanded = false;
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
            self.finish_setup(&frame, cx);
        }
        if !Arc::ptr_eq(&self.frame.history, &frame.history)
            && frame.history.has_new_activity_since(&self.frame.history)
        {
            self.modified = Some(std::time::SystemTime::now());
        }
        if !Arc::ptr_eq(&self.frame.history, &frame.history)
            && let Some(scope) = &self.workspace_changes
            && !frame.history.blocks.iter().any(|r| {
                r.workspace
                    .as_ref()
                    .is_some_and(|w| w.summary.id == scope.turn.summary.id)
            })
        {
            self.show_files(None);
            self.files.refresh(&frame.history.files);
        } else if self.workspace_changes.is_none()
            && !Arc::ptr_eq(&self.frame.history.files, &frame.history.files)
        {
            self.files.refresh(&frame.history.files);
        }
        self.dock.agents.update(&self.frame, &frame, cx);
        if frame.pending.is_some() {
            self.close_pickers();
        }
        if frame.levels.phase.is_idle() && !self.frame.levels.phase.is_idle() {
            self.reading.end_turn(self.frame.history.blocks.len());
        }
        self.refresh_transcript(&frame, cx);
        if self.frame.levels.session.id != frame.levels.session.id {
            self.trace = Default::default();
        }
        if !Arc::ptr_eq(&self.frame.plugins, &frame.plugins) {
            self.dock.tabs.retain(|tab| match tab {
                Tool::Plugin { id, command } => frame.plugins.iter().any(|p| {
                    p.generation.is_some()
                        && p.id == *id
                        && p.panels.iter().any(|(name, _)| name == command)
                }),
                _ => true,
            });
            if self
                .dock
                .active
                .as_ref()
                .is_some_and(|t| !self.dock.tabs.contains(t))
            {
                self.dock.active = None;
            }
        }
        let new_notice = frame.notice != self.frame.notice;
        self.frame = frame;
        if new_notice {
            self.receive_notice();
        }
    }
    fn refresh_transcript(&mut self, frame: &Frame, cx: &mut App) {
        let following = self.reply_follow.active(&self.list);
        if let Some((first, live_from)) = self.activity.update_list(frame, &self.list, &self.frame)
        {
            self.follow_output(frame, following, live_from < frame.live.len());
            self.record_arrivals(frame, live_from, cx);
            self.reading.retain_block_state(&self.frame, frame);
            self.transcript
                .update(cx, |view, cx| view.refresh_from(first, &self.list, cx));
        }
    }

    pub(super) fn read_only(&self) -> bool {
        self.frame.levels.session.read_only
    }

    pub(super) fn detached(&self) -> bool {
        self.visible
            .as_ref()
            .is_some_and(|v| !*v.borrow() || v.is_closed())
    }

    pub(super) fn owns_worker(&self, source: &mpsc::WeakUnboundedSender<Command>) -> bool {
        source.upgrade().is_some_and(|tx| tx.same_channel(&self.tx))
    }

    pub(super) fn controls_unfinished_work(&self) -> bool {
        !self.read_only()
            && !self.detached()
            && !self.tx.is_closed()
            && !self.reconnecting
            && (!self.frame.settled()
                || self.frame.pending.is_some()
                || !self.frame.levels.watches.is_empty()
                || self.frame.has_active_subagents())
    }

    // Release the writer while retaining local fields, attachments and workbench tabs.
    pub(super) fn disconnect(&mut self) -> tokio::sync::oneshot::Receiver<()> {
        #[cfg(any(target_os = "macos", windows))]
        {
            self.dock.browser.revoke();
            self.dock.browser.running = None;
        }
        self.visible = None;
        self.viewport = None;
        self.rename = None;
        self.retry_writer = None;
        self.tx = mpsc::unbounded_channel().0;
        std::mem::replace(&mut self.done, tokio::sync::oneshot::channel().1)
    }

    pub(super) fn reconnect(
        &mut self,
        conn: runtime::Connection,
    ) -> tokio::sync::watch::Receiver<Frame> {
        self.commands_sent = 0;
        self.access = conn.access;
        self.access_changed = false;
        self.feedback = Feedback::default();
        self.composer.submission = None;
        self.tx = conn.send;
        self.visible = Some(conn.visible);
        self.viewport = Some(conn.viewport);
        self.retry_writer = Some(conn.retry_writer);
        self.rename = Some(conn.rename);
        self.notes.store = conn.memory;
        conn.frames
    }
    pub(super) fn command(&mut self, cmd: Command) -> bool {
        if self.read_only() || self.detached() || self.reconnecting {
            return false;
        }
        if self.access_changed
            && !matches!(
                cmd,
                Command::Cancel { .. }
                    | Command::CancelCompaction { .. }
                    | Command::StopSubagent { .. }
                    | Command::StopSubagents
                    | Command::Withdraw { .. }
            )
        {
            return false;
        }
        self.dismiss_error();
        if self.tx.send(cmd).is_err() {
            self.setup.configuring = false;
            self.feedback.local = Some(Key::Closed.into());
            false
        } else {
            self.commands_sent += 1;
            if self.manual_watch_notice() {
                self.dismiss_notice();
            }
            true
        }
    }
    pub(super) fn slash(&mut self, name: &str, args: String) -> bool {
        self.command(Command::Submit {
            input: Input::Slash {
                name: name.into(),
                args,
            },
        })
    }
    pub(super) fn stop_watch(&mut self, id: u64) {
        if !self.read_only()
            && !self.access_changed
            && !self.detached()
            && self.frame.levels.watches.iter().any(|watch| watch.id == id)
        {
            self.slash("watch", format!("stop {id}"));
        }
    }
    pub(super) fn respond(&mut self, response: UserResponse) {
        if let Some(request_id) = self.pending().map(|p| p.id)
            && self.command(Command::Respond {
                request_id,
                response,
            })
        {
            self.feedback.replying = Some(request_id);
            self.composer.expanded = false;
            self.follow_latest();
        }
    }
    pub(super) fn cancel(&mut self) {
        match self.frame.levels.phase {
            AppPhase::Running { turn_id } | AppPhase::Awaiting { turn_id }
                if self.feedback.cancel_sent != Some(turn_id) =>
            {
                if self.command(Command::Cancel { turn_id }) {
                    self.feedback.cancel_sent = Some(turn_id);
                }
            }
            AppPhase::Compacting { id } => {
                self.command(Command::CancelCompaction { id });
            }
            _ => {}
        }
    }
    pub(super) fn select_mode(&mut self, mode: AgentMode) {
        self.mode_cursor = None;
        // A saved default or a delayed menu click can refer to a missing mode.
        // Ask and Plan are independent settings retained for older defaults.
        if self.frame.levels.mode != mode
            && (self.frame.modes.contains(&mode)
                || matches!(mode, AgentMode::Ask | AgentMode::Plan))
        {
            self.command(Command::SetMode { mode });
        }
    }
    pub(super) fn panel(&self) -> Panel {
        self.panels.current()
    }

    fn finish_setup(&mut self, frame: &Frame, cx: &mut App) {
        // A rejection can precede the idle state by one frame. Keep the form
        // pending until submit_setup can actually accept the corrected key.
        if frame.error.is_some() && frame.levels.phase == AppPhase::Preparing {
            return;
        }
        self.setup.configuring = false;
        if let Some(error) = frame.error.as_deref() {
            if matches!(
                error,
                Caption::Local(Key::CredentialRejected | Key::CredentialMissing)
            ) {
                if self.setup.mode == SetupMode::AddModel {
                    self.setup.manage_connection(cx);
                }
                self.setup.invalid = Some(self.setup.key.clone());
            }
            return;
        }
        if frame.levels.provider.needs_setup() {
            return;
        }
        if self.panel() == Panel::Setup {
            if self.in_settings() {
                self.panels.leave_settings();
            } else {
                self.switch_panel(Panel::Session);
            }
        }
        self.setup.key.update(cx, |s, cx| s.set(String::new(), cx));
    }

    fn clear_setup(&mut self, cx: &mut App) {
        self.setup
            .key
            .update(cx, |field, cx| field.set(String::new(), cx));
        self.feedback.local = None;
    }

    pub(super) fn back(&mut self, cx: &mut App) -> bool {
        if self.panel() == Panel::Setup {
            self.clear_setup(cx);
        }
        if self.in_settings() {
            return self.panels.back_in_settings();
        }
        self.switch_panel(if self.panel() == Panel::Setup {
            Panel::Providers
        } else {
            Panel::Session
        });
        false
    }
    pub(super) fn in_settings(&self) -> bool {
        self.panels.in_settings()
    }
    pub(super) fn background_panel(&self) -> Panel {
        self.panels.background()
    }
    pub(super) fn open_panel(&mut self, panel: Panel, from_settings: bool) {
        if from_settings || self.in_settings() {
            self.panels.push_settings(panel);
        } else {
            self.switch_panel(panel);
        }
    }
    pub(super) fn leave_settings(&mut self, cx: &mut App) {
        if self.in_settings() && self.panel() == Panel::Setup {
            self.clear_setup(cx);
        }
        self.panels.leave_settings();
    }
    pub(super) fn picker_open(&self) -> bool {
        self.permission_menu.is_some()
            || self.model_menu
            || self.mode_cursor.is_some()
            || self.effort_cursor.is_some()
    }

    pub(super) fn close_pickers(&mut self) {
        self.close_permissions();
        self.effort_cursor = None;
        self.trace.picker = None;
        self.mode_cursor = None;
        if self.model_menu {
            self.model_menu = false;
            self.model_cursor = None;
            self.model_detail = None;
        }
    }

    // The runtime supplies a fallback model ID even before the first provider is set up.
    pub(super) fn active_model(&self) -> Option<&str> {
        let levels = &self.frame.levels;
        (!levels.model.is_empty() && !levels.provider.needs_setup())
            .then_some(levels.model.as_str())
    }

    pub(super) fn open_model_menu(&mut self, cx: &mut App) {
        if self.read_only() {
            return;
        }
        self.switch_panel(Panel::Session);
        self.model.update(cx, |f, cx| f.set(String::new(), cx));
        self.model_scroll.set_offset(Default::default());
        self.model_menu = true;
    }
    pub(super) fn switch_panel(&mut self, panel: Panel) {
        if panel != Panel::Session {
            self.composer.expanded = false;
        }
        self.close_pickers();
        self.model_cursor = None;
        let previous = self.panels.switch(panel);
        if previous == Panel::Patch && panel != Panel::Patch {
            self.patch = Default::default();
        }
    }

    pub(super) fn select_model(&mut self, model: String) {
        if !model.is_empty() && self.slash("model", model) {
            self.switch_panel(Panel::Session);
        }
    }

    pub(super) fn showing_restored_draft(&self, cx: &App) -> bool {
        self.showing_draft()
            && self.error().is_some()
            && self.composer.sent.is_empty()
            && (!self.composer.draft.read(cx).items.is_empty()
                || !self.composer.last.is_empty()
                    && self.composer.draft.read(cx).text == self.composer.last)
    }

    pub(super) fn can_restore(&self, cx: &App) -> bool {
        self.composer
            .sent
            .front()
            .is_some_and(|s| s.command.is_none())
            && !self.composer.draft.read(cx).importing()
            && self.composer.draft.read(cx).items.is_empty()
            && self.composer.draft.read(cx).text.is_empty()
    }

    pub(super) fn discard_submission(&mut self, cx: &mut App) {
        if self.idle() && self.can_restore(cx) {
            self.composer.sent.pop_front();
        }
    }

    pub(super) fn settle_submission(
        &mut self,
        failed: bool,
        messages: usize,
        failures: &[u64],
        cx: &mut App,
    ) {
        // Rejections before a turn starts and detached sessions only have a history count.
        let last = self.composer.sent.back().and_then(|s| s.command);
        self.composer.sent.retain_mut(|s| {
            let Some(command) = s.command.take() else {
                return true;
            };
            failures.contains(&command)
                || failed && failures.is_empty() && Some(command) == last && messages <= s.before
        });
        self.restore_submission(cx);
    }

    pub(super) fn restore_submission(&mut self, cx: &mut App) {
        if self.can_restore(cx)
            && let Some(Submission { draft, .. }) = self.composer.sent.pop_front()
        {
            self.composer.draft.update(cx, |f, cx| {
                f.set(draft.text, cx);
                f.items = draft.items;
            });
        }
    }

    // Before history catches up, the submitted draft supplies the sidebar title.
    pub(super) fn submission(&self) -> Option<u64> {
        self.composer.submission
    }

    pub(super) fn send(&mut self, cx: &mut App) {
        if self.read_only() || self.access_changed || self.reconnecting {
            return;
        }
        match self.panel() {
            Panel::Setup => self.submit_setup(cx),
            Panel::Session if self.feedback.replying.is_some() => {}
            Panel::Session if self.pending().is_some() => self.submit_answer(cx),
            Panel::Session => self.submit_message(cx),
            Panel::Providers | Panel::Files | Panel::Patch | Panel::Trace => {}
        }
    }

    pub(super) fn save_without_switching(&self) -> bool {
        self.in_settings() && self.active_model().is_some()
    }

    fn submit_setup(&mut self, cx: &App) {
        if self.setup.configuring
            || !self.frame.levels.phase.is_idle()
            || self
                .setup
                .fields()
                .iter()
                .any(|field| field.read(cx).composing())
        {
            return;
        }
        match self.setup.arguments(cx) {
            Ok(mut args) => {
                if self.save_without_switching() {
                    args.push_str(" activate=false");
                }
                self.setup.invalid = None;
                self.setup.configuring = self.slash("setup", args);
            }
            Err((key, field)) => {
                self.setup.invalid = Some(field.clone());
                self.feedback.local = Some(key.into());
            }
        }
    }

    pub(super) fn composer_field(&self) -> &Entity<Field> {
        if self.pending().is_some() {
            &self.prompt.answer
        } else {
            self.composer.input()
        }
    }

    pub(super) fn showing_draft(&self) -> bool {
        self.pending().is_none() && self.composer.edit.is_none()
    }

    pub(super) fn draft_placeholder(&self) -> Option<Key> {
        if let Some(p) = self.pending() {
            return (p.free && p.options.is_empty()).then_some(Key::AnswerText);
        }
        (self.showing_draft()
            && !self.read_only()
            && !self.access_changed
            && self.frame.levels.provider.needs_setup())
        .then_some(Key::DraftBeforeSetup)
    }

    pub(super) fn draft_needs_setup(&self, cx: &App) -> bool {
        if self.access_changed || !self.frame.levels.provider.needs_setup() {
            return false;
        }
        let field = self.composer.draft.read(cx);
        !field.items.is_empty()
            || self.has_initial_quote()
            || !matches!(
                field.text.split_whitespace().next(),
                Some(
                    "/watch"
                        | "/permissions"
                        | "/model"
                        | "/mode"
                        | "/plugins"
                        | "/agents"
                        | "/trace"
                        | "/usage"
                )
            )
    }

    pub(super) fn has_initial_quote(&self) -> bool {
        self.chat.origin.is_some()
            && self.frame.history.message_count == 0
            && self.composer.sent.is_empty()
    }

    pub(super) fn image_model_mismatch(&self, cx: &App) -> bool {
        if self.pending().is_some() || self.composer.input().read(cx).images().next().is_none() {
            return false;
        }
        let Some(model) = self.active_model() else {
            return false;
        };
        let active = oven_llm::ModelId::without_variant(model);
        self.frame
            .levels
            .models
            .iter()
            .any(|m| m.id == active && m.supports_vision == Some(false))
    }

    pub(super) fn can_submit_message(&self, cx: &App) -> bool {
        let draft = self.composer.draft.read(cx);
        if self.access_changed
            || self.reconnecting
            || self.composer.edit.is_some()
            || self.read_only()
            || !(self.frame.levels.phase.is_idle() || self.frame.levels.phase.is_active())
            || self.frame.pending.is_some()
            || draft.composing()
            || draft.importing()
            || (draft.items.is_empty() && draft.text.trim().is_empty())
        {
            return false;
        }
        !self.image_model_mismatch(cx)
            && (!self.frame.levels.phase.is_active() || !self.draft_needs_setup(cx))
    }

    fn queues_next_turn(&self) -> bool {
        self.frame.levels.phase.is_active()
            || self.frame.awaiting_turn
            || self.composer.submission.is_some()
            || !self.frame.queued_inputs.is_empty()
    }

    fn watch_args<'a>(&self, cx: &'a App) -> Option<&'a str> {
        let field = self.composer.draft.read(cx);
        (field.items.is_empty()
            && !self.has_initial_quote()
            && field.text.split_whitespace().next() == Some("/watch"))
        .then(|| field.text.trim_start()["/watch".len()..].trim())
    }

    pub(super) fn message_action(&self, side: bool, cx: &App) -> Option<(Key, bool)> {
        let running = self.frame.levels.phase.is_active() && !self.read_only();
        if self.pending().is_some() {
            return running.then_some((Key::Stop, true));
        }
        // Composition and attachment imports disable sending without turning
        // the same click into a cancellation.
        let draft = self.composer.draft.read(cx);
        if running
            && draft.text.is_empty()
            && draft.items.is_empty()
            && !draft.composing()
            && !draft.importing()
        {
            return Some((Key::Stop, true));
        }
        let enabled = self.can_submit_message(cx);
        let queued = (enabled || running)
            && self.queues_next_turn()
            && self.watch_args(cx).is_none()
            && (side || self.typed_command(cx).is_none());
        let label = if queued {
            Key::QueueNextTurn
        } else {
            Key::Send
        };
        Some((label, enabled))
    }

    fn submit_message(&mut self, cx: &mut App) {
        if !self.can_submit_message(cx) {
            return;
        }
        if self.draft_needs_setup(cx) {
            self.switch_panel(Panel::Providers);
            return;
        }
        if let Some(args) = self.watch_args(cx) {
            if !self.frame.levels.watch_available {
                self.local_error(Key::WatchDisabled);
            } else if !oven_app::valid_watch_args(args) {
                self.local_error(Key::WatchUsage);
            } else if self.slash("watch", args.to_owned()) {
                self.composer
                    .draft
                    .update(cx, |field, cx| field.set(String::new(), cx));
            }
            return;
        }
        let field = self.composer.draft.read(cx);
        let attachments = field.fragment(0..field.text.len());
        self.close_pickers();
        let origin = self
            .chat
            .origin
            .as_ref()
            .filter(|_| self.has_initial_quote());
        let owner = self
            .saved_id()
            .map(|key| (self.composer.draft.entity_id(), key));
        let (input, citations) = attachments.quoted_input(&self.root, owner, origin);
        let text = match &input {
            Input::Chat(text) | Input::Images { text, .. } => text.clone(),
            _ => unreachable!(),
        };
        let followup = self.queues_next_turn();
        let command = if followup {
            Command::Schedule {
                input,
                delivery: Delivery::NextTurn,
            }
        } else {
            Command::Submit { input }
        };
        if !self.command(command) {
            return;
        }
        self.track_submission(text, attachments, citations);
        if followup {
            self.show_followup(cx);
        }
        self.composer
            .draft
            .update(cx, |s, cx| s.set(String::new(), cx));
    }

    pub(super) fn track_submission(
        &mut self,
        text: String,
        attachments: Fragment,
        items: Vec<Citation>,
    ) {
        self.composer.expanded = false;
        let citations = (!items.is_empty()).then(|| Citations {
            items,
            text: text.clone(),
            segments: self.frame.archived_segments(),
            before: self.frame.history.message_count,
        });
        self.composer.last = text;
        self.composer.sent.push_back(Submission {
            command: Some(self.commands_sent),
            before: self.frame.history.message_count,
            draft: attachments,
            citations,
            arrival: Cell::new(Arrival::Pending),
        });
        self.composer.submission = Some(self.commands_sent);
        self.follow_latest();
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

        feedback.local = Some(Key::DraftSaveFailed.into());
        let incoming = Arc::new(Caption::from(Key::CredentialRejected));
        feedback.dismiss(Some(incoming.clone()));
        assert_eq!(feedback.visible(Some(&incoming)), Some(incoming.as_ref()));
        feedback.dismiss(Some(incoming.clone()));
        assert!(feedback.visible(Some(&incoming)).is_none());
    }
}
