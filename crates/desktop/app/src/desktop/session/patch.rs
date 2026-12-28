use crate::desktop::{Desktop, LocalSessionId, Panel, Reading, Session, runtime};
use crate::i18n::{Caption, Key, error::describe};
use crate::model::diff::Diff;
use gpui::{Context, ListAlignment, ListState, px};

pub(in crate::desktop) struct Patch {
    pub list: ListState,
    pub reading: Reading,
    request: std::rc::Rc<()>,
    pub result: Option<Result<Diff, Caption>>,
}
impl Default for Patch {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(200.)),
            reading: Default::default(),
            request: Default::default(),
            result: None,
        }
    }
}

impl Patch {
    pub(in crate::desktop) fn loaded(&mut self, result: anyhow::Result<Diff>, split: bool) {
        if let Ok(diff) = &result {
            self.list.reset(diff.pages(split));
        }
        self.result = Some(result.map_err(|e| describe(Key::PatchFailed, e)));
    }
}

impl Session {
    pub(in crate::desktop) fn set_diff_split(&mut self, split: bool) {
        if self.files.split == split {
            return;
        }
        self.changes.clear_selection();
        self.patch.reading.clear_selection();
        let shown = self.shown_files().clone();
        self.files.set_split(split, &shown);
        if let Some(Ok(diff)) = &self.patch.result {
            let list = &self.patch.list;
            let mut top = list.logical_scroll_top();
            let page = diff.corresponding_page(top.item_ix, split);
            let count = diff.pages(split);
            if count != list.item_count() {
                list.reset(count);
                top.item_ix = page;
                list.scroll_to(top);
            } else {
                list.remeasure();
            }
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn load_patch(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        if self.active != Some(id) {
            return;
        }
        let c = self.sessions.get_mut(&id).unwrap();
        if c.panel() != Panel::Session {
            c.switch_panel(Panel::Patch);
        }
        c.patch = Patch::default();
        self.refocus = c.panel() != Panel::Session;
        cx.notify();
        self.refresh_patch(id, cx);
    }

    pub(in crate::desktop) fn refresh_patch(&mut self, id: LocalSessionId, cx: &mut Context<Self>) {
        let c = self.sessions.get_mut(&id).unwrap();
        if c.frame.levels.permissions.settings.guard_context() {
            c.patch = Patch::default();
            c.patch.result = Some(Err(Caption::Diagnostic(
                Key::PatchFailed,
                "Git disabled by session permissions".into(),
            )));
            cx.notify();
            return;
        }
        c.patch.request = Default::default();
        let request = c.patch.request.clone();
        let root = c.root.clone();
        let job = self
            .workers
            .rt
            .spawn(async move { runtime::patch::load(&root).await });
        Self::on_result(job, cx, move |s, result, _| {
            let Some(c) = s
                .sessions
                .get_mut(&id)
                .filter(|c| std::rc::Rc::ptr_eq(&c.patch.request, &request))
            else {
                return;
            };
            // Preserve the reading position when returning to an unchanged diff.
            if let (Some(Ok(old)), Ok(new)) = (&c.patch.result, &result)
                && old.raw == new.raw
            {
                return;
            }
            c.patch.reading = Default::default();
            c.patch.loaded(result, c.files.split);
        });
    }
}
