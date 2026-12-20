use rquickjs::{Context, Function, Runtime};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

fn scripts(dir: &str) -> io::Result<Vec<(String, String)>> {
    println!("cargo:rerun-if-changed={dir}");
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let file = entry?.path();
        if file.extension().is_none_or(|ext| ext != "js") {
            continue;
        }
        let name = file
            .file_stem()
            .unwrap()
            .to_str()
            .expect("UTF-8 script name");
        assert!(
            name.bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        );
        files.push((name.to_owned(), fs::read_to_string(file)?));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    Ok(files)
}

// Only repository-owned scripts run here. Keep the executable bundle for
// previews, custom roles and tool calls, and embed portable JSON for startup.
fn tool_metadata(out: &Path, bundle: &str) -> io::Result<()> {
    let profile = "../../runtime/js/profile.js";
    println!("cargo:rerun-if-changed={profile}");
    let profile = fs::read_to_string(profile)?;
    let runtime = Runtime::new().map_err(io::Error::other)?;
    let context = Context::full(&runtime).map_err(io::Error::other)?;
    let (catalog, presets) = context.with(|ctx| -> rquickjs::Result<(String, String)> {
        ctx.eval::<(), _>(bundle)?;
        let init: Function = ctx.eval(profile)?;
        ctx.globals().set("initProfile", init)?;
        let catalog = ctx.eval("inspect('', 'catalog', '')")?;
        let presets = ctx.eval(r#"
            const {agents} = JSON.parse(initProfile({}, true).profile());
            const roles = agents.map(({name, description, read_only}) => ({name, description, read_only}));
            const presets = {};
            for (const [name, tool] of Object.entries(tools)) {
                if (tool.configurable) presets[name] = tool.configure(roles);
            }
            JSON.stringify([roles, presets])
        "#)?;
        Ok((catalog, presets))
    }).map_err(io::Error::other)?;
    fs::write(out.join("catalog.json"), catalog)?;
    fs::write(out.join("presets.json"), presets)
}

fn main() -> io::Result<()> {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut bundle = fs::read_to_string("../../runtime/tools/init.js")?;
    for (name, source) in scripts("../../runtime/tools")? {
        if name == "init" {
            continue;
        }
        let source = source.trim_end().trim_end_matches(';');
        bundle.push_str(&format!("\nregister('{name}',\n{source}\n);\n"));
    }
    tool_metadata(&out, &bundle)?;
    fs::write(out.join("tools.js"), bundle)?;
    let commands = scripts("../../runtime/commands")?;
    fs::write(out.join("commands.rs"), format!("&{commands:?}"))
}
