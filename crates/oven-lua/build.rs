//! Discover bundled definitions at build time. Adding a Lua tool needs no Rust entry.
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn scripts(dir: &Path) -> Vec<PathBuf> {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.extension().is_some_and(|s| s == "lua") && p.file_name().unwrap() != "init.lua"
        })
        .collect();
    files.sort();
    files
}

fn append_scripts(dir: &Path, source: &mut String) {
    for file in scripts(dir) {
        source.push_str("\ndo\n");
        source.push_str(&fs::read_to_string(file).unwrap());
        source.push_str("\nend\n");
    }
}

fn main() {
    let manifest = env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR");
    let runtime = PathBuf::from(manifest).join("../../runtime");
    let init = runtime.join("tools/init.lua");
    let mut source = fs::read_to_string(&init)
        .unwrap_or_else(|err| panic!("failed to read {}: {err}", init.display()));
    append_scripts(&runtime.join("lib"), &mut source);
    append_scripts(&runtime.join("tools"), &mut source);
    source.push_str("return tools");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("tools.lua"), source).unwrap();
    let commands = scripts(&runtime.join("commands"))
        .into_iter()
        .map(|path| format!("include_str!({path:?})"))
        .collect::<Vec<_>>()
        .join(",");
    fs::write(out.join("commands.rs"), format!("&[{commands}]")).unwrap();
}
