//! A report belongs to the active document only. It never becomes a Browser tab.
#[cfg(any(target_os = "macos", windows))]
mod escape;
mod page;

use super::{Desktop, Tool};
use crate::i18n::Key;
use gpui::{AnyElement, Context, Window};
use std::path::{Path, PathBuf};
#[cfg(any(target_os = "macos", windows))]
use std::{cell::Cell, rc::Rc};

pub(in crate::desktop) fn is_report(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm"))
}

pub(in crate::desktop) enum Report {
    Pending,
    Failed(Key),
    #[cfg(any(target_os = "macos", windows))]
    Page {
        _escape: Option<escape::Escape>,
        _close: gpui::Task<()>,
        view: Rc<wry::WebView>,
        visible: Rc<Cell<bool>>,
    },
    #[cfg(test)]
    TestPage,
}

impl Report {
    pub(super) fn open(source: &str, window: &Window, cx: &Context<Desktop>) -> Self {
        let Some(html) = page::render(source) else {
            return Self::Failed(Key::ReportUnsupported);
        };
        #[cfg(test)]
        if cfg!(test) {
            return Self::TestPage;
        }
        #[cfg(any(target_os = "macos", windows))]
        if let Ok(view) = page::open(window, &html) {
            let (tx, mut rx) = tokio::sync::mpsc::channel(1);
            let escape = escape::Escape::listen(&view, tx);
            let close = cx.spawn_in(window, async move |app, cx| {
                while rx.recv().await.is_some() {
                    let _ = app.update_in(cx, Desktop::close_report);
                }
            });
            return Self::Page {
                _escape: escape,
                _close: close,
                view: Rc::new(view),
                visible: Rc::default(),
            };
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        let _ = (html, window, cx);
        Self::Failed(Key::ReportUnavailable)
    }

    pub(in crate::desktop) fn surface(&self) -> Option<AnyElement> {
        #[cfg(any(target_os = "macos", windows))]
        if let Self::Page { view, visible, .. } = self {
            return Some(super::browser::surface(view, visible.clone()));
        }
        None
    }

    fn hide(&self) {
        #[cfg(any(target_os = "macos", windows))]
        if let Self::Page { view, visible, .. } = self
            && visible.replace(false)
        {
            let _ = view.set_visible(false);
            let _ = view.focus_parent();
        }
    }
}

impl Drop for Report {
    fn drop(&mut self) {
        self.hide();
    }
}

impl Desktop {
    #[cfg(any(target_os = "macos", windows))]
    fn close_report(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.can_show_browser()
            && self
                .active_session()
                .is_some_and(|s| s.dock.report.is_some() && s.panel() == super::Panel::Session)
        {
            self.toggle_dock(w, cx);
        }
    }

    pub(in crate::desktop) fn preview_report(
        &mut self,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !is_report(&path) {
            return;
        }
        self.select_tool(Some(Tool::Document(path.clone())), w, cx);
        let Some(session) = self.active_session_mut() else {
            return;
        };
        let doc = &session.dock.docs[&path];
        if doc.original.is_some() && !doc.can_reload(cx) {
            self.error = Some(Key::SaveBeforeOpen.into());
            return;
        }
        session.dock.report = Some(Report::Pending);
        // Join the initial read or refresh a clean document from disk.
        self.read_document(path, w, cx);
    }

    pub(in crate::desktop) fn sync_report(&self) {
        if let Some(session) = self.active_session()
            && let Some(report) = &session.dock.report
            && (!self.can_show_browser() || session.panel() != super::Panel::Session)
        {
            report.hide();
        }
    }
}
