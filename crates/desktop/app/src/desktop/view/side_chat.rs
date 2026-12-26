use super::{Desktop, Icon, Key, Panel, Session, bar, column, ui};
use gpui::{Context, Div, HighlightStyle, Pixels, StyledText, Window, div, prelude::*, px, rgb};

const MIN_SPLIT: f32 = 740.;
const MAX_SOURCE: f32 = 440.;

impl Desktop {
    pub(super) fn source_width(&self, w: &Window) -> Pixels {
        let available = w.viewport_size().width - self.visible_sidebar(w) - self.dock_reserved(w);
        if available < px(MIN_SPLIT)
            || !self.active_session().is_some_and(|c| {
                c.chat.origin.is_some()
                    && c.background_panel() == Panel::Session
                    && c.child.is_none()
            })
        {
            return px(0.);
        }
        (available * 0.36).min(px(MAX_SOURCE))
    }

    pub(super) fn side_by_side(
        &self,
        w: &Window,
        c: &Session,
        content: Div,
        cx: &Context<Self>,
    ) -> Div {
        let Some(anchor) = c.chat.origin.clone() else {
            return content;
        };
        let t = self.theme;
        let width = self.source_width(w);
        let narrow = width == px(0.);
        let root = c.root.clone();
        let return_to = anchor.clone();
        let back = t
            .control("parent-chat")
            .debug_selector(|| "parent-chat".into())
            .aria_label(self.t(Key::ParentChat))
            .gap_1()
            .px_2()
            .text_color(rgb(t.muted))
            .child(Icon::Back.draw(15.))
            .child(self.t(Key::ParentChat))
            .on_click(cx.listener(move |s, _, _, cx| {
                s.open_parent(root.clone(), return_to.clone(), cx);
            }));
        let (text, range) = if !narrow && let Some((text, range)) = &c.chat.context {
            (text.clone(), range.clone())
        } else {
            (anchor.text.to_string().into(), 0..anchor.text.len())
        };
        let excerpt = StyledText::new(text).with_highlights([(
            range,
            HighlightStyle {
                background_color: Some(rgb(t.selection_marker()).into()),
                ..Default::default()
            },
        )]);
        let source = column()
            .debug_selector(|| "side-chat-source".into())
            .border_color(rgb(t.line))
            .flex_shrink_0()
            .gap_2()
            .px_3()
            .pb_2()
            .when(!c.show_empty_session(), |b| b.pt(px(ui::HEADER)))
            .when(narrow, |b| {
                b.w_full().border_b_1().flex_row().items_center()
            })
            .when(!narrow, |b| b.w(width).h_full().border_r_1())
            .child(bar().child(back))
            .child(
                div()
                    .id("side-excerpt")
                    .min_w_0()
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scroll()
                    .px_2()
                    .py_1()
                    .when(narrow, |b| b.max_h(px(54.)))
                    .text_size(px(t.session_size))
                    .line_height(px(t.session_size + 9.))
                    .child(excerpt),
            );
        column()
            .flex_1()
            .when(!narrow, |b| b.flex_row())
            .child(source)
            .child(content)
    }
}
