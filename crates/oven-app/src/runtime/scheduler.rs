//! All accepted inputs remain here until claimed once by a step, the next
//! turn, or a withdrawal. Background notices participate only in step delivery.
use super::watches::Watches;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use super::snapshot::Publisher;
use async_trait::async_trait;
use oven_agent::{PendingInbox, PendingInput};
use oven_proto::{Delivery, Input, InputId, QueuedInput, QueuedInputView};
use tokio::sync::{Notify, watch};

#[derive(Debug)]
pub(crate) struct Scheduler {
    pub(crate) watches: Arc<Watches>,
    items: Mutex<Queue>,
    waiting: watch::Sender<bool>,
    steering: Notify,
    state: OnceLock<Publisher>,
}

#[derive(Debug, PartialEq, Eq)]
enum Timing {
    NextTurn,
    AfterTools,
    Now,
}

#[derive(Debug)]
enum Entry {
    Input {
        queued: QueuedInput,
        deferred: bool,
        timing: Timing,
        paused: bool,
    },
    Notice(String),
    Watch(String),
}

#[derive(Debug, Default)]
struct Queue {
    entries: VecDeque<Entry>,
    chats: usize,
    wakes: bool,
    watch_wakes: bool,
}

impl Default for Scheduler {
    fn default() -> Self {
        Self {
            watches: Arc::default(),
            items: Mutex::default(),
            waiting: watch::Sender::new(false),
            steering: Notify::new(),
            state: OnceLock::new(),
        }
    }
}

impl Scheduler {
    pub(super) fn attach(&self, state: Publisher) {
        self.state.set(state).expect("one runtime per scheduler");
    }
    fn publish(&self, items: &Queue) {
        let Some(state) = self.state.get() else {
            return;
        };
        let views = items
            .entries
            .iter()
            .filter_map(|entry| {
                let Entry::Input {
                    queued,
                    deferred,
                    paused,
                    timing,
                } = entry
                else {
                    return None;
                };
                let label = match &queued.input {
                    Input::Chat(text) | Input::Edit { text, .. } => text.clone(),
                    Input::Images { text, images } => format!("[{} image(s)] {text}", images.len()),
                    Input::Slash { name, .. } => format!("/{name}"),
                    Input::Shell(command) => format!("! {command}"),
                    Input::Rewind => return None,
                };
                Some(QueuedInputView {
                    id: queued.id,
                    label,
                    delivery: (*deferred && !paused && matches!(queued.input, Input::Chat(_)))
                        .then_some(match timing {
                            Timing::NextTurn => Delivery::NextTurn,
                            Timing::AfterTools | Timing::Now => Delivery::CurrentTurn,
                        }),
                    // Both clients offer withdrawal on deferred rows. A direct
                    // submission can become one when Native control changes.
                    deferred: *deferred
                        || (*paused && super::plugins::disable_id(&queued.input).is_none()),
                })
            })
            .collect();
        state.send_modify(|s| s.queued_inputs = std::sync::Arc::new(views));
    }

    /// Unconsumed chats retain their original place among next-turn submissions.
    pub(super) fn finish(&self, failed: bool) {
        let mut items = self.items();
        if failed {
            items.wakes = false;
            items.watch_wakes = false;
        }
        if items.chats > 0 {
            for entry in &mut items.entries {
                if let Entry::Input { timing, .. } = entry {
                    *timing = Timing::NextTurn;
                }
            }
            items.chats = 0;
            self.waiting.send_replace(false);
            self.publish(&items);
        }
    }

    pub(super) fn schedule(&self, queued: QueuedInput, current: bool, deferred: bool) {
        let mut items = self.items();
        let parked = current && matches!(queued.input, Input::Chat(_));
        items.entries.push_back(Entry::Input {
            queued,
            deferred,
            timing: if parked {
                Timing::AfterTools
            } else {
                Timing::NextTurn
            },
            paused: false,
        });
        if parked {
            self.park_chat(&mut items);
        }
        self.publish(&items);
    }

    fn park_chat(&self, items: &mut Queue) {
        items.chats += 1;
        if items.chats == 1 {
            self.waiting.send_replace(true);
        }
    }

    pub(super) fn deliver_now(&self, id: InputId) -> bool {
        let mut items = self.items();
        for entry in &mut items.entries {
            let Entry::Input {
                queued,
                deferred: true,
                timing,
                paused: false,
            } = entry
            else {
                continue;
            };
            if queued.id != id || !matches!(queued.input, Input::Chat(_)) {
                continue;
            }
            if *timing == Timing::NextTurn {
                *timing = Timing::Now;
                self.park_chat(&mut items);
                self.publish(&items);
                self.steering.notify_one();
            }
            return true;
        }
        false
    }

    /// Keep stale submissions visible and withdrawable without executing
    /// them in a new controller's turn.
    pub(super) fn pause(&self) -> bool {
        let mut items = self.items();
        let mut changed = false;
        for entry in &mut items.entries {
            if let Entry::Input { timing, paused, .. } = entry {
                changed |= !*paused;
                *timing = Timing::NextTurn;
                *paused = true;
            }
        }
        items.chats = 0;
        self.waiting.send_replace(false);
        if changed {
            self.publish(&items);
        }
        changed
    }

    pub(super) fn has_input(&self) -> bool {
        self.items()
            .entries
            .iter()
            .any(|entry| matches!(entry, Entry::Input { paused: false, .. }))
    }

    pub(super) fn pop(&self) -> Option<(QueuedInput, bool)> {
        let mut items = self.items();
        let index = items
            .entries
            .iter()
            .position(|entry| matches!(entry, Entry::Input { paused: false, .. }))?;
        let Entry::Input {
            queued, deferred, ..
        } = items.entries.remove(index)?
        else {
            unreachable!()
        };
        self.publish(&items);
        Some((queued, deferred))
    }

    pub(crate) fn withdraw(&self, id: InputId) -> Option<Input> {
        let mut items = self.items();
        let index = items
            .entries
            .iter()
            .position(|entry| matches!(entry,Entry::Input{queued,..} if queued.id==id))?;
        // A disable already cancelled callbacks at dispatch. Keep its cleanup queued.
        if let Entry::Input { queued, .. } = &items.entries[index]
            && super::plugins::disable_id(&queued.input).is_some()
        {
            return None;
        }
        let Entry::Input { queued, timing, .. } = items.entries.remove(index)? else {
            unreachable!()
        };
        if timing != Timing::NextTurn {
            items.chats -= 1;
            if items.chats == 0 {
                self.waiting.send_replace(false);
            }
        }
        self.publish(&items);
        Some(queued.input)
    }

    fn drain(&self, immediate_only: bool) -> Vec<PendingInput> {
        let mut items = self.items();
        let mut taken = Vec::new();
        let mut chats = 0;
        items.entries.retain_mut(|entry| {
            let input = match entry {
                Entry::Notice(text) if !immediate_only => PendingInput::Notice {
                    text: std::mem::take(text),
                },
                Entry::Watch(text) if !immediate_only => PendingInput::Watch {
                    text: std::mem::take(text),
                },
                Entry::Input {
                    queued:
                        QueuedInput {
                            id,
                            input: Input::Chat(text),
                            ..
                        },
                    timing,
                    ..
                } if *timing == Timing::Now
                    || (!immediate_only && *timing == Timing::AfterTools) =>
                {
                    chats += 1;
                    PendingInput::User {
                        id: *id,
                        text: std::mem::take(text),
                    }
                }
                _ => return true,
            };
            taken.push(input);
            false
        });
        if !immediate_only {
            items.wakes = false;
            items.watch_wakes = false;
        }
        if chats > 0 {
            items.chats -= chats;
            if items.chats == 0 {
                self.waiting.send_replace(false);
            }
            self.publish(&items);
        }
        taken
    }

    pub(crate) fn unsent(&self) -> usize {
        self.items()
            .entries
            .iter()
            .filter(|entry| matches!(entry,Entry::Input{queued,..} if queued.input.is_prompt()))
            .count()
    }

    pub(crate) fn push_notice(&self, text: String, wake: bool) {
        let mut items = self.items();
        items.entries.push_back(Entry::Notice(text));
        items.wakes |= wake;
    }
    #[cfg(test)]
    pub(crate) fn wants_wake(&self) -> bool {
        self.should_wake(true)
    }
    pub(super) fn should_wake(&self, wake_subagents: bool) -> bool {
        let queue = self.items();
        (wake_subagents && queue.wakes) || queue.watch_wakes
    }
    pub(super) fn push_watch(&self, text: String) {
        let mut items = self.items();
        items.entries.push_back(Entry::Watch(text));
        items.watch_wakes = true;
    }
    pub(super) fn clear_watch_notices(&self) {
        let mut items = self.items();
        items
            .entries
            .retain(|item| !matches!(item, Entry::Watch(_)));
        items.watch_wakes = false;
    }
    fn items(&self) -> MutexGuard<'_, Queue> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }

    #[cfg(test)]
    pub(crate) fn push_chat(&self, text: String) -> InputId {
        let queued = QueuedInput::new(Input::Chat(text));
        let id = queued.id;
        self.schedule(queued, true, true);
        id
    }
}

#[async_trait]
impl PendingInbox for Scheduler {
    fn take_watch_notices(&self) -> Vec<String> {
        let mut items = self.items();
        let mut notices = Vec::new();
        items.entries.retain_mut(|item| {
            if let Entry::Watch(text) = item {
                notices.push(std::mem::take(text));
                return false;
            }
            true
        });
        items.watch_wakes = false;
        notices
    }

    fn take(&self) -> Vec<PendingInput> {
        self.drain(false)
    }

    async fn take_steering(&self) -> Vec<PendingInput> {
        loop {
            self.steering.notified().await;
            // A withdrawal, handoff or tool boundary can beat the wakeup.
            let inputs = self.drain(true);
            if !inputs.is_empty() {
                return inputs;
            }
        }
    }

    async fn user_waiting(&self) {
        let mut chats = self.waiting.subscribe();
        // A closed channel is nobody writing, not somebody who wrote: a
        // caller that took it for a chat would stop waiting on a subagent
        // for no one.
        if chats.wait_for(|waiting| *waiting).await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOTICE: &str = "explore#1: done · 3 steps, 6 tool calls · 1040 tokens · 32.4s";

    const CHAT: &str = "hello";

    #[test]
    fn next_turn_inputs_keep_order_and_only_unsent_prompts_count() {
        let inbox = Scheduler::default();
        let inputs = [
            Input::Chat("one".into()),
            Input::Rewind,
            Input::Chat("two".into()),
        ];
        for input in &inputs {
            inbox.schedule(QueuedInput::new(input.clone()), false, false);
        }
        assert_eq!(inbox.unsent(), 2);
        for (input, remaining) in inputs.into_iter().zip([1, 1, 0]) {
            assert_eq!(inbox.pop().unwrap().0.input, input);
            assert_eq!(inbox.unsent(), remaining);
        }
        assert!(!inbox.has_input());
    }

    #[test]
    fn a_take_empties_the_inbox() {
        let inbox = Scheduler::default();
        inbox.push_chat(CHAT.into());
        inbox.push_notice(NOTICE.into(), true);
        assert_eq!(inbox.take().len(), 2);
        assert!(inbox.take().is_empty(), "a second take has nothing left");
        assert!(!inbox.wants_wake(), "a taken notice wakes nobody");
    }

    #[test]
    fn only_a_waking_notice_wants_a_wake() {
        let inbox = Scheduler::default();
        inbox.push_notice(NOTICE.into(), false);
        assert!(!inbox.wants_wake());
        inbox.push_notice(NOTICE.into(), true);
        assert!(inbox.wants_wake());
    }

    #[test]
    fn a_quieted_notice_stays_for_the_next_turn() {
        let inbox = Scheduler::default();
        inbox.push_notice(NOTICE.into(), true);
        inbox.finish(true);
        assert!(!inbox.wants_wake());
        assert_eq!(inbox.take().len(), 1);
    }

    #[tokio::test]
    async fn a_parked_chat_tells_whoever_waits_for_the_user() {
        let inbox = Scheduler::default();
        let mut waiting = Box::pin(inbox.user_waiting());
        assert!(
            futures::poll!(waiting.as_mut()).is_pending(),
            "nobody has written yet"
        );
        inbox.push_notice(NOTICE.into(), true);
        assert!(
            futures::poll!(waiting.as_mut()).is_pending(),
            "a notice is not the user"
        );
        inbox.push_chat(CHAT.into());
        waiting.await;
    }

    #[tokio::test]
    async fn a_chat_taken_back_no_longer_waits() {
        let inbox = Scheduler::default();
        let id = inbox.push_chat(CHAT.into());
        assert_eq!(inbox.withdraw(id), Some(Input::Chat(CHAT.into())));
        let mut waiting = Box::pin(inbox.user_waiting());
        assert!(futures::poll!(waiting.as_mut()).is_pending());

        inbox.push_chat(CHAT.into());
        inbox.take();
        let mut waiting = Box::pin(inbox.user_waiting());
        assert!(
            futures::poll!(waiting.as_mut()).is_pending(),
            "the turn took it"
        );
    }

    #[test]
    fn identical_chats_can_be_withdrawn_independently() {
        let inbox = Scheduler::default();
        let first = inbox.push_chat(CHAT.into());
        inbox.push_notice(NOTICE.into(), true);
        let second = inbox.push_chat(CHAT.into());
        assert_eq!(inbox.withdraw(first), Some(Input::Chat(CHAT.into())));
        assert!(inbox.withdraw(first).is_none());
        assert_eq!(
            inbox.take(),
            [
                PendingInput::Notice {
                    text: NOTICE.into()
                },
                PendingInput::User {
                    id: second,
                    text: CHAT.into()
                }
            ]
        );
        assert!(inbox.withdraw(second).is_none());
    }

    #[test]
    fn deliver_now_only_moves_the_selected_chat_and_never_reorders_fallbacks() {
        let inbox = Scheduler::default();
        let chat = || QueuedInput::new(Input::Chat(CHAT.into()));
        let first = chat();
        let second = chat();
        let third = chat();
        for q in [&first, &second, &third] {
            inbox.schedule(q.clone(), false, true);
        }
        assert!(inbox.deliver_now(second.id));
        assert!(*inbox.waiting.borrow());
        assert_eq!(
            inbox.take(),
            [PendingInput::User {
                id: second.id,
                text: CHAT.into()
            }]
        );
        assert!(!inbox.deliver_now(second.id));
        assert!(inbox.deliver_now(third.id));
        inbox.finish(false);
        assert!(inbox.take().is_empty());
        assert_eq!(inbox.pop(), Some((first, true)));
        assert_eq!(inbox.pop(), Some((third, true)));
        assert!(!*inbox.waiting.borrow());
    }

    #[test]
    fn deliver_now_leaves_direct_paused_and_non_chat_inputs_alone() {
        let inbox = Scheduler::default();
        let paused = QueuedInput::new(Input::Chat(CHAT.into()));
        inbox.schedule(paused.clone(), false, true);
        inbox.pause();
        assert!(!inbox.deliver_now(paused.id));
        for (input, deferred) in [
            (Input::Chat(CHAT.into()), false),
            (
                Input::Images {
                    text: CHAT.into(),
                    images: vec![],
                },
                true,
            ),
            (Input::Shell(CHAT.into()), true),
        ] {
            let queued = QueuedInput::new(input);
            inbox.schedule(queued.clone(), false, deferred);
            assert!(!inbox.deliver_now(queued.id));
            assert_eq!(inbox.withdraw(queued.id), Some(queued.input));
        }
        assert!(inbox.take().is_empty());
    }

    #[tokio::test]
    async fn immediate_delivery_claims_only_promoted_chats_in_order() {
        let inbox = Scheduler::default();
        let queued = || {
            let input = QueuedInput::new(Input::Chat(CHAT.into()));
            let id = input.id;
            inbox.schedule(input, false, true);
            id
        };
        let first = queued();
        let parked = inbox.push_chat(CHAT.into());
        inbox.push_notice(NOTICE.into(), true);
        inbox.push_watch("changed".into());
        let untouched = queued();
        let last = queued();
        let mut steering = Box::pin(inbox.take_steering());
        assert!(futures::poll!(steering.as_mut()).is_pending());
        assert!(inbox.deliver_now(last));
        assert!(inbox.deliver_now(first));
        assert!(inbox.deliver_now(first));
        let chat = |id| PendingInput::User {
            id,
            text: CHAT.into(),
        };
        assert_eq!(steering.await, [chat(first), chat(last)]);
        assert!(inbox.wants_wake());
        assert!(*inbox.waiting.borrow());
        assert_eq!(
            inbox.take(),
            [
                chat(parked),
                PendingInput::Notice {
                    text: NOTICE.into()
                },
                PendingInput::Watch {
                    text: "changed".into()
                },
            ]
        );
        assert_eq!(inbox.pop().unwrap().0.id, untouched);
        assert!(!*inbox.waiting.borrow());
    }

    #[tokio::test]
    async fn a_stale_wakeup_never_interrupts_a_model_request() {
        let inbox = Scheduler::default();
        for operation in ["withdraw", "handoff", "finish", "tools"] {
            let input = QueuedInput::new(Input::Chat(CHAT.into()));
            let id = input.id;
            inbox.schedule(input, false, true);
            assert!(inbox.deliver_now(id));
            match operation {
                "withdraw" => assert!(inbox.withdraw(id).is_some()),
                "handoff" => assert!(inbox.pause()),
                "finish" => inbox.finish(false),
                _ => assert_eq!(inbox.take().len(), 1),
            }
            assert!(futures::poll!(Box::pin(inbox.take_steering())).is_pending());
        }
    }

    #[test]
    fn a_notice_keeps_its_shape() {
        let inbox = Scheduler::default();
        inbox.push_notice(NOTICE.into(), true);
        let taken = inbox.take();
        assert!(
            matches!(taken.as_slice(), [PendingInput::Notice { text }] if text == NOTICE),
            "{taken:?}"
        );
    }

    #[test]
    fn only_the_first_and_last_chat_change_waiting() {
        let inbox = Scheduler::default();
        let mut waiting = inbox.waiting.subscribe();
        let first = inbox.push_chat(CHAT.into());
        assert!(*waiting.borrow_and_update());
        inbox.push_notice(NOTICE.into(), true);
        let id = inbox.push_chat(CHAT.into());
        assert_eq!(inbox.withdraw(id), Some(Input::Chat(CHAT.into())));
        assert!(!waiting.has_changed().unwrap());
        assert!(inbox.withdraw(first).is_some());
        assert!(!*waiting.borrow_and_update());
        assert!(inbox.wants_wake());
        assert_eq!(inbox.take().len(), 1);
        assert!(!inbox.wants_wake());
    }

    #[test]
    fn controller_handoff_keeps_old_inputs_withdrawable_and_out_of_future_turns() {
        let inbox = Scheduler::default();
        let first = inbox.push_chat(CHAT.into());
        let second = QueuedInput::new(Input::Chat("second".into()));
        inbox.schedule(second.clone(), false, true);
        assert!(inbox.pause());
        assert!(!inbox.has_input());
        assert!(inbox.take().is_empty());
        let fresh = QueuedInput::new(Input::Chat("fresh".into()));
        inbox.schedule(fresh.clone(), false, true);
        assert_eq!(inbox.pop(), Some((fresh, true)));
        assert!(inbox.pop().is_none());
        assert_eq!(inbox.withdraw(first), Some(Input::Chat(CHAT.into())));
        assert_eq!(inbox.withdraw(second.id), Some(second.input));
    }

    #[test]
    #[ignore = "manual timing of burst input and wake checks"]
    fn bench_event_loop_inbox() {
        for count in [100, 1_000, 10_000] {
            let mut samples = Vec::new();
            for _ in 0..7 {
                let inbox = Scheduler::default();
                let start = std::time::Instant::now();
                for _ in 0..count {
                    inbox.push_chat("queued".into());
                    assert!(!inbox.wants_wake());
                }
                samples.push(start.elapsed());
                assert_eq!(inbox.take().len(), count);
            }
            samples.sort();
            eprintln!("{count} queued chats + wake checks: {:?}", samples[3]);
        }
    }
}
