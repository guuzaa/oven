use super::mcp;
use crate::desktop::{Desktop, Field, Key};
use crate::runtime::settings;
use gpui::{Context, Entity};
use oven_app::config::AppConfig;
use std::path::PathBuf;

#[derive(Default)]
pub(in crate::desktop) struct Catalog {
    pub mcp: String,
    pub servers: Vec<mcp::Server>,
}

pub(in crate::desktop) struct Extensions {
    pub fields: Vec<Entity<Field>>,
    pub catalog: Catalog,
    pub busy: bool,
    pub editing: bool,
    pub server: Option<mcp::Form>,
    pub removing: Option<usize>,
    pub status: Option<Key>,
}

async fn catalog(paths: Vec<PathBuf>, save: Option<(String, Vec<String>)>) -> Result<Catalog, Key> {
    let mut data = Catalog::default();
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
    Ok(data)
}

impl Extensions {
    fn new(cx: &mut Context<Desktop>) -> Self {
        Self {
            fields: vec![Field::new(Key::McpToml, false, cx)],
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
    pub(in crate::desktop) fn load_mcp(&mut self, cx: &mut Context<Self>) {
        self.preferences.extension = Some(Extensions::new(cx));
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
            let mut files = vec![settings::path()?];
            files.extend(root.map(|r| AppConfig::default_project_config_path(&r)));
            catalog(files, input).await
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
    use super::catalog;
    use std::fs;

    #[tokio::test]
    async fn workspace_servers_override_user_entries() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("config.toml");
        let workspace = dir.path().join(".oven.toml");
        fs::write(&workspace, "[mcps.docs]\nurl='https://example.org/mcp'").unwrap();
        let input = "[mcps.docs]\ncommand='test'".to_owned();
        let files = vec![user, workspace.clone()];
        let loaded = catalog(files.clone(), Some((String::new(), vec![input])))
            .await
            .unwrap();
        assert_eq!(loaded.servers.len(), 1);
        assert_eq!(loaded.servers[0].name, "docs");
        assert!(loaded.servers[0].remote());
        assert_eq!(loaded.servers[0].workspace.as_ref(), Some(&workspace));
        assert!(loaded.mcp.contains("command"));
        assert_eq!(catalog(files, None).await.unwrap().servers, loaded.servers);
    }
}
