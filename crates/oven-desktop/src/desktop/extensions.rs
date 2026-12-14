use super::{Desktop, Field, Key, Section};
use crate::runtime::settings;
use gpui::{Context, Entity};
use oven_app::{SkillRegistry, config::AppConfig, dirs};
use std::path::PathBuf;

#[derive(Default)]
pub(super) struct Catalog {
    pub mcp: String,
    pub rows: Vec<(String, PathBuf)>,
}

pub(super) struct Extensions {
    pub fields: Vec<Entity<Field>>,
    pub catalog: Catalog,
    pub busy: bool,
    pub editing: bool,
    pub status: Option<Key>,
}

async fn catalog(
    section: Section,
    paths: Vec<PathBuf>,
    save: Option<(String, Vec<String>)>,
) -> Result<Catalog, Key> {
    let mut data = Catalog::default();
    if section == Section::Mcp {
        let user = paths[0].clone();
        let project = if let Some(file) = paths.get(1) {
            AppConfig::load_file(file)
                .await
                .map_err(|_| Key::BadConfig)?
        } else {
            None
        };
        data.mcp = tokio::task::spawn_blocking(move || {
            settings::mcp_config(&user, save.map(|(old, mut fields)| (old, fields.remove(0))))
        })
        .await
        .map_err(|_| Key::ConfigFailed)??;
        let mut config: AppConfig = toml::from_str(&data.mcp).map_err(|_| Key::BadConfig)?;
        let overrides = project
            .as_ref()
            .map(|p| {
                p.mcps
                    .keys()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>()
            })
            .unwrap_or_default();
        if let Some(project) = project {
            config.merge(project);
        }
        for (id, server) in config.mcps {
            let kind = if server.url.as_deref().is_some_and(|v| !v.trim().is_empty()) {
                "HTTP"
            } else {
                "stdio"
            };
            let file = &paths[usize::from(overrides.contains(&id))];
            data.rows.push((format!("{id} · {kind}"), file.clone()));
        }
    } else {
        if let Some((_, fields)) = save {
            let folder = paths[0].clone();
            tokio::task::spawn_blocking(move || {
                settings::create_skill(&folder, fields.try_into().map_err(|_| Key::BadSkill)?)
            })
            .await
            .map_err(|_| Key::ConfigFailed)??;
        }
        let mut registry = SkillRegistry::new();
        registry.load_from_dirs(&paths).await;
        data.rows = registry.sources();
    }
    Ok(data)
}

impl Desktop {
    pub(super) fn load_extensions(&mut self, section: Section, cx: &mut Context<Self>) {
        let labels: &[Key] = if section == Section::Mcp {
            &[Key::NoteBody]
        } else {
            &[Key::SkillName, Key::NoteSummary, Key::NoteBody]
        };
        self.preferences.extension = Some(Extensions {
            fields: labels
                .iter()
                .map(|&key| Field::new(key, false, cx))
                .collect(),
            catalog: Catalog::default(),
            busy: false,
            editing: false,
            status: None,
        });
        self.extension_task(false, cx);
    }
    pub(super) fn edit_extension(&mut self, editing: bool, cx: &mut Context<Self>) {
        let Some(ext) = &mut self.preferences.extension else {
            return;
        };
        if ext.busy {
            return;
        }
        ext.editing = editing;
        ext.status = None;
        for (i, field) in ext.fields.iter().enumerate() {
            field.update(cx, |f, cx| {
                f.set(
                    if editing && i == 0 {
                        ext.catalog.mcp.clone()
                    } else {
                        String::new()
                    },
                    cx,
                )
            });
        }
        self.refocus = true;
        cx.notify();
    }
    pub(super) fn save_extension(&mut self, cx: &mut Context<Self>) {
        self.extension_task(true, cx);
    }
    fn extension_task(&mut self, save: bool, cx: &mut Context<Self>) {
        let Some(section) = self.preferences.section else {
            return;
        };
        let Some(ext) = &mut self.preferences.extension else {
            return;
        };
        if ext.busy || (save && (!ext.editing || ext.fields.iter().any(|f| f.read(cx).composing())))
        {
            return;
        }
        ext.busy = true;
        ext.status = None;
        let input = save.then(|| {
            (
                ext.catalog.mcp.clone(),
                ext.fields.iter().map(|f| f.read(cx).text.clone()).collect(),
            )
        });
        let token = ext.fields[0].clone();
        let root = self.active.map(|i| self.chats[&i].root.clone());
        let job = self.workers.rt.spawn(async move {
            let paths = if section == Section::Mcp {
                let mut files = vec![settings::path()?];
                files.extend(root.map(|r| AppConfig::default_project_config_path(&r)));
                files
            } else if let Some(root) = root {
                dirs::config_home().ok_or(Key::BadConfig)?;
                dirs::skill_dirs(&root)
            } else {
                vec![dirs::config_home().ok_or(Key::BadConfig)?.join("skills")]
            };
            catalog(section, paths, input).await
        });
        cx.notify();
        cx.spawn(async move |view, cx| {
            let result = job.await.unwrap_or(Err(Key::ConfigFailed));
            let _ = view.update(cx, |s, cx| {
                let Some(ext) = &mut s.preferences.extension else {
                    return;
                };
                if ext.fields[0] != token {
                    return;
                }
                ext.busy = false;
                match result {
                    Ok(data) => {
                        ext.catalog = data;
                        ext.editing = false;
                        for field in &ext.fields {
                            field.update(cx, |f, cx| f.set(String::new(), cx));
                        }
                        ext.status = save.then_some(Key::ConfigSaved);
                    }
                    Err(key) => ext.status = Some(key),
                }
                s.refocus = true;
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{Section, catalog};
    use std::fs;

    #[tokio::test]
    async fn project_extensions_override_user_entries() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("config.toml");
        let project = dir.path().join(".oven.toml");
        fs::write(&project, "[mcps.docs]\nurl='https://example.org/mcp'").unwrap();
        let input = "[mcps.docs]\ncommand='test'".to_owned();
        let files = vec![user, project.clone()];
        let loaded = catalog(
            Section::Mcp,
            files.clone(),
            Some((String::new(), vec![input])),
        )
        .await
        .unwrap();
        assert_eq!(loaded.rows, vec![("docs · HTTP".into(), project)]);
        assert!(loaded.mcp.contains("command"));
        assert_eq!(
            catalog(Section::Mcp, files, None).await.unwrap().rows,
            loaded.rows
        );

        let skills = vec![dir.path().join("skills"), dir.path().join(".oven/skills")];
        let fields = vec!["docs".into(), "description".into(), "body".into()];
        let loaded = catalog(
            Section::Skills,
            skills.clone(),
            Some((String::new(), fields)),
        )
        .await
        .unwrap();
        let file = skills[1].join("docs/SKILL.md");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::copy(&loaded.rows[0].1, &file).unwrap();
        assert_eq!(
            catalog(Section::Skills, skills, None).await.unwrap().rows,
            vec![("docs".into(), file)]
        );
    }
}
