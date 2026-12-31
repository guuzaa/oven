use super::{Items, Preview, remote_url};
use crate::desktop::{Desktop, LocalSessionId, view::inline_error};
use crate::i18n::{Caption, Key};
use crate::ui::{self, column};
use gpui::{Context, Div, Task, prelude::*, px, rgb};
use oven_llm::ImageRef;
use std::sync::Arc;

pub(super) struct Row {
    pub(super) session: LocalSessionId,
    pub(super) sources: Arc<[String]>,
    state: State,
}

enum State {
    Confirm,
    WaitingForHistory,
    // Switching, closing or leaving the session drops the previous request.
    Loading { _task: Task<()> },
    Failed(Caption),
    Ready(ImageRef),
}

impl Row {
    pub(super) fn waiting_for_history(&self) -> bool {
        matches!(self.state, State::WaitingForHistory)
    }

    pub(super) fn current(&self) -> Option<&ImageRef> {
        match &self.state {
            State::Ready(image) => Some(image),
            _ => None,
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn preview_row(
        &mut self,
        session: LocalSessionId,
        sources: Arc<[String]>,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let row = Row {
            session,
            sources,
            state: State::Confirm,
        };
        self.preview = Some(Preview::at(Items::Table(row), index));
        self.load_row_image(false, cx);
        cx.notify();
    }

    pub(super) fn load_row_image(&mut self, manual: bool, cx: &mut Context<Self>) {
        let Some(Preview {
            images: Items::Table(row),
            index,
            ..
        }) = self.preview.as_ref()
        else {
            return;
        };
        let id = row.session;
        if self.active != Some(id) && self.side_id() != Some(id) {
            self.preview = None;
            return;
        }
        let source = &row.sources[*index];
        let remote = remote_url(source);
        let state = if remote.is_some()
            && self.sessions[&id]
                .frame
                .levels
                .permissions
                .settings
                .guard_context()
        {
            State::Failed(Key::RemoteImageBlocked.into())
        } else if remote.is_some() && !manual {
            State::Confirm
        } else if self.sessions[&id].pending_tool_image(source) {
            State::WaitingForHistory
        } else {
            let load = self.fetch_media(id, source.clone(), remote, cx);
            let task = cx.spawn(async move |view, cx| {
                let result = load.await;
                let _ = view.update(cx, |s, cx| {
                    s.set_row_state(match result {
                        Ok(image) => State::Ready(image),
                        Err(error) => State::Failed(error),
                    });
                    cx.notify();
                });
            });
            State::Loading { _task: task }
        };
        self.set_row_state(state);
    }

    fn set_row_state(&mut self, state: State) {
        if let Some(Preview {
            images: Items::Table(row),
            ..
        }) = &mut self.preview
        {
            row.state = state;
        }
    }
}

impl Preview {
    pub(super) fn placeholder(&self, app: &Desktop, cx: &Context<Desktop>) -> Option<Div> {
        let Items::Table(row) = &self.images else {
            return None;
        };
        let t = app.theme;
        let lang = app.lang;
        let mut panel = column()
            .w(px(360.))
            .rounded_lg()
            .p_4()
            .gap_3()
            .bg(rgb(t.page))
            .text_color(rgb(t.ink))
            .text_size(px(ui::BODY));
        let key = match &row.state {
            State::Ready(_) => return None,
            State::WaitingForHistory | State::Loading { .. } => {
                return Some(panel.child(t.muted("…")));
            }
            State::Failed(error) => {
                panel = panel.child(inline_error(t, lang, error, cx.weak_entity()));
                if *error == Key::RemoteImageBlocked.into() {
                    return Some(panel.debug_selector(|| "row-image-blocked".into()));
                }
                Key::Retry
            }
            State::Confirm => Key::LoadImage,
        };
        let source = &row.sources[self.index];
        let label = remote_url(source)
            .and_then(|url| url.host_str().map(str::to_owned))
            .unwrap_or_else(|| source.clone());
        Some(
            panel
                .child(
                    t.muted_marquee(label)
                        .id("row-source")
                        .truncate()
                        .tooltip(ui::hint(t, source.clone())),
                )
                .child(
                    t.button("load-row-image", lang.get(key), false)
                        .bg(rgb(t.faint))
                        .debug_selector(|| "load-row-image".into())
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.load_row_image(true, cx);
                            cx.notify();
                            cx.stop_propagation();
                        })),
                ),
        )
    }
}
