use crate::{desktop::Session, model::Frame};
use gpui::{App, FollowMode, ListOffset, ListState, Pixels, Size, px};
use std::{cell::Cell, rc::Rc, time::Duration};

const WAITING_SHARE: f32 = 0.30;
const SEND_PREVIEW: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, Default)]
enum Target {
    #[default]
    Tail,
    Preview {
        command: u64,
        output: bool,
    },
    Reply(ListOffset),
    Manual,
}

#[derive(Clone, Default)]
pub(in crate::desktop) struct ReplyFollow(Rc<Cell<Target>>);

impl ReplyFollow {
    pub fn new(frame: &Frame, list: &ListState) -> Self {
        let follow = Self::default();
        if !frame.outbox.waiting.is_empty() && frame.levels.phase.is_active() {
            follow.remember(list);
        }
        follow
    }

    pub fn active(&self, list: &ListState) -> bool {
        let Target::Reply(top) = self.0.get() else {
            return false;
        };
        if top == list.logical_scroll_top() {
            return true;
        }
        // A jump to a selection or outline marker bypasses the wheel handler.
        self.pause();
        false
    }

    pub(super) fn pause(&self) {
        self.0.set(Target::Manual);
    }

    pub(super) fn remember(&self, list: &ListState) {
        self.0.set(Target::Reply(list.logical_scroll_top()));
    }
}

impl Session {
    pub(in crate::desktop) fn pause_reply_follow(&self) {
        if !self.frame.outbox.waiting.is_empty() {
            self.reply_follow.pause();
        }
    }

    pub(in crate::desktop) fn follow_latest(&self) {
        self.reply_follow.0.set(Target::Tail);
        self.reading.glass.hidden_waiting.set(0);
        self.list.set_follow_mode(FollowMode::Tail);
    }

    pub(in crate::desktop) fn preview_sent(&self, command: u64, cx: &mut App) {
        let follow = self.reply_follow.clone();
        follow.0.set(Target::Preview {
            command,
            output: false,
        });
        let list = self.list.clone();
        let view = self.transcript.downgrade();
        let timer = cx.background_executor().timer(SEND_PREVIEW);
        cx.spawn(async move |cx| {
            timer.await;
            if let Target::Preview {
                command: latest,
                output,
            } = follow.0.get()
                && latest == command
            {
                follow.0.set(Target::Tail);
                if output && list.is_following_tail() {
                    follow.remember(&list);
                    let _ = view.update(cx, |_, cx| cx.notify());
                }
            }
        })
        .detach();
    }

    pub(in crate::desktop) fn follow_output(&self, frame: &Frame, following: bool, output: bool) {
        if frame.outbox.waiting.is_empty() || frame.levels.phase.is_idle() {
            if following {
                self.follow_latest();
            } else {
                self.reply_follow.0.set(Target::Tail);
            }
        } else if following {
            self.reply_follow.remember(&self.list);
        } else if output && self.list.is_following_tail() {
            match self.reply_follow.0.get() {
                Target::Tail => self.reply_follow.remember(&self.list),
                Target::Preview { command, .. } => {
                    self.reply_follow.0.set(Target::Preview { command, output })
                }
                _ => {}
            }
        }
    }
}

// Walk backwards only as far as the visible answer. GPUI clamps to the end
// if the waiting rows are shorter than their share of the viewport.
pub(super) fn anchor(
    list: &ListState,
    first_waiting: usize,
    size: Size<Pixels>,
    header: Pixels,
    mut measure: impl FnMut(usize) -> Pixels,
) -> ListOffset {
    let same_width = list.viewport_bounds().size.width == size.width;
    let mut remaining = size.height - (size.height - header).max(px(0.)) * WAITING_SHARE;
    for item_ix in (0..first_waiting).rev() {
        remaining -= if same_width && let Some(row) = list.bounds_for_item(item_ix) {
            row.size.height
        } else {
            measure(item_ix)
        };
        if remaining <= px(0.) {
            return ListOffset {
                item_ix,
                offset_in_item: -remaining,
            };
        }
    }
    ListOffset::default()
}

pub(super) fn hidden_count(list: &ListState, first: usize, bottom: Pixels) -> usize {
    let mut i = first.max(list.logical_scroll_top().item_ix);
    while i < list.item_count()
        && list
            .bounds_for_item(i)
            .is_some_and(|row| row.bottom() <= bottom + px(1.))
    {
        i += 1;
    }
    list.item_count().saturating_sub(i)
}
