use super::{Runtime, record_recent_path, should_persist_todos};
use crate::core::session::Session;
use oven_agent::History;
use oven_errors::{Code, Report};
use oven_proto::{HistoryChangeReason, Record, TodoList, TurnId};

pub(super) struct Edit {
    original: History,
    todos: TodoList,
}

impl Runtime {
    pub(super) async fn edit_prompt(
        &mut self,
        index: usize,
        timestamp: u64,
        history_len: usize,
        question: Option<String>,
        text: String,
        images: Option<Vec<oven_llm::ImageRef>>,
    ) -> Result<(), Report> {
        self.control.reset_grants();
        let Some((message, _, _)) = self
            .agent
            .history_timed()
            .nth(index)
            .filter(|(_, time, _)| *time == timestamp)
            .filter(|_| self.agent.history().len() == history_len)
        else {
            return Err(Report::new(
                Code::BranchMissing,
                "Conversation changed. Reopen the message to edit it.",
            ));
        };
        let images = images.unwrap_or_else(|| message.image_refs().cloned().collect());
        if images.is_empty() && text.trim().is_empty() {
            return Err(Report::new(Code::BranchMissing, "Edited message is empty."));
        }
        if !images.is_empty() {
            self.shared.check_vision()?;
        }
        self.sync_selection();
        let mut records = self.agent.history_records();
        Session::retain_prefix(&mut records, index, question)
            .map_err(|e| crate::errors::report(&e, Code::BranchMissing))?;
        let prefix = records.iter().filter_map(|r| match r {
            Record::Message { message, .. } => Some(message),
            _ => None,
        });
        if self
            .agent
            .needs_compaction(&text, images.len(), prefix.clone())?
        {
            return Err(Report::new(
                Code::MessageTooLong,
                "Edited conversation exceeds the model context window. Shorten the message or edit an earlier turn.",
            ));
        }
        let todos = TodoList::from_history(prefix).unwrap_or_default();
        if let Some(store) = &self.session {
            store.cancel_title();
        }
        let mut next = History::new();
        next.set_messages_with_records(records);
        let edit = Edit {
            original: self.agent.replace_history(next),
            todos: self.agent.todos().clone(),
        };
        self.agent.set_todos(todos);
        self.sync_state();
        self.emit_history_changed(HistoryChangeReason::Rewound);
        self.start_with_instructions(
            TurnId::next(),
            Some((text, images)),
            String::new(),
            vec![],
            None,
            Some(edit),
        )
        .await;
        Ok(())
    }

    // Leave the original file intact while the first request is in flight.
    // A later failure can follow real tool effects, so keep completed steps.
    pub(super) async fn finish_edit(&mut self, edit: Edit, commit: bool) -> bool {
        let count = self.agent.history().len();
        if commit {
            let Some(store) = &self.session else {
                return true;
            };
            let mut saved = self.agent.history_records();
            if should_persist_todos(self.agent.todos(), self.agent.todo_written_this_turn()) {
                saved.push(Record::TodoList {
                    timestamp: oven_host::now_ms(),
                    items: self.agent.todos().items.clone(),
                });
            }
            match self.control.drive(store.overwrite(saved)).await {
                Ok(()) => {
                    store.mark_content(true);
                    self.persisted_rev = self.agent.history_revision();
                    self.persisted_messages = count;
                    if let Err(error) = self.control.drive(record_recent_path(store)).await {
                        self.emit_error(crate::errors::report(&error, Code::SessionSaveFailed));
                    }
                    self.save_session_plugins().await;
                    return true;
                }
                Err(error) => {
                    self.emit_error(crate::errors::report(&error, Code::SessionSaveFailed))
                }
            }
        }
        self.agent.replace_history(edit.original);
        self.agent.set_todos(edit.todos);
        self.persisted_rev = self.agent.history_revision();
        false
    }
}
