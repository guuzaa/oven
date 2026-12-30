use super::{Section, market::Market, mcp};
use crate::desktop::{Desktop, Field, Key};
use crate::runtime::settings;
use gpui::{Context, Entity};
use oven_app::{SkillRegistry, config::AppConfig, dirs};
use std::path::PathBuf;

#[derive(Default)]
pub(in crate::desktop) struct Catalog {
    pub mcp: String,
    pub servers: Vec<mcp::Server>,
    pub rows: Vec<(String, PathBuf)>,
}

pub(in crate::desktop) struct Extensions {
    pub market: Option<Box<Market>>,
    pub fields: Vec<Entity<Field>>,
    pub catalog: Catalog,
    pub busy: bool,
    pub editing: bool,
    pub server: Option<mcp::Form>,
    pub removing: Option<usize>,
    pub status: Option<Key>,
}

pub(super) async fn catalog(
    section: Section,
    paths: Vec<PathBuf>,
    save: Option<(String, Vec<String>)>,
) -> Result<Catalog, Key> {
    let mut data = Catalog::default();
    if section == Section::Mcp {
        let user = paths[0].clone();
        let workspace = if let Some(file) = paths.get(1) {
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
        let overrides = workspace
            .as_ref()
            .map(|p| {
                p.mcps
                    .keys()
                    .cloned()
                    .collect::<std::collections::BTreeSet<_>>()
            })
            .unwrap_or_default();
        if let Some(workspace) = workspace {
            config.merge(workspace);
        }
        for (id, server) in config.mcps {
            data.servers.push(mcp::Server {
                workspace: overrides.contains(&id).then(|| paths[1].clone()),
                name: id,
                config: server,
            });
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

pub(super) fn skill_paths(root: Option<PathBuf>) -> Result<Vec<PathBuf>, Key> {
    let home = dirs::config_home().ok_or(Key::BadConfig)?;
    Ok(match root {
        Some(root) => dirs::skill_dirs(&root),
        None => vec![home.join("skills")],
    })
}

impl Extensions {
    pub(super) fn new(section: Section, cx: &mut Context<Desktop>) -> Self {
        let labels: &[Key] = if section == Section::Mcp {
            &[Key::McpToml]
        } else {
            &[Key::SkillName, Key::NoteSummary, Key::SkillBody]
        };
        Self {
            market: None,
            fields: labels
                .iter()
                .map(|&key| Field::new(key, false, cx))
                .collect(),
            catalog: Catalog::default(),
            busy: false,
            editing: false,
            server: None,
            removing: None,
            status: None,
        }
    }
}

impl Desktop {
    pub(super) fn extension_root(&self) -> Option<PathBuf> {
        self.active.and_then(|i| {
            let session = &self.sessions[&i];
            (!session.frame.levels.permissions.settings.guard_context())
                .then(|| session.root.clone())
        })
    }

    pub(in crate::desktop) fn load_extensions(&mut self, section: Section, cx: &mut Context<Self>) {
        self.preferences.extension = Some(Extensions::new(section, cx));
        self.extension_task(false, None, cx);
    }
    pub(in crate::desktop) fn edit_extension(&mut self, editing: bool, cx: &mut Context<Self>) {
        let Some(ext) = &mut self.preferences.extension else {
            return;
        };
        if ext.busy {
            return;
        }
        if ext.server.take().is_some() {
            ext.fields = vec![Field::new(Key::McpToml, false, cx)];
        }
        ext.removing = None;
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
    pub(in crate::desktop) fn save_extension(&mut self, cx: &mut Context<Self>) {
        self.extension_task(true, None, cx);
    }
    pub(in crate::desktop) fn remove_server(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(ext) = &mut self.preferences.extension else {
            return;
        };
        if ext.busy || ext.catalog.servers[index].workspace.is_some() {
            return;
        }
        if ext.removing == Some(index) {
            self.extension_task(true, Some(index), cx);
        } else {
            ext.removing = Some(index);
            cx.notify();
        }
    }
    fn extension_task(&mut self, save: bool, remove: Option<usize>, cx: &mut Context<Self>) {
        let root = self.extension_root();
        let Some(section) = self.preferences.section else {
            return;
        };
        let Some(ext) = &mut self.preferences.extension else {
            return;
        };
        if ext.busy
            || (save
                && remove.is_none()
                && (!ext.editing || ext.fields.iter().any(|f| f.read(cx).composing())))
        {
            return;
        }
        let input = if save {
            let mut values = ext
                .fields
                .iter()
                .map(|f| f.read(cx).text.clone())
                .collect::<Vec<_>>();
            let source = &ext.catalog.mcp;
            let result = if let Some(index) = remove {
                Some(mcp::remove(source, &ext.catalog.servers[index].name))
            } else {
                ext.server
                    .as_ref()
                    .map(|form| form.apply(source, &values, &ext.catalog.servers))
            };
            match result {
                Some(Ok(text)) => values = vec![text],
                Some(Err(key)) => {
                    ext.status = Some(key);
                    cx.notify();
                    return;
                }
                None => {}
            }
            Some((source.clone(), values))
        } else {
            None
        };
        ext.busy = true;
        ext.status = None;
        let token = ext.fields[0].clone();
        let task = async move {
            let paths = if section == Section::Mcp {
                let mut files = vec![settings::path()?];
                files.extend(root.map(|r| AppConfig::default_project_config_path(&r)));
                files
            } else {
                skill_paths(root)?
            };
            catalog(section, paths, input).await
        };
        let job = if save {
            self.workers.background(task)
        } else {
            self.workers.read(task)
        };
        cx.notify();
        Self::on_config(job, cx, move |s, result, cx| {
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
                    ext.removing = None;
                    if ext.server.take().is_some() {
                        ext.fields = vec![Field::new(Key::McpToml, false, cx)];
                    }
                    for field in &ext.fields {
                        field.update(cx, |f, cx| f.set(String::new(), cx));
                    }
                    ext.status = save.then_some(Key::ConfigSaved);
                }
                Err(key) => ext.status = Some(key),
            }
            s.refocus = true;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Section, catalog};
    use std::fs;

    #[tokio::test]
    async fn workspace_extensions_override_user_entries() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("config.toml");
        let workspace = dir.path().join(".oven.toml");
        fs::write(&workspace, "[mcps.docs]\nurl='https://example.org/mcp'").unwrap();
        let input = "[mcps.docs]\ncommand='test'".to_owned();
        let files = vec![user, workspace.clone()];
        let loaded = catalog(
            Section::Mcp,
            files.clone(),
            Some((String::new(), vec![input])),
        )
        .await
        .unwrap();
        assert_eq!(loaded.servers.len(), 1);
        assert_eq!(loaded.servers[0].name, "docs");
        assert!(loaded.servers[0].remote());
        assert_eq!(loaded.servers[0].workspace.as_ref(), Some(&workspace));
        assert!(loaded.mcp.contains("command"));
        assert_eq!(
            catalog(Section::Mcp, files, None).await.unwrap().servers,
            loaded.servers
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
