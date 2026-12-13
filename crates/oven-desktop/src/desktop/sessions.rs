use super::*;

#[derive(Clone)]
pub(super) enum Target {
    Live(usize),
    Saved(PathBuf, String),
}

pub(super) fn project_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

impl Desktop {
    // Keyboard navigation and the sidebar share one ordering and filter.
    pub(super) fn matches(
        &self,
        i: usize,
        cx: &App,
    ) -> impl Iterator<Item = (Target, String)> + '_ {
        let root = &self.chats[i].root;
        let query = self.search.read(cx).text.trim().to_lowercase();
        let live = self.chats.iter().enumerate().rev().map(move |(j, c)| {
            let mut title = c.title(self.lang);
            if &c.root != root {
                title = format!("{} / {title}", project_name(&c.root))
            }
            (Target::Live(j), title)
        });
        let saved = self
            .saved
            .iter()
            .filter(move |(p, _)| p == root)
            .flat_map(|(_, entries)| entries)
            .filter(|(id, _)| {
                !self
                    .chats
                    .iter()
                    .any(|c| c.frame.levels.session.id.as_ref() == Some(id))
            })
            .map(move |(id, title)| (Target::Saved(root.clone(), id.clone()), title.clone()));
        live.chain(saved)
            .filter(move |(_, title)| query.is_empty() || title.to_lowercase().contains(&query))
    }

    pub(super) fn select_session(&mut self, target: Target, cx: &mut Context<Self>) {
        match target {
            Target::Live(i) => self.activate(i, cx),
            Target::Saved(path, id) => self.open(path, Some(id), cx),
        }
    }
}
