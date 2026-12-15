//! Discover bundled definitions at build time. Adding a Lua tool needs no Rust entry.
use std::{
    env, fs,
    path::{Path, PathBuf},
};

fn append_scripts(dir: &Path, source: &mut String) {
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.extension().is_some_and(|s| s == "lua") && p.file_name().unwrap() != "init.lua"
        })
        .collect();
    files.sort();
    for file in files {
        source.push_str("\ndo\n");
        source.push_str(&fs::read_to_string(file).unwrap());
        source.push_str("\nend\n");
    }
}

fn main() {
    let runtime = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime");
    let mut source = fs::read_to_string(runtime.join("tools/init.lua")).unwrap();
    append_scripts(&runtime.join("lib"), &mut source);
    append_scripts(&runtime.join("tools"), &mut source);
    source.push_str("return tools");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("tools.lua"),
        source,
    )
    .unwrap();
}
