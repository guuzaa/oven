use crate::desktop::commands::bindings::{current, pressed};
use oven_app::keybindings::Shortcut as S;
mod heading;

use super::{
    Field, Key, Locale, Theme,
    layout::{InputLayout, SLOT, input_blocks},
};
use crate::desktop::commands::{DraftBold, DraftCode, DraftItalic};
use crate::ui::{self, Icon};
use gpui::{prelude::*, *};
use oven_editor::{Change, Format, Presentation, Style};

const MONO: &str = if cfg!(windows) {
    "Consolas"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "monospace"
};

fn markdown_style(kind: Style, theme: Theme) -> HighlightStyle {
    let mut style = HighlightStyle::default();
    match kind {
        Style::Bold => style.font_weight = Some(FontWeight::BOLD),
        Style::Italic => style.font_style = Some(FontStyle::Italic),
        Style::Heading(level) => {
            style.font_weight = Some(match level {
                1 => FontWeight::EXTRA_BOLD,
                2 => FontWeight::BOLD,
                _ => FontWeight::SEMIBOLD,
            });
        }
        Style::Link => {
            style.underline = Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            });
        }
        Style::Strike => {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                ..Default::default()
            });
        }
        Style::Quote => {
            style.font_style = Some(FontStyle::Italic);
            style.color = Some(rgb(theme.muted).into());
        }
        Style::Marker => style.color = Some(rgb(theme.muted).into()),
        Style::Task(checked) => {
            style.font_weight = Some(FontWeight::SEMIBOLD);
            style.color = Some(rgb(if checked { theme.good } else { theme.muted }).into());
        }
        Style::InlineCode | Style::Code => {
            style.background_color = Some(rgb(theme.faint).into());
        }
        Style::Syntax(_) => unreachable!(),
    }
    style
}

impl Field {
    pub(super) fn rich_draft(&self) -> bool {
        self.hint == Key::Draft && !(self.expanded.get() && self.source_mode) && !self.composing()
    }

    pub(super) fn draft_key(
        &mut self,
        k: &Keystroke,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.rich_draft() {
            return false;
        }
        if k.key == "tab" && !k.modifiers.alt && !k.modifiers.control && !k.modifiers.platform {
            let Some(change) =
                oven_editor::indent_list(&self.text, self.selection(), k.modifiers.shift)
            else {
                return false;
            };
            self.apply_change(change, w, cx);
            return true;
        }
        if let Some(format) = [
            (S::Ordered, Format::Ordered),
            (S::Bullet, Format::Bullet),
            (S::Task, Format::Task),
            (S::Strike, Format::Strike),
        ]
        .into_iter()
        .find_map(|(s, f)| {
            (pressed(cx, k, s) && (s != S::Strike || !self.selection().is_empty())).then_some(f)
        }) {
            self.apply_format(format, w, cx);
            return true;
        }
        false
    }

    pub(super) fn styled_input(&mut self, theme: Theme, lang: Locale) -> (AnyElement, InputLayout) {
        let empty = self.text.is_empty();
        let mut value = if empty {
            lang.get(self.hint).to_owned()
        } else if self.secret {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.clone()
        };
        let r = self.marked.clone().unwrap_or_else(|| self.selection());

        let mut styles = Vec::new();
        let mut fonts = Vec::new();
        let mut blocks = Vec::new();
        if self.hint == Key::Draft && !empty && !self.secret {
            let source = self.expanded.get() && self.source_mode;
            let rich = Presentation::with_objects(
                value,
                !source,
                self.items.iter().map(|a| a.at..a.end()),
                SLOT,
            );
            if !source {
                blocks = rich.index.sections(&self.text);
                for (range, _) in &mut blocks {
                    *range = rich.mapping.visible(range.start)..rich.mapping.visible(range.end);
                }
            }
            self.markdown = rich.mapping;
            value = rich.text;
            if source {
                fonts.push((0..value.len(), MONO.into()));
            }
            for (range, kind) in rich.styles {
                match kind {
                    Style::Syntax(language) => {
                        ui::syntax::highlight(
                            &value[range.clone()],
                            &language,
                            range.start,
                            theme,
                            &mut styles,
                        );
                        continue;
                    }
                    Style::Code | Style::InlineCode if !source => {
                        fonts.push((range.clone(), MONO.into()))
                    }
                    _ => {}
                }
                styles.push((range, markdown_style(kind, theme)));
            }
        } else {
            self.markdown = Default::default();
            if !empty && let Some(syntax) = &mut self.file_syntax {
                let runs = syntax.highlights(&self.text, theme);
                if r.is_empty() {
                    return input_blocks(value, runs, fonts, blocks, theme);
                }
                styles.extend(runs);
            }
        }
        let selected = self.visual(r.start)..self.visual(r.end);
        let highlight = (!selected.is_empty()).then(|| {
            (
                selected.clone(),
                HighlightStyle {
                    background_color: Some(rgb(theme.highlight).into()),
                    ..Default::default()
                },
            )
        });
        let overlays = self.inline_highlights(highlight);
        if styles.is_empty() {
            return input_blocks(value, overlays, fonts, blocks, theme);
        }
        let runs = combine_highlights(styles, overlays).map(|(r, mut style)| {
            if selected.contains(&r.start) {
                style.background_color = Some(rgb(theme.highlight).into());
            }
            (r, style)
        });
        input_blocks(value, runs, fonts, blocks, theme)
    }

    // Revealing the caret can scroll the field between mouse down and mouse up.
    pub(super) fn task_at(&self, p: Point<Pixels>) -> Option<usize> {
        let layout = self.layout.as_ref()?;
        let visible = layout.index_for_position(p);
        let offset = self.markdown.task_at(visible)?;
        let origin = layout.position_for_index(visible)?;
        (p.x >= origin.x && p.y >= origin.y && p.y < origin.y + layout.line_height(visible))
            .then_some(offset)
    }

    pub(super) fn toggle_task(&mut self, at: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.composing() {
            return;
        }
        let replacement = match self.text.as_bytes().get(at) {
            Some(b'x' | b'X') => " ",
            Some(b' ' | b'\t') => "x",
            _ => return,
        };
        self.history
            .record(&self.text, self.anchor, self.cursor, false, &self.items);
        self.text.replace_range(at..at + 1, replacement);
        self.changed(w, cx);
    }

    pub(crate) fn draft_newline(&mut self, literal: bool, w: &mut Window, cx: &mut Context<Self>) {
        let mut r = self.selection();
        if r.is_empty() {
            let at = self.markdown.line_break(r.start);
            r = at..at;
        }
        if literal || !self.rich_draft() {
            self.replace(r, "\n", false, w, cx);
        } else if r.is_empty()
            && let Some(change) = oven_editor::fence_enter(&self.text, r.start)
        {
            self.apply_change(change, w, cx);
        } else {
            let edit = oven_editor::newline(&self.text, r);
            self.replace(edit.range, &edit.insert, false, w, cx);
        }
    }

    pub(super) fn format_actions(&self, field: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        if self.hint != Key::Draft || self.composing() || self.selection().is_empty() {
            return field;
        }
        field
            .key_context("DraftSelection")
            .on_action(cx.listener(|s, _: &DraftBold, w, cx| s.apply_format(Format::Bold, w, cx)))
            .on_action(
                cx.listener(|s, _: &DraftItalic, w, cx| s.apply_format(Format::Italic, w, cx)),
            )
            .on_action(cx.listener(|s, _: &DraftCode, w, cx| s.apply_format(Format::Code, w, cx)))
    }

    fn apply_format(&mut self, format: Format, w: &mut Window, cx: &mut Context<Self>) {
        if self.composing() || self.hint != Key::Draft {
            return;
        }
        self.apply_change(format.toggle(&self.text, self.selection()), w, cx);
    }

    fn apply_change(&mut self, change: Change, w: &mut Window, cx: &mut Context<Self>) {
        if change.edits.is_empty() {
            return;
        }
        self.history
            .record(&self.text, self.anchor, self.cursor, false, &self.items);
        for edit in change.edits {
            self.rebase(edit.range.clone(), edit.insert.len());
            self.text.replace_range(edit.range, &edit.insert);
        }
        let r = change.selection;
        (self.anchor, self.cursor) = if self.anchor > self.cursor {
            (r.end, r.start)
        } else {
            (r.start, r.end)
        };
        self.focus.focus(w, cx);
        self.changed(w, cx);
    }

    pub(crate) fn format_bar(&self, field: &Entity<Self>, t: Theme, lang: Locale, cx: &App) -> Div {
        let mut row = ui::bar()
            .gap(px(2.))
            .debug_selector(|| "format-bar".into())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(self.heading_picker(field, t, lang));
        for (id, format, label, icon) in [
            ("bold", Format::Bold, Key::Bold, Some(Icon::Bold)),
            ("italic", Format::Italic, Key::Italic, Some(Icon::Italic)),
            ("strike", Format::Strike, Key::Strikethrough, None),
            ("code", Format::Code, Key::InlineCode, Some(Icon::Code)),
            (
                "fence",
                Format::CodeBlock,
                Key::CodeBlock,
                Some(Icon::SquareCode),
            ),
            ("quote", Format::Quote, Key::BlockQuote, Some(Icon::Quote)),
            ("bullet", Format::Bullet, Key::BulletList, Some(Icon::List)),
            (
                "ordered",
                Format::Ordered,
                Key::OrderedList,
                Some(Icon::ListOrdered),
            ),
            ("task", Format::Task, Key::TaskList, Some(Icon::ListTodo)),
        ] {
            if matches!(format, Format::Code | Format::Quote) {
                row = row.child(div().mx(px(3.)).w(px(1.)).h(px(15.)).bg(rgb(t.line)));
            }
            let field = field.clone();
            let label = lang.get(label);
            let shortcut = match format {
                Format::Bold => Some(S::Bold),
                Format::Italic => Some(S::Italic),
                Format::Code => Some(S::Code),
                Format::Ordered => Some(S::Ordered),
                Format::Bullet => Some(S::Bullet),
                Format::Task => Some(S::Task),
                Format::Strike => Some(S::Strike),
                _ => None,
            };
            let hint: SharedString = shortcut
                .and_then(|s| current(cx).keys(s).first())
                .map_or_else(
                    || label.into(),
                    |k| format!("{label}  {}", k.label()).into(),
                );
            let icon = match icon {
                Some(icon) => icon.draw(16.).text_color(rgb(t.ink)).into_any_element(),
                None => div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .line_through()
                    .child("S")
                    .into_any_element(),
            };
            let button = t
                .control(id)
                .aria_label(label)
                .tooltip(ui::hint(t, hint))
                .child(icon)
                .debug_selector(move || format!("format-{id}"))
                .w(px(25.))
                .min_w(px(22.))
                .h(px(28.))
                .on_click(move |_, w, cx| field.update(cx, |f, cx| f.apply_format(format, w, cx)));
            row = row.child(button);
        }
        row
    }

    pub(crate) fn source_toggle(
        field: &Entity<Self>,
        t: Theme,
        lang: Locale,
        cx: &App,
    ) -> Stateful<Div> {
        let enabled = field.read(cx).source_mode;
        let label = lang.get(if enabled {
            Key::RichText
        } else {
            Key::MarkdownSource
        });
        let field = field.clone();
        t.control("markdown-source")
            .debug_selector(|| "markdown-source".into())
            .aria_label(label)
            .aria_selected(enabled)
            .tooltip(ui::hint(t, label))
            .h(px(28.))
            .px_2()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .when(enabled, |b| b.bg(rgb(t.selected)).text_color(rgb(t.accent)))
            .child("MD")
            .on_click(move |_, w, cx| {
                field.update(cx, |f, cx| {
                    if !f.composing() {
                        f.source_mode = !f.source_mode;
                        f.reveal.set(true);
                        f.focus.focus(w, cx);
                        cx.notify();
                    }
                })
            })
    }

    pub(super) fn format_popup(
        &self,
        t: Theme,
        w: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.hint != Key::Draft
            || self.expanded.get()
            || self.selection().is_empty()
            || self.menu.is_some()
            || self.composing()
            || self.drag_start.is_some()
            || !self.focus.is_focused(w)
        {
            return None;
        }
        let bounds = self.bounds();
        let start = self
            .layout
            .as_ref()
            .and_then(|layout| layout.position_for_index(self.visual(self.selection().start)))
            .unwrap_or(bounds.origin);
        let target = Bounds::from_corners(
            point(start.x.max(bounds.left()), start.y.max(bounds.top())),
            point(start.x.max(bounds.left()), bounds.bottom().max(start.y)),
        );
        let bar = self
            .format_bar(&cx.entity(), t, *cx.global::<Locale>(), cx)
            .bg(rgb(t.page))
            .border_1()
            .border_color(rgb(t.line))
            .p_1()
            .rounded_lg()
            .shadow_md()
            .occlude();
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .attach(target, Anchor::TopLeft)
                    .offset(point(px(0.), -px(8.)))
                    .snap_to_window_with_margin(px(8.))
                    .child(bar),
            )
            .into_any_element(),
        )
    }
}
