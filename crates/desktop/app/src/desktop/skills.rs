pub(super) mod market;

use super::{Desktop, Field, Key, commands::bindings, keyboard};
use crate::runtime::settings;
use gpui::{Context, Entity, Keystroke, Window};
use market::Market;
use oven_app::{CancellationToken, SkillRegistry, dirs, keybindings::Shortcut};
use std::path::PathBuf;

type Catalog = Vec<(String, PathBuf)>;
pub(super) const SKILL_FIELDS: [Key; 3] = [Key::SkillName, Key::NoteSummary, Key::SkillBody];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SkillControl {
    Market,
    Create,
    Reload,
}

impl SkillControl {
    pub const ALL: [Self; 3] = [Self::Market, Self::Create, Self::Reload];
}

#[derive(Default)]
pub(super) struct Skills {
    pub rows: Catalog,
    pub form: Option<[Entity<Field>; 3]>,
    pub market: Option<Market>,
    pub cursor: Option<SkillControl>,
    pub busy: bool,
    pub status: Option<Key>,
    lifetime: CancellationToken,
}

impl Drop for Skills {
    fn drop(&mut self) {
        self.lifetime.cancel();
    }
}

fn skill_paths(root: Option<PathBuf>) -> Result<Vec<PathBuf>, Key> {
    let home = dirs::config_home().ok_or(Key::BadConfig)?;
    Ok(match root {
        Some(root) => dirs::skill_dirs(&root),
        None => vec![home.join("skills")],
    })
}

async fn catalog(paths: Vec<PathBuf>, save: Option<[String; 3]>) -> Result<Catalog, Key> {
    if let Some(fields) = save {
        let folder = paths.first().ok_or(Key::BadConfig)?.clone();
        tokio::task::spawn_blocking(move || settings::create_skill(&folder, fields))
            .await
            .map_err(|_| Key::ConfigFailed)??;
    }
    let mut registry = SkillRegistry::new();
    registry.load_from_dirs(&paths).await;
    Ok(registry.sources())
}

impl Desktop {
    pub(super) fn show_skills(&mut self, cx: &mut Context<Self>) {
        if self.skills.is_some() {
            return;
        }
        self.dismiss_transient_controls();
        self.navigation.cancel();
        self.clear_search(cx);
        self.skills = Some(Box::default());
        self.refocus = true;
        self.update_skills(None, cx);
    }

    pub(super) fn skills_back(&mut self, cx: &mut Context<Self>) {
        let Some(page) = &mut self.skills else { return };
        if page.market.is_some() {
            return self.market_back(cx);
        }
        if page.form.is_some() {
            if page.busy {
                return;
            }
            page.form = None;
            page.status = None;
        } else {
            self.skills = None;
        }
        self.refocus = true;
        cx.notify();
    }

    pub(super) fn activate_skill_control(&mut self, control: SkillControl, cx: &mut Context<Self>) {
        let Some(page) = &mut self.skills else { return };
        if page.busy || page.form.is_some() || page.market.is_some() {
            return;
        }
        page.cursor = Some(control);
        match control {
            SkillControl::Market => self.open_market(cx),
            SkillControl::Create => {
                page.form = Some(SKILL_FIELDS.map(|key| Field::new(key, false, cx)));
                page.status = None;
                self.refocus = true;
                cx.notify();
            }
            SkillControl::Reload => self.update_skills(None, cx),
        }
    }

    pub(super) fn save_skill(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.skills.as_ref().and_then(|page| page.form.as_ref()) else {
            return;
        };
        if form.iter().any(|field| field.read(cx).composing()) {
            return;
        }
        let fields = form.each_ref().map(|field| field.read(cx).text.clone());
        self.update_skills(Some(fields), cx);
    }

    fn update_skills(&mut self, save: Option<[String; 3]>, cx: &mut Context<Self>) {
        let root = self.extension_root();
        let Some(page) = &mut self.skills else { return };
        if page.busy || page.market.is_some() {
            return;
        }
        let saving = save.is_some();
        let lifetime = page.lifetime.clone();
        let task = async move { catalog(skill_paths(root)?, save).await };
        let job = if saving {
            self.workers.background(task)
        } else {
            self.workers.read(task)
        };
        page.busy = true;
        page.status = None;
        cx.notify();
        Self::on_config(job, cx, move |s, result, _| {
            let Some(page) = &mut s.skills else { return };
            if lifetime.is_cancelled() {
                return;
            }
            page.busy = false;
            match result {
                Ok(rows) => {
                    page.rows = rows;
                    page.form = None;
                    page.status = saving.then_some(Key::MarketInstalled);
                }
                Err(key) => page.status = Some(key),
            }
            if saving {
                s.refocus = true;
            }
        });
    }

    pub(super) fn skills_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = &mut self.skills else { return };
        if page.market.is_some() {
            return self.market_key(k, cx);
        }
        if let Some(form) = &page.form {
            if form.iter().any(|field| field.read(cx).composing()) {
                return;
            }
            match k.key.as_str() {
                _ if bindings::pressed(cx, k, Shortcut::Save) => self.save_skill(cx),
                "tab" if !page.busy => {
                    keyboard::cycle_focus(&form.each_ref(), k.modifiers.shift, w, cx);
                }
                "escape" => self.skills_back(cx),
                _ => return,
            }
        } else {
            match k.key.as_str() {
                "escape" => self.skills_back(cx),
                "up" | "down" | "tab" if !page.busy => {
                    let controls = SkillControl::ALL;
                    let current = controls.iter().position(|&item| Some(item) == page.cursor);
                    page.cursor =
                        keyboard::next_index(controls.len(), current, keyboard::backwards(k))
                            .map(|index| controls[index]);
                    cx.notify();
                }
                "enter" if !page.busy => {
                    let Some(control) = page.cursor else { return };
                    self.activate_skill_control(control, cx);
                }
                _ => return,
            }
        }
        cx.stop_propagation();
    }
}

#[cfg(test)]
mod tests {
    use super::catalog;
    use std::fs;

    #[tokio::test]
    async fn workspace_skills_override_user_entries() {
        let dir = tempfile::tempdir().unwrap();
        let paths = vec![dir.path().join("skills"), dir.path().join(".oven/skills")];
        let fields = ["docs".into(), "description".into(), "body".into()];
        let loaded = catalog(paths.clone(), Some(fields)).await.unwrap();
        let file = paths[1].join("docs/SKILL.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::copy(&loaded[0].1, &file).unwrap();
        assert_eq!(
            catalog(paths, None).await.unwrap(),
            vec![("docs".into(), file)]
        );
    }
}
