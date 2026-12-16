//! Capture every executable byte before review. Modules resolve only inside the snapshot.
use serde::Deserialize;
use std::fmt::Write;
use std::path::Path;

const LIMIT: usize = 256 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Package {
    plugin: Header,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    id: String,
    api: u32,
    capabilities: Vec<String>,
    version: String,
}

fn read(path: &Path) -> Result<String, String> {
    let meta = path
        .symlink_metadata()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    if !meta.is_file() || meta.len() > LIMIT as u64 {
        return Err(format!(
            "expected regular file up to 256 KiB: {}",
            path.display()
        ));
    }
    std::fs::read_to_string(path).map_err(|e| e.to_string())
}

fn name(path: &Path) -> Result<&str, String> {
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| {
            !s.is_empty()
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
        .ok_or_else(|| format!("invalid resource name {}", path.display()))
}

fn files(dir: &Path) -> Result<Vec<std::path::PathBuf>, String> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    if dir.is_symlink() {
        return Err("linked resource directories are unsupported".into());
    }
    let mut entries = dir
        .read_dir()
        .map_err(|e| e.to_string())?
        .map(|e| e.map(|v| v.path()))
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    entries.sort();
    Ok(entries)
}

fn literal(text: &str) -> String {
    let mut sep = String::new();
    while text.contains(&format!("]{sep}]")) || text.ends_with(&format!("]{sep}")) {
        sep.push('=');
    }
    format!("[{sep}[\n{text}]{sep}]")
}

pub(super) fn source(path: &Path) -> Result<String, String> {
    if path.is_file() {
        let text = read(path)?;
        if path.extension().is_some_and(|e| e == "md") {
            let id = name(path)?;
            return Ok(format!(
                "-- @plugin {id}\n-- @api 1\n-- @capabilities prompt\noven.register_prompt({{name='{id}', template={}}})",
                literal(&text)
            ));
        }
        return Ok(text);
    }
    let raw = read(&path.join("plugin.toml"))?;
    let header = toml::from_str::<Package>(&raw)
        .map_err(|e| e.to_string())?
        .plugin;
    if header.version.is_empty()
        || header.id.contains(char::is_whitespace)
        || header
            .capabilities
            .iter()
            .any(|s| s.contains([',', '\n', '\r']))
    {
        return Err("invalid package metadata".into());
    }
    let mut src = format!(
        "-- @plugin {}\n-- @api {}\n-- @capabilities {}\n-- manifest\nlocal manifest={}\n",
        header.id,
        header.api,
        header.capabilities.join(", "),
        literal(&raw)
    );
    src.push_str(
        r#"
local modules, loaded, loading = {}, {}, {}
local function require(name)
    if loaded[name] ~= nil then return loaded[name] end
    assert(modules[name], "unknown local module")
    assert(not loading[name], "recursive module")
    loading[name] = true
    local result = modules[name]()
    loading[name] = nil
    loaded[name] = result
    return result
end
"#,
    );
    for dir in ["lua", "prompts", "skills"] {
        for file in files(&path.join(dir))? {
            if file.is_symlink() {
                return Err("linked resources are unsupported".into());
            }
            let id = name(&file)?;
            match dir {
                "lua" if file.extension().is_some_and(|e| e == "lua") => {
                    writeln!(src, "modules['{id}']=function()\n{}\nend", read(&file)?).unwrap();
                }
                "prompts" if file.extension().is_some_and(|e| e == "md") => {
                    writeln!(
                        src,
                        "oven.register_prompt({{name='{id}',template={}}})",
                        literal(&read(&file)?)
                    )
                    .unwrap();
                }
                "skills" if file.is_dir() => {
                    writeln!(
                        src,
                        "oven.skills['{id}']={}",
                        literal(&read(&file.join("SKILL.md"))?)
                    )
                    .unwrap();
                }
                _ => return Err(format!("unsupported resource {}", file.display())),
            }
            if src.len() > LIMIT {
                return Err("package exceeds 256 KiB".into());
            }
        }
    }
    src.push_str(&read(&path.join("init.lua"))?);
    if src.len() > LIMIT {
        return Err("package exceeds 256 KiB".into());
    }
    Ok(src)
}

#[cfg(test)]
mod tests {
    use super::source;
    use crate::PluginHandle;
    use serde_json::{Value, json};
    #[tokio::test]
    async fn package_uses_captured_local_resources() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        for d in ["lua", "prompts", "skills/check"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        std::fs::write(
            dir.join("plugin.toml"),
            "[plugin]\nid='sample'\nversion='1'\napi=1\ncapabilities=['command','prompt']",
        )
        .unwrap();
        std::fs::write(dir.join("lua/helper.lua"), "return 'ok'").unwrap();
        std::fs::write(dir.join("skills/check/SKILL.md"), "Check tests").unwrap();
        std::fs::write(dir.join("prompts/note.md"), "note ]] $ARGUMENTS").unwrap();
        std::fs::write(dir.join("init.lua"),"oven.register_command({name='sample',run=function() return require('helper') .. oven.skills.check end})").unwrap();
        let captured = source(dir).unwrap();
        std::fs::write(dir.join("lua/helper.lua"), "error('changed')").unwrap();
        assert_ne!(captured, source(dir).unwrap());
        let plugin = PluginHandle::load(captured, |_| {}).await.unwrap();
        assert_eq!(
            plugin
                .call("command:sample", Value::Null, Value::Null)
                .await
                .unwrap(),
            "okCheck tests"
        );
        assert_eq!(
            plugin
                .call("prompt:note", Value::Null, json!("arg"))
                .await
                .unwrap(),
            "note ]] arg"
        );
    }
}
