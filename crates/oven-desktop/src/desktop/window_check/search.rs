//! Exercise virtualized history after the last persistence check. All rows
//! live in the benchmark window only and never enter the session store.
use super::*;
use crate::desktop::{sessions::Target, sidebar::SearchTarget};
use crate::runtime::SavedChat;

const COUNT: usize = 5000;
const QUERY: &str = "oven-sidebar-fixture";

pub(super) fn begin(desktop: &mut Desktop, w: &mut Window, cx: &mut Context<Desktop>) {
    let root = desktop.chats[&desktop.active.unwrap()].root.clone();
    let rows = (0..COUNT)
        .map(|i| {
            let row = SavedChat {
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

pub(super) fn advance(
    desktop: &mut Desktop,
    w: &mut Window,
    cx: &mut Context<Desktop>,
) -> Option<bool> {
    let check = desktop.render_check.as_mut()?;
    let at_end = check.ticks % 2 == 1;
    if check.ticks > 0 {
        let expected = if at_end { COUNT - 1 } else { 0 };
        let selected = matches!(&desktop.sidebar.search_target,
            Some(SearchTarget::Chat(Target::Saved(_, id))) if id == &format!("fixture-{expected:04}"));
        let scroll = desktop.sidebar.result_scroll.0.borrow();
        let size = scroll.last_item_size?;
        let offset = scroll.base_handle.offset().y;
        // Row zero is the project heading. Each result has the same height.
        let height = size.contents.height / (COUNT + 1) as f32;
        let top = offset + height * (expected + 1) as f32;
        if !selected || top < px(-1.) || top + height > size.item.height + px(1.) {
            return Some(false);
        }
    }
    if !check.sample("search", cx) {
        return Some(true);
    }
    desktop.key(&key(if at_end { "down" } else { "up" }), w, cx);
    None
}
