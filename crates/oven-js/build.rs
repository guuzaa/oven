use std::{env, fs, io, path::PathBuf};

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
    fs::write(out.join("tools.js"), bundle)?;
    let commands = scripts("../../runtime/commands")?;
    fs::write(out.join("commands.rs"), format!("&{commands:?}"))
}
