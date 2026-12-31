use super::{
    Context, Desktop, Div, FontWeight, Icon, Key, Panel, Session, Window, column, div, px,
    relative, ui,
};
use crate::ui::Scrollable;
use crate::ui::input::Field;
use gpui::{AvailableSpace, Entity, Pixels, SharedString, canvas, point, prelude::*, rgb, size};

const COMMAND_WIDTH: f32 = 128.;
const MENU_WIDTH: f32 = 420.;
const CARET_GAP: f32 = 5.;
const MENU_INSET: f32 = 6.;

fn at_caret(draft: Entity<Field>, menu: Div, limit: Pixels) -> Div {
    let overlay = canvas(
        move |_, w, cx| {
            let field = draft.read(cx);
            let bounds = field.bounds();
            let caret = field.caret_bounds()?;
            if !bounds.contains(&caret.center()) {
                return None;
            }
            let bounds = bounds.inset(px(MENU_INSET));
            let above = caret.top() - bounds.top() - px(CARET_GAP);
            let below = bounds.bottom() - caret.bottom() - px(CARET_GAP);
            let height = limit.min(above.max(below));
            if height < px(ui::CONTROL) {
                return None;
            }
            let width = bounds.size.width.min(px(MENU_WIDTH));
            let mut menu = menu.w(width).max_h(height).into_any_element();
            let actual = menu.layout_as_root(size(width.into(), AvailableSpace::MaxContent), w, cx);
            let x = caret.left().min(bounds.right() - width).max(bounds.left());
            let y = if actual.height <= below {
                caret.bottom() + px(CARET_GAP)
            } else {
                caret.top() - px(CARET_GAP) - actual.height
            };
            menu.prepaint_at(point(x, y), w, cx);
            Some(menu)
        },
        |_, menu, w, cx| {
            if let Some(mut menu) = menu {
                menu.paint(w, cx);
            }
        },
    );
    div().absolute().inset_0().child(overlay.size_full())
}

impl Desktop {
    pub(super) fn suggestion_popup(
        &self,
        w: &Window,
        c: &Session,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if self.navigation.popup.is_some() {
            return None;
        }
        let menu = self.suggestion_menu(c, cx)?;
        let limit = self.picker_height(w);
        if c.composer.expanded {
            return Some(at_caret(c.composer.draft.clone(), menu, limit));
        }
        let menu = menu.max_h(limit);
        let popup = div()
            .absolute()
            .bottom(Self::popup_bottom(c))
            .left_0()
            .right_0()
            .mb_2();
        Some(popup.child(menu).when(!cx.reduce_motion(), |popup| {
            popup.child(ui::fade_overlay(
                "suggestions-enter",
                self.theme.page,
                ui::PANEL_RADIUS,
            ))
        }))
    }

    pub(in crate::desktop::view) fn suggestion_menu(
        &self,
        c: &Session,
        cx: &Context<Self>,
    ) -> Option<Div> {
        if !c.showing_draft() || c.picker_open() {
            return None;
        }
        let t = self.theme;
        let m = &c.composer.mentions;
        let (id, rows, keys) = if m.open() {
            (
                "mention-list",
                self.mention_rows(c, cx),
                (!m.matches.is_empty() && self.side_id().is_none()).then_some(Key::MentionKeys),
            )
        } else {
            if c.background_panel() != Panel::Session {
                return None;
            }
            (
                "command-list",
                self.command_rows(c, cx)?,
                Some(Key::CommandKeys),
            )
        };
        Some(
            t.menu_surface(column())
                .debug_selector(move || id.into())
                .child(rows.id(id).scrollable_with(&c.composer.suggestion_scroll))
                .when_some(keys, |menu, keys| {
                    menu.child(t.muted(self.t(keys)).flex_shrink_0().px_2().py_1())
                }),
        )
    }

    fn mention_rows(&self, c: &Session, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let id = c.transcript.read(cx).session;
        let m = &c.composer.mentions;
        if m.matches.is_empty() {
            return column().child(
                t.muted(self.t(if m.loading {
                    Key::FindingFiles
                } else {
                    Key::NoFiles
                }))
                .px_2()
                .py_1(),
            );
        }
        column().children(m.matches.iter().enumerate().map(|(i, path)| {
            let chosen = path.clone();
            let icon = if path.ends_with('/') {
                Icon::Folder
            } else {
                Icon::Files
            };
            t.choice_row(t.nav(("mention", i), icon, path.clone()), m.selected == i)
                .debug_selector(move || format!("mention-{i}"))
                .on_click(cx.listener(move |s, _, w, cx| s.fill_mention(id, &chosen, w, cx)))
        }))
    }

    fn command_rows(&self, c: &Session, cx: &Context<Self>) -> Option<Div> {
        let commands = self.visible_commands(c, cx);
        if commands.is_empty() {
            return None;
        }
        let t = self.theme;
        let id = c.transcript.read(cx).session;
        Some(
            column().children(commands.into_iter().enumerate().map(|(i, (name, hint))| {
                let chosen = name.to_owned();
                let icon = match name.split_whitespace().next().unwrap_or_default() {
                    "model" => Icon::BrainCog,
                    "mode" => Icon::Layers,
                    "permissions" => Icon::Shield,
                    "trace" => Icon::Trace,
                    "agents" => Icon::Bot,
                    "usage" => Icon::Usage,
                    "loop" => Icon::Refresh,
                    "watch" => Icon::Clock,
                    _ => Icon::Plug,
                };
                let label = SharedString::from(format!("/{name}"));
                let hint = SharedString::from(hint.to_owned());
                let row = t
                    .control(("plugin-command", i))
                    .debug_selector(move || format!("command-{i}"))
                    .aria_label(label.clone())
                    .aria_description(hint.clone())
                    .justify_start()
                    .px_2()
                    .gap_2()
                    .child(icon.draw(15.).text_color(rgb(t.muted)))
                    .child(
                        div()
                            .w(px(COMMAND_WIDTH))
                            .max_w(relative(0.4))
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(t.marquee(label)),
                    )
                    .child(t.muted_marquee(hint).flex_1().min_w_0().truncate());
                t.choice_row(row, c.composer.command_cursor == Some(i))
                    .on_click(cx.listener(move |s, _, w, cx| s.fill_command(id, &chosen, w, cx)))
            })),
        )
    }
}
