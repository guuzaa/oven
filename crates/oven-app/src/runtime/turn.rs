use std::sync::Arc;

use oven_agent::{CancellationToken, PendingInbox, TurnContext};
use oven_host::run_shell_command;
use oven_llm::Message;
use oven_proto::AGENT_TARGET;
use oven_proto::TurnId;

use crate::commands::CommandContext;
use crate::core::event::BusSink;
use crate::platform::shell;
use oven_proto::AppPhase;
use oven_proto::{AppEventKind, ShellEvent};

use super::Runtime;

const EMPTY_SHELL: &str = "empty shell command";

impl Runtime {
    /// Runs one turn: for `prompt`, or, when there is none, for the notices
    /// waiting in the inbox.
    pub(crate) async fn start_turn(&mut self, prompt: Option<String>) {
        let turn_id = TurnId::next();
        tracing::info!(
            target: AGENT_TARGET,
            turn_id = turn_id.0,
            mode = self.agent.mode().label(),
            model = %self.agent.model(),
            woken = prompt.is_none(),
            "turn started"
        );
        let cancel = CancellationToken::new();
        self.shared.begin_turn(turn_id, cancel.clone());
        let mut sink = BusSink::new(self.shared.events.clone(), self.agent.id(), turn_id);
        let mut ctx = TurnContext::new(turn_id, cancel.clone(), self.agent.selection())
            .with_policy(self.policy)
            .with_requests(self.shared.clone() as Arc<dyn oven_agent::RequestSink>)
            .with_inbox(self.shared.inbox() as Arc<dyn PendingInbox>);

        ctx.session_id = self.session.as_ref().map(|store| store.current_id());
        self.shared.events.emit_agent(
            self.agent.id(),
            turn_id,
            oven_proto::AgentEvent::Turn(oven_proto::TurnEvent::Context {
                session_id: ctx.session_id.clone(),
                model: self.agent.model().to_string(),
                parent: None,
            }),
        );
        let result = {
            let agent = &mut self.agent;
            let turn = async {
                match prompt {
                    Some(input) => agent.run(input, &ctx, &mut sink).await,
                    None => agent.resume(&ctx, &mut sink).await,
                }
            };
            tokio::pin!(turn);

            loop {
                tokio::select! {
                    biased;
                    () = self.shared.shutdown.cancelled() => {
                        self.shared.set_phase(AppPhase::ShuttingDown);
                        self.shared.subagents.shutdown();
                        cancel.cancel();
                        break turn.await;
                    }
                    Some(()) = self.wake_rx.recv() => self.shared.sync_subagents(),
                    res = &mut turn => break res,
                }
            }
        };
        // Only what waited through the failed turn is quieted: this runs as
        // the turn resolves, with no await in between, so a subagent that
        // finishes afterwards finds an idle agent and wakes it.
        if result.is_err() {
            self.shared.inbox().quiet();
        }
        self.shared.end_turn();

        if let Some(store) = &self.session {
            self.agent.ensure_session_meta(store.root.clone());
        }

        self.shared.sync_subagents();

        // A cancel keeps the prefix that finished (the prompt, completed
        // steps) and drops the step that was in flight. Persist that prefix
        // so the first turn of a session can still be resumed.
        //
        // Auto-compaction is armed first, so a cancel during the persist
        // still reaches the summary. Cancelling it drops only the summary:
        // the turn that just finished stays persisted, the same way a
        // cancelled turn keeps the steps that already completed.
        let cancelled = result.as_ref().is_err_and(|error| error.is_cancelled());
        let auto_compact = result.is_ok().then(|| self.arm_auto_compact()).flatten();
        if result.is_ok() || (cancelled && self.agent.history().len() != 0) {
            self.persist_turn().await;
        }

        self.sync_state();
        if let Some(cancel) = auto_compact {
            self.drive_compaction(cancel).await;
        } else if !self.shared.shutdown.is_cancelled() {
            self.shared.set_phase(AppPhase::Idle);
        }
    }

    pub(crate) async fn run_slash(&mut self, name: &str, args: &str) {
        let cx = &mut CommandContext::with_agent(&mut self.agent, &self.shared.subagents);
        match self.slash.run(cx, name, args) {
            Ok(outcome) => {
                tracing::info!(target: AGENT_TARGET, name, "slash command");
                self.apply_slash(outcome).await;
            }
            Err(e) => self.emit_error(e.to_string()),
        }
    }

    pub(crate) async fn run_shell(&mut self, command: String) {
        let turn_id = TurnId::next();
        tracing::info!(target: AGENT_TARGET, turn_id = turn_id.0, "shell started");
        let cancel = CancellationToken::new();
        self.shared.begin_turn(turn_id, cancel.clone());
        self.emit(AppEventKind::Shell(ShellEvent::Started {
            command: command.clone(),
        }));

        let root = self.root.clone();
        let run = run_shell_command(&command, &root, shell::HOST_SHELL_TIMEOUT, Some(&cancel));
        tokio::pin!(run);

        let result = loop {
            tokio::select! {
                biased;
                () = self.shared.shutdown.cancelled() => {
                    self.shared.set_phase(AppPhase::ShuttingDown);
                    cancel.cancel();
                    break run.await;
                }
                // A shell command holds the driver as much as a turn does,
                // so a subagent finishing still updates the registry here.
                Some(()) = self.wake_rx.recv() => self.shared.sync_subagents(),
                res = &mut run => break res,
            }
        };
        self.shared.end_turn();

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
        self.shared.set_phase(AppPhase::Idle);
    }

    pub(crate) fn reject_empty_shell(&self) {
        self.emit(AppEventKind::Notification {
            text: EMPTY_SHELL.into(),
        });
    }
}
