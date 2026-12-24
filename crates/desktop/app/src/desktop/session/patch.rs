use crate::desktop::{Desktop, LocalSessionId, Panel, Reading, runtime};
use crate::i18n::{Caption, Key, error::describe};
use gpui::{Context, ListAlignment, ListState, px};

pub(in crate::desktop) struct Patch {
    pub list: ListState,
    pub reading: Reading,
    request: std::rc::Rc<()>,
    pub result: Option<Result<Vec<String>, Caption>>,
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
    pub(in crate::desktop) fn loaded(&mut self, result: anyhow::Result<Vec<String>>) {
        if let Ok(chunks) = &result {
            self.list.reset(chunks.len());
        }
        self.result = Some(result.map_err(|e| describe(Key::PatchFailed, e)));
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
        let request = c.patch.request.clone();
        let root = c.root.clone();
        self.refocus = c.panel() != Panel::Session;
        cx.notify();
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
            c.patch.loaded(result);
        });
    }
}
