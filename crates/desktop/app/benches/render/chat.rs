//! Opt-in native saved-session benchmark. One fresh process per sample.
use super::{Desktop, Session};
use gpui::Context;
use std::{
    sync::OnceLock,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

static START: OnceLock<Instant> = OnceLock::new();

pub(super) fn init(start: Instant) {
    if std::env::var_os("OVEN_CHAT_BENCH").is_some() {
        START.set(start).unwrap();
        event("start");
    }
}

pub(super) fn enabled() -> bool {
    START.get().is_some()
}

fn record(name: &str, now: Instant, data: std::fmt::Arguments<'_>) {
    if let Some(start) = START.get() {
        let wall = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        eprintln!(
            "bench {name} {} {} {data}",
            (now - *start).as_micros(),
            wall.as_micros()
        );
    }
}

pub(in crate::desktop) fn event(name: &str) {
    record(name, Instant::now(), format_args!(""));
}

#[derive(Default)]
pub(super) struct Snapshot {
    id: &'static str,
    state: &'static str,
    counts: [usize; 6],
    marks: [usize; 3],
}

pub(super) fn snapshot(session: Option<&Session>) -> Option<Snapshot> {
    if !enabled() {
        return None;
    }
    let Some(s) = session else {
        return Some(Snapshot::default());
    };
    let h = &s.frame.history;
    Some(Snapshot {
        id: match s.saved_id() {
            Some("chat-main") => "main",
            Some("side-0000") => "child",
            _ => "empty",
        },
        state: if s.chat.ready() {
            "ready"
        } else if s.chat.unavailable() {
            "skip"
        } else {
            "wait"
        },
        counts: [
            h.blocks.len(),
            h.cache_bytes,
            s.list.item_count(),
            s.list.logical_scroll_top().item_ix,
            s.chat.links.len(),
            usize::from(s.chat.origin.is_some()),
        ],
        marks: s.reading.mark_counts(),
    })
}

impl Snapshot {
    pub(super) fn paint(self, start: Instant, layout: Instant, end: Instant) {
        if self.id.is_empty() {
            return;
        }
        let [rows, bytes, items, top, links, parent] = self.counts;
        let [blue, yellow, received] = self.marks;
        let pre = (layout - start).as_micros();
        let draw = (end - layout).as_micros();
        record(
            "paint",
            end,
            format_args!(
                "{} {} {rows} {bytes} {items} {top} {links} {parent} {blue} {yellow} {received} {pre} {draw}",
                self.id, self.state
            ),
        );
    }
}

pub(super) fn advance(desktop: &mut Desktop, cx: &mut Context<Desktop>) -> Option<bool> {
    let s = &desktop.sessions[&desktop.active?];
    if !s.chat.ready() && !s.chat.unavailable() {
        return None;
    }
    let check = desktop.render_check.as_mut()?;
    let tick = check.ticks;
    check.ticks += 1;
    match tick {
        2 | 17 | 20 => {
            let (name, id) = match tick {
                2 => ("open", "chat-main"),
                17 if std::env::var_os("OVEN_CHAT_SWITCH").is_some() => ("child", "side-0000"),
                17 => {
                    event("end");
                    return Some(true);
                }
                _ => ("return", "chat-main"),
            };
            record(
                name,
                Instant::now(),
                format_args!("{}", desktop.sidebar.parents.len()),
            );
            check.awaiting_chat = Some(id);
            desktop.open(s.root.clone(), Some(id.to_owned()), cx);
        }
        6..=13 => {
            let item_ix =
                s.list.item_count().saturating_sub(1) * [0, 1, 2, 3, 4, 2, 0, 4][tick - 6] / 4;
            record("jump", Instant::now(), format_args!("{item_ix}"));
            check.awaiting_chat = Some("chat-main");
            s.list.scroll_to(gpui::ListOffset {
                item_ix,
                ..Default::default()
            });
            cx.notify();
        }
        23 => {
            event("end");
            return Some(true);
        }
        _ => {}
    }
    None
}
