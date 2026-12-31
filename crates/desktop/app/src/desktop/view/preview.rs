//! Text previews share the scrolling surface. Only notifications and diagnostics
//! have a summary, and copying them always uses the complete original payload.
use super::Desktop;
use crate::i18n::{Caption, Key, Locale, notice};
use crate::ui::{self, Icon, Scrollable, bar, column};
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, KeyDownEvent, ListAlignment, ListState,
    Modifiers, Role, ScrollHandle, SharedString, Stateful, Window, div, list, prelude::*, px,
    relative, rgb,
};
use std::{ops::Range, path::PathBuf, sync::Arc};

const SLICE_BYTES: usize = 4096;
const DETAIL_LINE: f32 = 19.;
const PREVIEW_WIDTH: f32 = 640.;

#[derive(Clone)]
enum Source {
    Text(Option<usize>),
    File(Arc<PathBuf>, Option<Caption>),
    Error(Key),
    Notice {
        summary: Option<SharedString>,
        body: Arc<str>,
    },
}

#[derive(Clone)]
enum Content {
    Short(ScrollHandle),
    Long {
        slices: Arc<[Range<usize>]>,
        scroll: ListState,
    },
}

#[derive(Clone, Copy, PartialEq)]
enum Action {
    Copy,
    Close,
}

#[derive(Clone)]
pub(in crate::desktop) struct TextPreview {
    pub(in crate::desktop) text: Arc<str>,
    source: Source,
    content: Content,
    selected: Option<Action>,
}

impl TextPreview {
    pub(super) fn new(text: Arc<str>, paste_at: Option<usize>) -> Self {
        Self::build(text, Source::Text(paste_at))
    }

    pub(super) fn file(path: Arc<PathBuf>, status: Option<Caption>, text: Arc<str>) -> Self {
        Self::build(text, Source::File(path, status))
    }

    pub(super) fn file_path(&self) -> Option<&Arc<PathBuf>> {
        match &self.source {
            Source::File(path, _) => Some(path),
            _ => None,
        }
    }

    pub(super) fn error(key: Key, details: Arc<str>) -> Self {
        Self::build(details, Source::Error(key))
    }

    pub(super) fn notice(text: &str, lang: Locale) -> Self {
        let original: Arc<str> = text.into();
        let (summary, body) = if let Some((first, commands)) = text.split_once('\n')
            && let Some(summary) = notice::plugin_updates(lang, first.trim())
            && !commands.trim().is_empty()
        {
            (Some(summary.into()), commands.into())
        } else {
            (
                None,
                notice::localized(lang, text).map_or_else(|| original.clone(), Into::into),
            )
        };
        Self::build(original, Source::Notice { summary, body })
    }

    fn build(text: Arc<str>, source: Source) -> Self {
        let body = match &source {
            Source::Notice { body, .. } => body,
            _ => &text,
        };
        let content = if body.len() <= SLICE_BYTES {
            Content::Short(ScrollHandle::new())
        } else {
            // Bound shaping, including logs containing a single very long line.
            let mut slices = Vec::new();
            let mut start = 0;
            while start < body.len() {
                let mut end = body.floor_char_boundary((start + SLICE_BYTES).min(body.len()));
                if end < body.len()
                    && let Some(i) = body[start..end].rfind('\n')
                {
                    end = start + i + 1;
                }
                slices.push(start..end);
                start = end;
            }
            Content::Long {
                scroll: ListState::new(slices.len(), ListAlignment::Top, px(120.)),
                slices: slices.into(),
            }
        };
        Self {
            text,
            source,
            content,
            selected: None,
        }
    }

    pub(in crate::desktop) fn is_details(&self) -> bool {
        matches!(self.source, Source::Error(_) | Source::Notice { .. })
    }

    fn content(self) -> AnyElement {
        let text = match self.source {
            Source::Notice { body, .. } => body,
            _ => self.text,
        };
        match self.content {
            Content::Short(scroll) => div()
                .id("text-content")
                .min_w_0()
                .min_h_0()
                .scrollable_with(&scroll)
                .child(SharedString::from(text))
                .into_any_element(),
            Content::Long { slices, scroll } => {
                let lines = list(scroll.clone(), move |i, _, _| {
                    let part = &text[slices[i].clone()];
                    div()
                        .child(part.strip_suffix('\n').unwrap_or(part).to_owned())
                        .into_any_element()
                })
                .w_full()
                .h_full();
                ui::list_with_scrollbar("preview-lines", lines, scroll).into_any_element()
            }
        }
    }

    fn scroll(&self, key: &str) -> bool {
        let height = match &self.content {
            Content::Short(handle) => handle.bounds().size.height,
            Content::Long { scroll, .. } => scroll.viewport_bounds().size.height,
        };
        let line = px(DETAIL_LINE);
        let page = (height - line).max(line);
        let delta = match key {
            "down" => line,
            "up" => -line,
            "pagedown" => page,
            "pageup" => -page,
            _ => return false,
        };
        match &self.content {
            Content::Short(handle) => {
                let mut offset = handle.offset();
                offset.y = (offset.y - delta).clamp(-handle.max_offset().y, px(0.));
                handle.set_offset(offset);
            }
            Content::Long { scroll, .. } => ui::scroll_list_by(scroll, delta),
        }
        true
    }
}

impl Desktop {
    pub(in crate::desktop) fn copy_preview(&mut self, cx: &mut Context<Self>) {
        if let Some(preview) = &self.text_preview {
            self.copy_text(preview.text.to_string(), cx);
        }
    }

    pub(in crate::desktop) fn text_preview_key(
        &mut self,
        e: &KeyDownEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(preview) = &mut self.text_preview else {
            return;
        };
        let k = &e.keystroke;
        let action = match k.key.as_str() {
            "escape" => Action::Close,
            _ if !preview.is_details() => return,
            "c" if k.modifiers == Modifiers::secondary_key(cx) => Action::Copy,
            "tab" if !k.modifiers.modified() || k.modifiers == Modifiers::shift() => {
                preview.selected = Some(match preview.selected {
                    Some(Action::Copy) => Action::Close,
                    Some(Action::Close) => Action::Copy,
                    None if k.modifiers.shift => Action::Close,
                    None => Action::Copy,
                });
                cx.notify();
                return;
            }
            "enter" | "space" if !e.is_held && !k.modifiers.modified() => {
                let Some(selected) = preview.selected else {
                    return;
                };
                selected
            }
            _ => {
                if !k.modifiers.modified() && preview.scroll(&k.key) {
                    cx.notify();
                }
                return;
            }
        };
        match action {
            Action::Copy => self.copy_preview(cx),
            Action::Close => {
                self.text_preview = None;
                cx.notify();
            }
        }
    }

    fn close_preview(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.text_preview = None;
        cx.notify();
    }

    pub(super) fn text_overlay(
        &self,
        preview: TextPreview,
        cx: &Context<Self>,
    ) -> impl IntoElement + use<> {
        let body = self
            .theme
            .modal_surface()
            .id("preview-body")
            .debug_selector(|| "preview-body".into())
            .on_click(|_, _, cx| cx.stop_propagation())
            .max_w(px(PREVIEW_WIDTH))
            .w(relative(0.8))
            .max_h(relative(0.7))
            .when(matches!(preview.content, Content::Long { .. }), |b| {
                b.h(relative(0.7))
            });
        let body = if preview.is_details() {
            self.detail_body(body, preview, cx)
        } else {
            self.attachment_body(body, preview, cx)
        };
        ui::modal_backdrop()
            .id("text-preview")
            .debug_selector(|| "text-preview".into())
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(Self::close_preview))
            .child(body)
    }

    fn detail_body(
        &self,
        body: Stateful<Div>,
        preview: TextPreview,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let (title, color, summary) = match &preview.source {
            Source::Error(key) => (
                Key::ErrorDetailsTitle,
                t.bad,
                Some(SharedString::from(self.t(*key))),
            ),
            Source::Notice { summary, .. } => (Key::NoticeDetailsTitle, t.muted, summary.clone()),
            _ => unreachable!(),
        };
        let title = self.t(title);
        let copy = self.t(Key::CopyOriginal);
        let focus = |button: Stateful<Div>, action| {
            button
                .border_1()
                .border_color(if preview.selected == Some(action) {
                    rgb(t.focus).into()
                } else {
                    gpui::transparent_black()
                })
        };
        let header = bar()
            .mr(px(-8.))
            .child(Icon::About.draw(18.).text_color(rgb(color)))
            .child(
                div()
                    .debug_selector(|| "details-title".into())
                    .flex_1()
                    .text_size(px(16.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(title),
            )
            .child(
                focus(t.control("copy-preview"), Action::Copy)
                    .debug_selector(|| "copy-preview".into())
                    .aria_label(copy)
                    .min_w(px(84.))
                    .px_2()
                    .gap_1()
                    .text_color(rgb(t.muted))
                    .child(Icon::Copy.draw(15.).text_color(rgb(t.muted)))
                    .child(copy)
                    .on_click(cx.listener(|d, _, _, cx| d.copy_preview(cx))),
            )
            .child(
                focus(
                    t.icon_button(
                        "close-preview",
                        self.t(Key::Dismiss),
                        Icon::Close.draw(17.).text_color(rgb(t.muted)),
                    ),
                    Action::Close,
                )
                .size(px(ui::CONTROL))
                .debug_selector(|| "close-preview".into())
                .on_click(cx.listener(Self::close_preview)),
            );
        let technical = summary.is_some();
        body.role(Role::Dialog)
            .aria_label(title)
            .px_5()
            .pt_3()
            .pb_5()
            .gap_3()
            .child(header)
            .when_some(summary, |b, message| {
                b.child(
                    div()
                        .debug_selector(|| "detail-summary".into())
                        .flex_shrink_0()
                        .child(message),
                )
            })
            .child(
                column()
                    .debug_selector(|| "detail-content".into())
                    .overflow_hidden()
                    .when(matches!(preview.content, Content::Long { .. }), |b| {
                        b.flex_1()
                    })
                    .when(technical, |b| {
                        b.p_3()
                            .rounded(px(ui::RADIUS))
                            .bg(rgb(t.faint))
                            .font_family(if cfg!(windows) { "Consolas" } else { "Menlo" })
                            .text_size(px(12.))
                            .line_height(px(DETAIL_LINE))
                    })
                    .child(preview.content()),
            )
    }

    fn attachment_body(
        &self,
        body: Stateful<Div>,
        preview: TextPreview,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let (file, paste_at) = match &preview.source {
            Source::File(path, status) => (Some((path, status.as_ref())), None),
            Source::Text(at) => (None, *at),
            _ => unreachable!(),
        };
        let actions = bar()
            .justify_end()
            .when_some(file, |bar, (path, status)| {
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let retry = self.reading_id().filter(|_| {
                    status.is_some_and(|s| !matches!(s, Caption::Local(Key::FileLoading)))
                });
                bar.child(Icon::Files.draw(16.))
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .when(status.is_none(), |bar| {
                        let reveal = path.clone();
                        bar.child(
                            t.button("reveal-attachment", self.t(Key::Reveal), false)
                                .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                        )
                    })
                    .when_some(retry, |bar, id| {
                        let path = path.clone();
                        bar.child(
                            t.button("retry-attachment", self.t(Key::Retry), false)
                                .debug_selector(|| "retry-attachment".into())
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.open_inline_file(id, &path, w, cx)
                                })),
                        )
                    })
            })
            .when_some(paste_at, |bar, at| {
                bar.child(
                    t.button("edit-paste", self.t(Key::EditPaste), false)
                        .debug_selector(|| "edit-paste".into())
                        .on_click(cx.listener(move |s, _, w, cx| s.edit_paste(at, w, cx))),
                )
            })
            .when(file.is_none() || !preview.text.is_empty(), |bar| {
                bar.child(
                    t.icon_button("copy-preview", self.t(Key::Copy), Icon::Copy.draw(15.))
                        .debug_selector(|| "copy-preview".into())
                        .on_click(cx.listener(|d, _, _, cx| d.copy_preview(cx))),
                )
            })
            .child(
                t.icon_button("close-preview", self.t(Key::Dismiss), Icon::Close.draw(15.))
                    .on_click(cx.listener(Self::close_preview)),
            );
        body.p_4()
            .gap_2()
            .child(actions)
            .when_some(file, |body, (path, status)| {
                let location = oven_host::display_path(path.as_path());
                body.child(t.muted(location).max_w_full())
                    .when_some(status, |b, message| {
                        b.child(
                            div()
                                .debug_selector(|| "attachment-status".into())
                                .child(message.render(self.lang)),
                        )
                    })
                    .when(status.is_none() && preview.text.is_empty(), |b| {
                        b.child(t.muted(self.t(Key::EmptyAttachment)))
                    })
            })
            .when(!preview.text.is_empty() || file.is_none(), |b| {
                b.child(preview.content())
            })
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::{Caption, Content, Key};
    use crate::desktop::gpui_tests::fixture::Ui;
    use gpui::{Pixels, TestAppContext, px, size};

    fn offset(ui: &mut Ui) -> Pixels {
        ui.step(|d, _, _| match &d.text_preview.as_ref().unwrap().content {
            Content::Short(scroll) => -scroll.offset().y,
            Content::Long { scroll, .. } => scroll.logical_scroll_top().offset_in_item,
        })
    }

    #[gpui::test]
    fn paging_diagnostics_keeps_the_header_fixed_and_copies_all_slices(cx: &mut TestAppContext) {
        let mut ui = Ui::new(cx);
        ui.step(|_, _, cx| cx.set_reduce_motion(true));
        for size in [crate::minimum_size(), size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(size);
            for detail in [
                "hello 日志 \n".repeat(50),
                "hello 日志 \n".repeat(650),
                "abcdef0123456789".repeat(550),
            ] {
                ui.step(|d, _, _| {
                    d.error = Some(
                        Caption::Diagnostic(Key::SessionOpenFailed, detail.as_str().into()).into(),
                    )
                });
                let details = ui.cx.debug_bounds("view-details").unwrap();
                ui.cx.simulate_click(details.center(), Default::default());
                let modal = ui.cx.debug_bounds("preview-body").unwrap();
                let backdrop = ui.cx.debug_bounds("text-preview").unwrap();
                let title = ui.cx.debug_bounds("details-title").unwrap();
                let content = ui.cx.debug_bounds("detail-content").unwrap();
                assert!(modal.is_contained_within(&backdrop));
                assert!(content.is_contained_within(&modal));
                assert!(content.size.height > px(100.));
                ui.cx.simulate_keystrokes("down");
                let line = offset(&mut ui);
                assert!(line > px(0.));
                ui.cx.simulate_keystrokes("pagedown");
                let page = offset(&mut ui);
                assert!(page > line);
                assert_eq!(title, ui.cx.debug_bounds("details-title").unwrap());
                ui.cx.simulate_keystrokes("pageup");
                assert!(offset(&mut ui) < page);
                let copy = ui.cx.debug_bounds("copy-preview").unwrap();
                ui.cx.simulate_click(copy.center(), Default::default());
                assert_eq!(
                    ui.cx.read_from_clipboard().unwrap().text().as_deref(),
                    Some(detail.as_str())
                );
                let close = ui.cx.debug_bounds("close-preview").unwrap();
                ui.cx.simulate_click(close.center(), Default::default());
                assert!(ui.cx.debug_bounds("global-toast").is_some());
                assert!(ui.cx.debug_bounds("text-preview").is_none());
            }
        }
    }
}
