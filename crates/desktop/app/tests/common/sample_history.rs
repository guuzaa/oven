//! In-memory data shared by GPUI interaction tests and render benchmarks.
use super::{Desktop, Session};
use crate::model::{Block, BlockKind};
use crate::runtime::SavedSession;
use gpui::{App, Context, Window, px};
use oven_app::{AppPhase, TurnId};
use std::sync::Arc;

pub(super) fn populate(session: &mut Session, cx: &mut App) {
    let mut frame = session.frame.clone();
    frame.pending = None;
    frame.levels.phase = AppPhase::Running {
        turn_id: TurnId::next(),
    };
    Arc::make_mut(&mut frame.history).blocks = (0..1000)
        .map(|i| {
            Arc::new(Block::new(
                if i % 2 == 0 {
                    BlockKind::User
                } else {
                    BlockKind::Assistant
                },
                format!("消息 {i}"),
            ))
        })
        .collect();
    frame.live = vec![Arc::new(Block::new(BlockKind::Assistant, "第一段"))];
    session.update(frame, cx);
    session.list.scroll_to(gpui::ListOffset {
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
    let root = desktop.sessions[&desktop.active.unwrap()].root.clone();
    let rows = (0..COUNT)
        .map(|i| {
            let row = SavedSession {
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
