//! In-memory data shared by GPUI interaction tests and render benchmarks.
use super::{Chat, Desktop};
use crate::model::{Row, RowKind};
use crate::runtime::SavedChat;
use gpui::{App, Context, Window, px};
use oven_app::{AppPhase, TurnId};
use std::sync::Arc;

pub(super) fn populate(chat: &mut Chat, cx: &mut App) {
    let mut frame = chat.frame.clone();
    frame.pending = None;
    frame.levels.phase = AppPhase::Running {
        turn_id: TurnId::next(),
    };
    Arc::make_mut(&mut frame.history).rows = (0..1000)
        .map(|i| {
            Arc::new(Row::new(
                if i % 2 == 0 {
                    RowKind::User
                } else {
                    RowKind::Assistant
                },
                format!("消息 {i}"),
            ))
        })
        .collect();
    frame.live = vec![Arc::new(Row::new(RowKind::Assistant, "第一段"))];
    chat.update(frame, cx);
    chat.list.scroll_to(gpui::ListOffset {
        item_ix: 400,
        offset_in_item: px(0.),
    });
}

pub(in crate::desktop) const TABLE_APPEND: &str = "| src/lib.rs | 新增 | 10 |\n";

pub(in crate::desktop) fn table() -> String {
    format!(
        "| 文件 | 状态 | 行数 |\n|:--|:--:|--:|\n{}",
        "| src/main.rs | **已修改** | 42 |\n".repeat(5000)
    )
}

pub(super) const COUNT: usize = 5000;
const QUERY: &str = "oven-sidebar-fixture";

pub(super) fn search(desktop: &mut Desktop, w: &mut Window, cx: &mut Context<Desktop>) {
    let root = desktop.chats[&desktop.active.unwrap()].root.clone();
    let rows = (0..COUNT)
        .map(|i| {
            let row = SavedChat {
                custom_title: None,
                title: format!("{QUERY} 对话 {i}"),
                modified: std::time::SystemTime::UNIX_EPOCH,
            };
            (format!("fixture-{i:04}"), row)
        })
        .collect();
    desktop.sidebar.update_history([(root, rows)].into());
    desktop.show_search(w, cx);
    desktop
        .sidebar
        .search
        .update(cx, |f, cx| f.set(QUERY.into(), cx));
}
