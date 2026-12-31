use std::sync::Arc;

use oven_agent::{CancellationToken, PendingInbox, TurnContext};
use oven_errors::{Code, Report};
use oven_host::run_shell_command;
use oven_llm::{Message, Role};
use oven_proto::AGENT_TARGET;
use oven_proto::TurnId;

use crate::commands::CommandContext;
use crate::core::event::BusSink;
use crate::platform::shell;

use oven_proto::{AppEventKind, HistoryChangeReason, ShellEvent};

use super::{Runtime, edit::Edit};

const EMPTY_SHELL: &str = "empty shell command";

impl Runtime {
    fn bind_turn_session(&self, ctx: &mut TurnContext) {
        if let Some(store) = &self.session {
            ctx.session_id = Some(store.current_id());
            if store.format_version() >= oven_proto::SESSION_FORMAT_VERSION {
                ctx.session_file = Some(store.current().path().into());
            }
        }
    }

    pub(super) async fn prepare_images(
        &mut self,
        text: &str,
        mut images: Vec<oven_llm::ImageRef>,
    ) -> Result<Vec<oven_llm::ImageRef>, Report> {
        crate::images::validate_attachments(&images)?;
        self.shared.check_vision()?;
        self.make_room(text, images.len()).await?;
        let bytes = images.iter().map(|i| i.bytes).sum::<usize>();
        self.agent
            .check_image_budget(bytes)
            .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
        let Some(store) = &self.session else {
            return Ok(images);
        };
        // An older writer must never encounter a new source variant in its file.
        let next = if store.format_version() < oven_proto::SESSION_FORMAT_VERSION {
            self.control
                .drive(Self::prepare_session(Some(store)))
                .await
                .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?
        } else {
            None
        };
        let session = next.clone().unwrap_or_else(|| store.current());
        let images = self
            .control
            .drive(tokio::task::spawn_blocking(move || {
                crate::images::save(session.path(), &mut images)?;
                Ok::<_, Report>(images)
            }))
            .await
            .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))??;
        if let Some(session) = next {
            let mut records = self
                .control
                .drive(store.current().load_records())
                .await
                .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
            if !matches!(records.first(), Some(oven_proto::Record::SessionMeta(_))) {
                records.insert(
                    0,
                    oven_proto::Record::SessionMeta(oven_proto::SessionMeta {
                        archive: None,
                        title: None,
                        root: store.root.clone(),
                        created_at: oven_host::now_ms(),
                        working_dir: None,
                        format_version: oven_proto::SESSION_FORMAT_VERSION,
                    }),
                );
            }
            for record in &mut records {
                if let oven_proto::Record::SessionMeta(meta) = record {
                    meta.format_version = oven_proto::SESSION_FORMAT_VERSION;
                }
            }
            self.control
                .drive(async {
                    store
                        .current()
                        .copy_history_assets(&session, &records)
                        .await?;
                    session.overwrite(&records).await
                })
                .await
                .map_err(|e| crate::errors::report(&e, Code::AttachmentFailed))?;
            self.switch_session(Some(session));
            store.set_title(crate::session::session_title(&records));
            store.mark_content(true);
            self.shared.notify(
                "Images continue in a new session. The original session is unchanged.".into(),
            );
        }
        Ok(images)
    }

    /// Runs one turn: for `prompt`, or, when there is none, for the notices
    /// waiting in the inbox.
    pub(crate) async fn start_turn(&mut self, prompt: Option<(String, Vec<oven_llm::ImageRef>)>) {
        self.start_with_instructions(TurnId::next(), prompt, String::new(), vec![], None, None)
            .await;
    }

    async fn change_baseline(&mut self) -> Option<super::turn_diff::Baseline> {
        // The Git baseline reads beyond the guarded workspace API.
        if !self.control.integrations() {
            return None;
        }
        self.control
            .drive(super::turn_diff::Baseline::start(
                &self.root,
                self.session.as_deref(),
            ))
            .await
    }

    pub(super) async fn start_with_instructions(
        &mut self,
        turn_id: TurnId,
        prompt: Option<(String, Vec<oven_llm::ImageRef>)>,
        instructions: String,
        prefer_tools: Vec<String>,
        command_owner: Option<Arc<super::plugins::Active>>,
        edit: Option<Edit>,
    ) {
        self.sync_selection();
        tracing::info!(
            target: AGENT_TARGET,
            turn_id = turn_id.0,
            mode = self.agent.mode().label(),
            model = %self.agent.model(),
            woken = prompt.is_none(),
            "turn started"
        );
        let cancel = CancellationToken::new();
        self.control.begin_turn(turn_id, cancel.clone());
        let mut sink = BusSink::new(self.shared.events.clone(), self.agent.id(), turn_id);
        let (requests, mut request_rx) = tokio::sync::mpsc::unbounded_channel();
        let mut ctx = TurnContext::new(turn_id, cancel.clone(), self.agent.selection())
            .with_policy(self.policy)
            .with_selection_updates(self.control.selection_updates())
            .with_inbox(self.shared.inbox() as Arc<dyn PendingInbox>);

        if !self.control.approvals.unattended && !self.control.approvals.disconnected {
            ctx = ctx.with_requests(Arc::new(requests));
        } else {
            ctx = ctx.with_principal(oven_proto::Principal::Automation);
        }
        let baseline = self.change_baseline().await;
        let has_command = command_owner.is_some();
        let hooks = if !self.control.integrations() {
            self.agent.set_extension_tools(Vec::new());
            None
        } else {
            self.plugins.prepare_turn(command_owner, &mut self.agent)
        };
        if let Some(h) = &hooks {
            ctx.hooks = Some(h.clone());
        }
        ctx.prefer_tools = prefer_tools.into();
        ctx.instructions = (!instructions.is_empty()).then(|| instructions.into());
        self.bind_turn_session(&mut ctx);
        let title = prompt
            .as_ref()
            .filter(|_| edit.is_none() && !has_command && ctx.instructions.is_none())
            .and_then(|(text, _)| self.prepare_title(text, &mut ctx));
        self.shared.events.emit_agent(
            self.agent.id(),
            turn_id,
            oven_proto::AgentEvent::Turn(oven_proto::TurnEvent::Context {
                session_id: ctx.session_id.clone(),
                model: self.agent.model().to_string(),
                parent: None,
            }),
        );
        let start = self.agent.history().len();
        let result = {
            let agent = &mut self.agent;
            let turn = async {
                match prompt {
                    Some((input, images)) if images.is_empty() => {
                        agent.run(input, &ctx, &mut sink).await
                    }
                    Some((text, images)) => agent.run_images(text, images, &ctx, &mut sink).await,
                    None => agent.resume(&ctx, &mut sink).await,
                }
            };
            tokio::pin!(turn);

            loop {
                tokio::select! {
                    biased;
                    () = self.shared.shutdown.cancelled() => {
                        self.control.shutting_down();
                        self.shared.subagents.shutdown();
                        cancel.cancel();
                        break turn.await;
                    }
                    () = self.control.next() => {}
                    Some((id, request)) = request_rx.recv() => {
                        self.control.submit(id, request);
                    }
                    Some(()) = self.wake_rx.recv() => self.control.sync_subagents(),
                    res = &mut turn => break res,
                }
            }
        };
        // Only what waited through the failed turn is quieted: this runs as
        // the turn resolves, with no await in between, so a subagent that
        // finishes afterwards finds an idle agent and wakes it.
        self.shared.inbox().finish(result.is_err());
        self.control.end_turn();
        if has_command {
            self.agent.set_extension_tools(self.plugins.tools(None));
        }
        self.retire_stopped_plugins();
        self.plugins.release_turn();
        self.shared
            .state
            .send_if_modified(oven_proto::AppState::clear_plugin_status);

        if let Some(store) = &self.session {
            self.agent.ensure_session_meta(store.root.clone());
        }

        self.control.sync_subagents();

        // A cancel keeps the prefix that finished (the prompt, completed
        // steps) and drops the step that was in flight. Persist that prefix
        // so the first turn of a session can still be resumed.
        //
        // Auto-compaction is armed first, so a cancel during the persist
        // still reaches the summary. Cancelling it drops only the summary:
        // the turn that just finished stays persisted, the same way a
        // cancelled turn keeps the steps that already completed.
        let keep_prefix = result.as_ref().is_err_and(|error| {
            error.is_cancelled()
                || sink.appended_user
                || self
                    .agent
                    .history()
                    .skip(start)
                    .any(|message| message.role == Role::Tool)
                || hooks.is_some_and(|h| h.aborted() || error.code == Code::IterationLimit)
        });
        self.sync_selection();
        let mut auto_compact = result.is_ok().then(|| self.arm_auto_compact()).flatten();
        let editing = edit.is_some();
        let commit = result.is_ok() || keep_prefix && self.agent.history().len() > start;
        if commit
            && self.control.integrations()
            && self.agent.history().len() > start
            && let Some(baseline) = baseline
        {
            let session = self.session.as_ref().map(|s| s.current().path().to_owned());
            let changes = self
                .control
                .drive(baseline.complete(&self.root, session, self.agent.history().skip(start)))
                .await;
            self.agent.record_changes(changes);
        }
        if let Some(edit) = edit {
            if !self.finish_edit(edit, commit).await {
                auto_compact = None;
            }
        } else if commit {
            if result.is_ok()
                && let Some(title) = &title
            {
                title.save_native(self, &ctx);
            }
            self.persist_turn().await;
        }

        self.sync_state();
        if result.is_ok()
            && let Some(title) = title
        {
            title.generate(self);
        }
        if editing {
            // Readers rebuild from the final edit or the restored original history.
            self.emit_history_changed(HistoryChangeReason::Rewound);
        }
        if let Some(cancel) = auto_compact {
            self.compact_standalone(cancel).await;
        } else if !self.shared.shutdown.is_cancelled() {
            self.control.settle();
        }
    }

    pub(crate) async fn run_slash(&mut self, name: &str, args: &str) {
        self.sync_selection();
        let cx = &mut CommandContext::with_agent(&mut self.agent, &self.shared.subagents);
        match self.shared.slash.run(cx, name, args) {
            Ok(outcome) => {
                tracing::info!(target: AGENT_TARGET, name, "slash command");
                self.apply_slash(outcome).await;
            }
            Err(e) => self.emit_error(crate::errors::report(&e, Code::RequestFailed)),
        }
    }

    pub(crate) async fn run_shell(&mut self, command: String) {
        let turn_id = TurnId::next();
        tracing::info!(target: AGENT_TARGET, turn_id = turn_id.0, "shell started");
        let cancel = CancellationToken::new();
        self.control.begin_turn(turn_id, cancel.clone());
        self.emit(AppEventKind::Shell(ShellEvent::Started {
            command: command.clone(),
        }));

        let root = self.root.clone();
        tracing::info!(principal = ?oven_proto::Principal::ManualShell, "manual host command");
        let run = run_shell_command(&command, &root, shell::HOST_SHELL_TIMEOUT, Some(&cancel));
        tokio::pin!(run);

        let result = loop {
            tokio::select! {
                biased;
                () = self.shared.shutdown.cancelled() => {
                    self.control.shutting_down();
                    cancel.cancel();
                    break run.await;
                }
                () = self.control.next() => {},
                // A shell command holds the driver as much as a turn does,
                // so a subagent finishing still updates the registry here.
                Some(()) = self.wake_rx.recv() => self.control.sync_subagents(),
                res = &mut run => break res,
            }
        };
        self.shared.inbox().finish(false);
        self.control.end_turn();

        if let Some(store) = &self.session {
            self.agent.ensure_session_meta(store.root.clone());
        }

        let shell = shell::commit_shell(&command, result);
        match &shell.error {
            None => {
                let exit_code = shell.exit_code.unwrap_or(0);
                tracing::info!(target: AGENT_TARGET, exit_code, "shell finished");
                self.emit(AppEventKind::Shell(ShellEvent::Finished {
                    command: command.clone(),
                    output: shell.output.clone(),
                    exit_code,
                }));
            }
            Some(error) => {
                tracing::warn!(target: AGENT_TARGET, error = %error, "shell failed");
                self.emit(AppEventKind::Shell(ShellEvent::Failed {
                    command: command.clone(),
                    error: error.clone(),
                    output: shell.output.clone(),
                }));
            }
        }

        self.agent
            .push_history(Message::user_text(shell.to_string()));
        self.persist_turn().await;
        self.sync_state();
        self.control.settle();
    }

    pub(crate) fn reject_empty_shell(&self) {
        self.emit(AppEventKind::Notification {
            text: EMPTY_SHELL.into(),
        });
    }
}
