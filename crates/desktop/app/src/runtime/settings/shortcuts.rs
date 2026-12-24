use super::{CONFIG_EDIT, Key, persist, read, resolve};
use oven_app::keybindings::{Client, Keymap, Shortcut};
use std::io::Write;
use std::path::Path;
use toml_edit::{Array, DocumentMut, Item, Table, value};

pub fn save(path: &Path, old: &Keymap, new: &Keymap) -> Result<Keymap, Key> {
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    let path = resolve(path)?;
    let source = read(&path)?;
    let client = old.client;
    let mut merged = Keymap::parse(client, &source).map_err(|_| Key::ConfigChanged)?;
    let mut doc = source
        .parse::<DocumentMut>()
        .map_err(|_| Key::ConfigChanged)?;
    let defaults = Keymap::defaults(client);
    if new.client != client {
        return Err(Key::ConfigFailed);
    }
    if !doc.contains_key("version") {
        doc["version"] = value(1);
    }
    let section = doc
        .entry(client.table())
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()
        .ok_or(Key::ConfigFailed)?;
    for id in Shortcut::for_client(client) {
        if old.keys(id) == new.keys(id) {
            continue;
        }
        if old.keys(id) != merged.keys(id) {
            return Err(Key::ConfigChanged);
        }
        merged.set(id, new.keys(id).to_vec());
        if new.keys(id) == defaults.keys(id) {
            section.remove(id.id());
        } else {
            let mut array: Array = new.keys(id).iter().map(ToString::to_string).collect();
            let item = section.entry(id.id()).or_insert(Item::None);
            if let Some(existing) = item.as_value() {
                *array.decor_mut() = existing.decor().clone();
            }
            *item = value(array);
        }
    }
    merged.validate().map_err(|_| Key::ConfigChanged)?;
    let text = doc.to_string();
    if old != new && source != text {
        persist(&path, &source, &text)?;
    }
    Ok(merged)
}

/// Back up the exact bytes before replacing a broken table. A parseable file
/// keeps the other client and any unknown actions.
pub fn recover(path: &Path, client: Client) -> Result<bool, Key> {
    let _guard = CONFIG_EDIT.lock().map_err(|_| Key::ConfigFailed)?;
    let path = resolve(path)?;
    let source = read(&path).map_err(|_| Key::ConfigFailed)?;
    if Keymap::parse(client, &source).is_ok() {
        return Err(Key::ConfigChanged);
    }
    let mut doc = source.parse::<DocumentMut>().ok();
    let both = doc.is_none();
    if let Some(table) = doc.as_mut() {
        if table
            .get("version")
            .is_some_and(|v| v.as_integer() != Some(1))
        {
            return Err(Key::ConfigChanged);
        }
        if let Some(section) = table
            .get_mut(client.table())
            .and_then(Item::as_table_like_mut)
        {
            for id in Shortcut::for_client(client) {
                section.remove(id.id());
            }
        } else {
            table.remove(client.table());
        }
    }
    let text = doc.unwrap_or_default().to_string();
    Keymap::parse(client, &text).map_err(|_| Key::ConfigFailed)?;
    let mut backup = tempfile::Builder::new()
        .prefix("keybindings-")
        .suffix(".toml.bak")
        .tempfile_in(path.parent().ok_or(Key::ConfigFailed)?)
        .map_err(|_| Key::ConfigFailed)?;
    backup
        .write_all(source.as_bytes())
        .and_then(|_| backup.as_file().sync_all())
        .map_err(|_| Key::ConfigFailed)?;
    backup.keep().map_err(|_| Key::ConfigFailed)?;
    persist(&path, &source, &text)?;
    Ok(both)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_tables_support_editing_and_reset_without_losing_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keybindings.toml");
        let source = "desktop = { 'future.action' = ['f2'] }\n";
        std::fs::write(&path, source).unwrap();
        let original = Keymap::parse(Client::Desktop, source).unwrap();
        let mut edited = original.clone();
        edited.set(Shortcut::New, vec![]);
        save(&path, &original, &edited).unwrap();
        assert_eq!(
            Keymap::parse(Client::Desktop, &read(&path).unwrap()).unwrap(),
            edited
        );
        save(&path, &edited, &original).unwrap();
        let reset = read(&path).unwrap();
        assert!(reset.contains("future.action") && !reset.contains("chat.new"));
    }

    #[test]
    fn overrides_keep_foreign_keys_and_detect_concurrent_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keybindings.toml");
        let default = Keymap::defaults(Client::Desktop);
        save(&path, &default, &default).unwrap();
        assert!(!path.exists());
        let source =
            "# my bindings\n[tui]\n\"mode.next\"=['f6']\n[desktop]\n\"future.action\"=['f2']\n";
        std::fs::write(&path, source).unwrap();
        let mut edited = default.clone();
        edited.set(Shortcut::New, vec![]);
        save(&path, &default, &edited).unwrap();
        let read = std::fs::read_to_string(&path).unwrap();
        assert!(
            read.contains("# my bindings")
                && read.contains("future.action")
                && read.contains("mode.next")
        );
        assert_eq!(Keymap::parse(Client::Desktop, &read).unwrap(), edited);
        assert_eq!(save(&path, &default, &edited), Err(Key::ConfigChanged));
        save(&path, &edited, &default).unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains("chat.new"));
        std::fs::write(&path, "[broken").unwrap();
        assert!(save(&path, &default, &edited).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[broken");
    }

    #[test]
    fn recovery_preserves_other_tables_and_rejects_future_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("keybindings.toml");
        let original = "[desktop]\n\"chat.new\"=['mod+c']\n[tui]\n\"mode.next\"=['f8']";
        std::fs::write(&path, original).unwrap();
        assert!(!recover(&path, Client::Desktop).unwrap());
        let repaired = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            Keymap::parse(Client::Tui, &repaired)
                .unwrap()
                .primary(Shortcut::Mode),
            "F8"
        );
        assert!(
            std::fs::read_dir(dir.path())
                .unwrap()
                .flatten()
                .any(|f| std::fs::read_to_string(f.path()).unwrap() == original)
        );
        std::fs::write(&path, "version=2").unwrap();
        assert!(recover(&path, Client::Desktop).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "version=2");
    }
}
