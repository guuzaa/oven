use super::{Arrival, Session};
use crate::{
    model::{Block, Frame, ReturnedDraft, WaitingMessage},
    ui::input::inline::Fragment,
};
use gpui::App;
use oven_app::{AppPhase, Command, Delivery, Input, InputId, TurnId};
use std::{num::NonZeroU64, path::Path, sync::Arc};

impl Session {
    pub(super) fn show_followup(&mut self, cx: &mut App) {
        let Some(sent) = self.composer.sent.back() else {
            return;
        };
        let images = sent.draft.images().cloned().collect::<Vec<_>>();
        // Slash commands are classified by the worker. Only display their
        // public queue label, never their arguments (e.g. provider setup).
        if images.is_empty() && self.composer.last.trim_start().starts_with('/') {
            return;
        }
        let mut block = Block::with_images(self.composer.last.clone(), images);
        block.local_command = sent.command.and_then(NonZeroU64::new);
        sent.arrival.set(if cx.reduce_motion() {
            Arrival::Skipped
        } else {
            Arrival::Started(cx.background_executor().now())
        });
        let mut frame = self.frame.clone();
        Arc::make_mut(&mut frame.outbox.waiting).push(WaitingMessage {
            id: None,
            delivery: None,
            block: Arc::new(block),
        });
        self.refresh_transcript(&frame, cx);
        self.frame = frame;
        self.preview_sent(self.commands_sent, cx);
    }

    pub(in crate::desktop) fn delivery_turn(&self) -> Option<TurnId> {
        match self.frame.levels.phase {
            AppPhase::Running { turn_id } | AppPhase::Awaiting { turn_id }
                if !self.access_changed && !self.read_only() =>
            {
                Some(turn_id)
            }
            _ => None,
        }
    }

    pub(in crate::desktop) fn deliver_now(&mut self, id: InputId, turn_id: TurnId) {
        if self.delivery_turn() == Some(turn_id)
            && self
                .frame
                .outbox
                .waiting
                .iter()
                .any(|m| m.id == Some(id) && m.delivery == Some(Delivery::NextTurn))
        {
            self.command(Command::DeliverNow { id, turn_id });
        }
    }

    pub(in crate::desktop) fn withdraw(&mut self, id: InputId) {
        if self.frame.outbox.waiting.iter().any(|m| m.id == Some(id)) {
            self.command(Command::Withdraw { id });
        }
    }

    pub(super) fn apply_returns(&mut self, frame: &Frame, cx: &mut App) {
        if self.frame.commands_processed == frame.commands_processed {
            return;
        }
        for returned in frame.outbox.take_returns(frame.commands_processed) {
            let draft = match returned {
                ReturnedDraft::Local(n) => {
                    let Some(sent) = self
                        .composer
                        .sent
                        .iter()
                        .position(|s| s.command == Some(n))
                        .and_then(|i| self.composer.sent.remove(i))
                    else {
                        continue;
                    };
                    sent.draft
                }
                ReturnedDraft::Inherited(input) => recovered_input(input, &self.root),
            };
            self.composer.recalled.append_message(draft);
        }
        self.restore_recalled(cx);
    }

    pub(in crate::desktop) fn restore_recalled(&mut self, cx: &mut App) {
        if self.composer.recalled.text.is_empty() {
            return;
        }
        let field = self.composer.draft.read(cx);
        if field.composing() || field.importing() {
            return;
        }
        let mut data = std::mem::take(&mut self.composer.recalled);
        if !field.text.is_empty() {
            data.text.push_str("\n\n");
        }
        self.composer
            .draft
            .update(cx, |f, cx| f.insert_batch(0, data, cx));
    }
}

impl Fragment {
    fn append_message(&mut self, mut message: Self) {
        if self.text.is_empty() {
            *self = message;
            return;
        }
        self.text.push_str("\n\n");
        for item in &mut message.items {
            item.at += self.text.len();
        }
        self.text.push_str(&message.text);
        self.items.extend(message.items);
    }
}

// A writer can inherit a pending input from a different client. Use the
// actual withdrawal result, since a queue label omits attachments and args.
fn recovered_input(input: Input, root: &Path) -> Fragment {
    let text = match input {
        Input::Chat(text) => text,
        Input::Images { text, images } => {
            return Block::with_images(text, images).message_fragment(root);
        }
        Input::Edit { text, images, .. } => {
            return Block::with_images(text, images.unwrap_or_default()).message_fragment(root);
        }
        Input::Shell(command) => oven_app::display_shell_line(&command),
        Input::Slash { name, args } => format!("/{name} {args}").trim_end().to_owned(),
        Input::Rewind => return Fragment::default(),
    };
    Fragment {
        text,
        ..Default::default()
    }
}
