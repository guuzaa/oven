//! Discover bundled definitions at build time. Adding a Lua tool needs no Rust entry.
use std::{env, fs, path::PathBuf};

fn main() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/tools");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| {
            p.extension().is_some_and(|s| s == "lua") && p.file_name().unwrap() != "init.lua"
        })
        .collect();
    files.sort();
    let mut source = fs::read_to_string(dir.join("init.lua")).unwrap();
    for file in files {
        source.push_str("\ndo\n");
        source.push_str(&fs::read_to_string(file).unwrap());
        source.push_str("\nend\n");
    }
    source.push_str("return tools");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("tools.lua"),
        source,
    )
    .unwrap();
}
