//! Edit one user server without rebuilding the other MCP tables or their secrets.
use crate::desktop::{Desktop, Field, Key};
use gpui::Context;
use oven_app::McpServerConfig;
use std::path::PathBuf;
use toml_edit::{Array, DocumentMut, Item, Table, value};

#[derive(Debug, PartialEq)]
pub(in crate::desktop) struct Server {
    pub name: String,
    pub config: McpServerConfig,
    pub workspace: Option<PathBuf>,
}

impl Server {
    pub fn remote(&self) -> bool {
        self.config
            .url
            .as_deref()
            .is_some_and(|url| !url.trim().is_empty())
    }
}

pub(in crate::desktop) struct Form {
    pub original: Option<String>,
    pub remote: bool,
}

impl Form {
    pub fn fields(&self) -> &'static [(usize, Key)] {
        if self.remote {
            &[(0, Key::McpName), (3, Key::McpRemote)]
        } else {
            &[(0, Key::McpName), (1, Key::McpCommand), (2, Key::McpArgs)]
        }
    }

    pub fn apply(
        &self,
        source: &str,
        fields: &[String],
        servers: &[Server],
    ) -> Result<String, Key> {
        let [name, command, args, endpoint] = fields else {
            return Err(Key::BadMcp);
        };
        let name = name.trim();
        if name.is_empty() || name.contains(['\r', '\n']) {
            return Err(Key::McpBadName);
        }
        if self.original.as_deref() != Some(name) && servers.iter().any(|s| s.name == name) {
            return Err(Key::McpDuplicate);
        }
        let mut doc = source.parse::<DocumentMut>().map_err(|_| Key::BadMcp)?;
        if !doc.contains_key("mcps") {
            let mut table = Table::new();
            table.set_implicit(true);
            doc["mcps"] = Item::Table(table);
        }
        let entries = doc["mcps"].as_table_like_mut().ok_or(Key::BadMcp)?;
        if self.original.as_deref() != Some(name) {
            if entries.contains_key(name) {
                return Err(Key::McpDuplicate);
            }
            let entry = match &self.original {
                Some(old) => entries.remove(old).ok_or(Key::ConfigChanged)?,
                None => Item::Table(Table::new()),
            };
            entries.insert(name, entry);
        }
        let entry = entries
            .get_mut(name)
            .and_then(Item::as_table_like_mut)
            .ok_or(Key::BadMcp)?;
        if self.remote {
            let endpoint = endpoint.trim();
            let url = url::Url::parse(endpoint).map_err(|_| Key::McpBadUrl)?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.has_host()
                || endpoint.contains(char::is_whitespace)
            {
                return Err(Key::McpBadUrl);
            }
            entry.insert("url", value(endpoint));
        } else {
            let command = command.trim();
            if command.is_empty() || command.contains(['\r', '\n']) {
                return Err(Key::McpBadCommand);
            }
            entry.remove("url");
            entry.insert("command", value(command));
            // Leave complex, existing arguments untouched on unrelated edits.
            let original = self
                .original
                .as_ref()
                .and_then(|id| servers.iter().find(|s| s.name == *id));
            if original.is_none_or(|s| s.config.args.join("\n") != *args) {
                let args = args.lines().collect::<Array>();
                if args.is_empty() {
                    entry.remove("args");
                } else {
                    entry.insert("args", value(args));
                }
            }
        }
        Ok(doc.to_string())
    }
}

pub(super) fn remove(source: &str, name: &str) -> Result<String, Key> {
    let mut doc = source.parse::<DocumentMut>().map_err(|_| Key::BadMcp)?;
    let entries = doc
        .get_mut("mcps")
        .and_then(Item::as_table_like_mut)
        .ok_or(Key::ConfigChanged)?;
    entries.remove(name).ok_or(Key::ConfigChanged)?;
    if entries.is_empty() {
        doc.remove("mcps");
    }
    Ok(doc.to_string())
}

impl Desktop {
    pub(in crate::desktop) fn edit_server(&mut self, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(ext) = &mut self.preferences.extension else {
            return;
        };
        if ext.busy {
            return;
        }
        let server = index.map(|i| &ext.catalog.servers[i]);
        if server.is_some_and(|s| s.workspace.is_some()) {
            return;
        }
        ext.server = Some(Form {
            original: server.map(|s| s.name.clone()),
            remote: server.is_some_and(Server::remote),
        });
        ext.removing = None;
        ext.status = None;
        ext.editing = true;
        ext.fields = [
            Key::McpNameExample,
            Key::McpCommandExample,
            Key::McpArgsExample,
            Key::McpUrl,
        ]
        .map(|key| Field::new(key, false, cx))
        .into();
        if let Some(s) = server {
            let values = [
                s.name.clone(),
                s.config.command.clone(),
                s.config.args.join("\n"),
                s.config.url.clone().unwrap_or_default(),
            ];
            for (field, value) in ext.fields.iter().zip(values) {
                field.update(cx, |f, cx| f.set(value, cx));
            }
        }
        self.refocus = true;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Form, Key, remove};
    use crate::runtime::settings::mcp_config;
    use oven_app::config::AppConfig;

    #[test]
    fn form_roundtrip_preserves_other_servers_and_advanced_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        let source = "[mcps.docs]\ncommand='old'\n[mcps.docs.env]\nKEEP='value'\n[mcps.web]\nurl='https://example.org/old'\nheaders={Authorization='kept'}\n";
        std::fs::write(&path, format!("# untouched\nmax_iters = 50\n{source}")).unwrap();
        let initial = mcp_config(&path, None).unwrap();
        let local = Form {
            original: Some("docs".into()),
            remote: false,
        };
        let changed = local
            .apply(
                &initial,
                &["docs.v2", "npx", "-y\npath with spaces", ""].map(String::from),
                &[],
            )
            .unwrap();
        let remote = Form {
            original: Some("web".into()),
            remote: true,
        };
        let changed = remote
            .apply(
                &changed,
                &["web", "", "", "https://example.org/new"].map(String::from),
                &[],
            )
            .unwrap();
        let saved = mcp_config(&path, Some((initial, changed))).unwrap();
        let parsed: AppConfig = toml::from_str(&saved).unwrap();
        assert_eq!(parsed.mcps["docs.v2"].command, "npx");
        assert_eq!(parsed.mcps["docs.v2"].args, ["-y", "path with spaces"]);
        assert_eq!(parsed.mcps["docs.v2"].env["KEEP"], "value");
        assert_eq!(parsed.mcps["web"].headers["Authorization"], "kept");
        assert_eq!(
            parsed.mcps["web"].url.as_deref(),
            Some("https://example.org/new")
        );
        let remaining = remove(&saved, "docs.v2").unwrap();
        let saved = mcp_config(&path, Some((saved, remaining))).unwrap();
        let parsed: AppConfig = toml::from_str(&saved).unwrap();
        assert_eq!(parsed.mcps.len(), 1);
        assert!(parsed.mcps.contains_key("web"));
        assert!(
            std::fs::read_to_string(&path)
                .unwrap()
                .starts_with("# untouched\nmax_iters = 50")
        );
    }

    #[test]
    fn form_validates_new_servers_and_rejects_duplicate_names() {
        let mut form = Form {
            original: None,
            remote: false,
        };
        let mut fields = ["", "echo", "", ""].map(String::from);
        assert_eq!(form.apply("", &fields, &[]), Err(Key::McpBadName));
        fields[0] = "docs".into();
        let added = form.apply("", &fields, &[]).unwrap();
        assert_eq!(form.apply(&added, &fields, &[]), Err(Key::McpDuplicate));
        fields[1].clear();
        assert_eq!(form.apply("", &fields, &[]), Err(Key::McpBadCommand));
        form.remote = true;
        fields[3] = "file:///etc".into();
        assert_eq!(form.apply("", &fields, &[]), Err(Key::McpBadUrl));
        fields[3] = "https://example.org/mcp".into();
        let added = form.apply("", &fields, &[]).unwrap();
        let parsed: AppConfig = toml::from_str(&added).unwrap();
        assert_eq!(parsed.mcps["docs"].url.as_deref(), Some(fields[3].as_str()));
        assert_eq!(remove(&added, "docs").unwrap(), "");
    }
}
