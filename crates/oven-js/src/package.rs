//! Capture every executable byte before review. Modules resolve only inside the snapshot.
use serde::Deserialize;
use std::fmt::Write;
use std::path::Path;

use crate::LIMIT;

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
        .map_err(|e| format!("{}: {e}", oven_host::display_path(path)))?;
    if !meta.is_file() || meta.len() > LIMIT as u64 {
        return Err(format!(
            "expected regular file up to 256 KiB: {}",
            oven_host::display_path(path)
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
        .ok_or_else(|| format!("invalid resource name {}", oven_host::display_path(path)))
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
    serde_json::to_string(text).unwrap()
}
pub(super) fn source(path: &Path) -> Result<String, String> {
    if path.is_file() {
        let text = read(path)?;
        if path.extension().is_some_and(|e| e == "md") {
            let id = name(path)?;
            return Ok(format!(
                "// @plugin {id}\n// @api 1\n// @capabilities prompt\noven.registerPrompt({{name:'{id}', template:{}}})",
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
        "// @plugin {}\n// @api {}\n// @capabilities {}\n// manifest\nconst manifest={}\n",
        header.id,
        header.api,
        header.capabilities.join(", "),
        literal(&raw)
    );
    src.push_str(
        r#"
const modules=Object.create(null), loaded=new Map(), loading=new Set();
function require(id) {
 if(loaded.has(id)) return loaded.get(id);
 if(!modules[id]) throw Error("unknown local module");
 if(loading.has(id)) throw Error("recursive module");
 loading.add(id);
 try { const v=modules[id](); loaded.set(id,v);return v; }
 finally {loading.delete(id)}
}

"#,
    );
    for dir in ["js", "prompts", "skills"] {
        for file in files(&path.join(dir))? {
            if file.is_symlink() {
                return Err("linked resources are unsupported".into());
            }
            let id = name(&file)?;
            match dir {
                "js" if file.extension().is_some_and(|e| e == "js") => {
                    writeln!(src, "modules['{id}']=function(){{\n{}\n}};", read(&file)?).unwrap();
                }
                "prompts" if file.extension().is_some_and(|e| e == "md") => {
                    writeln!(
                        src,
                        "oven.registerPrompt({{name:'{id}',template:{}}})",
                        literal(&read(&file)?)
                    )
                    .unwrap();
                }
                "skills" if file.is_dir() => {
                    writeln!(
                        src,
                        "oven.skills['{id}']={};",
                        literal(&read(&file.join("SKILL.md"))?)
                    )
                    .unwrap();
                }
                _ => {
                    return Err(format!(
                        "unsupported resource {}",
                        oven_host::display_path(&file)
                    ));
                }
            }
            if src.len() > LIMIT {
                return Err("package exceeds 256 KiB".into());
            }
        }
    }
    src.push_str(&read(&path.join("init.js"))?);
    if src.len() > LIMIT {
        return Err("package exceeds 256 KiB".into());
    }
    Ok(src)
}
