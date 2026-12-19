//! Platform-independent workspace layout and tool descriptions.
use super::*;
use crate::i18n::{Key, Locale};
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tool {
    Files,
    Changes,
    Patch,
    Trace,
    Tasks,
    Terminal,
    Browser,
    Document(PathBuf),
    Output,
    Plugin { id: String, command: String },
}

pub struct Entry {
    pub tool: Tool,
    pub icon: Icon,
    pub title: String,
    pub key: &'static str,
}

const BUILTINS: &[(Tool, Icon, Key, &str)] = &[
    (Tool::Files, Icon::Files, Key::Explorer, "F"),
    (Tool::Changes, Icon::Diff, Key::Changes, "D"),
    (Tool::Terminal, Icon::Terminal, Key::Terminal, "T"),
    (Tool::Trace, Icon::Trace, Key::Trace, "R"),
    (Tool::Tasks, Icon::Plan, Key::Checklist, "K"),
    (Tool::Browser, Icon::Language, Key::Browser, "B"),
];

impl Entry {
    pub fn builtins(lang: Locale) -> Vec<Entry> {
        BUILTINS
            .iter()
            .map(|(tool, icon, title, key)| Entry {
                tool: tool.clone(),
                icon: *icon,
                title: lang.get(*title).into(),
                key,
            })
            .collect()
    }
}
pub const MIN_DOCK: f32 = 300.;
const MIN_CHAT: f32 = 504.;

pub fn geometry(available: Pixels, preferred: Pixels, maximized: bool) -> (Pixels, bool) {
    if maximized {
        return (available, true);
    }
    let overlay = available < px(MIN_CHAT + MIN_DOCK);
    let limit = if overlay {
        available
    } else {
        available - px(MIN_CHAT)
    };
    (preferred.max(px(MIN_DOCK)).min(limit), overlay)
}

impl Theme {
    pub fn workspace_panel(self, width: Pixels) -> Stateful<Div> {
        column()
            .id("workspace")
            .debug_selector(|| "workspace".into())
            .w(width)
            .h_full()
            .flex_shrink_0()
            .relative()
            .overflow_hidden()
            .bg(rgb(self.page))
            .border_l_1()
            .border_color(rgb(self.line))
    }

    pub fn workspace_header(self, inset: Pixels) -> Div {
        bar()
            .h(px(HEADER))
            .pl(inset)
            .pr_3()
            .gap_1()
            .border_b_1()
            .border_color(rgb(self.line))
    }

    pub fn workspace_toggle(
        self,
        selector: &'static str,
        label: impl Into<SharedString>,
        open: bool,
    ) -> Stateful<Div> {
        self.icon_button(
            selector,
            label,
            Icon::RightPanel.draw(17.).text_color(rgb(self.ink)),
        )
        .debug_selector(move || selector.into())
        .w(px(32.))
        .h(px(30.))
        .aria_expanded(open)
        .when(open, |b| b.bg(rgb(self.faint)))
    }

    pub fn tool_row(self, i: usize, entry: &Entry, selected: bool) -> Stateful<Div> {
        self.nav(("tool", i), entry.icon, entry.title.clone())
            .debug_selector(move || format!("workspace-tool-{i}"))
            .h(px(36.))
            .text_size(px(14.))
            .when(selected, |b| b.bg(rgb(self.faint)))
            .when(!entry.key.is_empty(), |b| {
                b.child(
                    self.muted(entry.key)
                        .rounded(px(4.))
                        .bg(rgb(self.faint))
                        .size(px(20.))
                        .text_center(),
                )
            })
    }
}

pub fn launcher(
    lang: Locale,
    scroll: &ScrollHandle,
    rows: impl IntoIterator<Item = Stateful<Div>>,
) -> Div {
    column()
        .flex_1()
        .justify_center()
        .items_center()
        .px_4()
        .pb(px(HEADER))
        .child(
            column()
                .w_full()
                .max_w(px(316.))
                .max_h_full()
                .gap_3()
                .child(
                    div()
                        .text_center()
                        .font_weight(FontWeight::MEDIUM)
                        .child(lang.get(Key::OpenTool)),
                )
                .child(
                    column()
                        .id("workspace-tools")
                        .overflow_y_scroll()
                        .track_scroll(scroll)
                        .children(rows),
                ),
        )
}
