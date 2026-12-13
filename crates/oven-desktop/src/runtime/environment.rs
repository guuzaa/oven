//! Inspect the GUI process's PATH without executing programs or loading shell profiles.
use std::{env, ffi::OsStr, path::PathBuf};

pub type Tools = Vec<(&'static str, Option<PathBuf>)>;

pub fn inspect() -> Tools {
    inspect_path(&env::var_os("PATH").unwrap_or_default())
}

fn inspect_path(path: &OsStr) -> Tools {
    let dirs: Vec<_> = env::split_paths(path).filter(|p| p.is_absolute()).collect();
    let find = |name: &str| {
        dirs.iter()
            .map(|dir| dir.join(format!("{name}{}", env::consts::EXE_SUFFIX)))
            .find(|file| {
                let Ok(meta) = file.metadata() else {
                    return false;
                };
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if meta.permissions().mode() & 0o111 == 0 {
                        return false;
                    }
                }
                meta.is_file()
            })
    };
    #[cfg(windows)]
    let shell = find("powershell");
    #[cfg(not(windows))]
    let shell = find("bash").or_else(|| find("sh"));
    vec![
        ("Shell", shell),
        ("Git", find("git")),
        ("ripgrep", find("rg")),
        ("Cargo", find("cargo")),
    ]
}

#[test]
fn paths_ignore_relative_entries_and_keep_unicode_and_spaces() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("中文 路径");
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join(format!("git{}", env::consts::EXE_SUFFIX));
    std::fs::write(&file, "").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(inspect_path(dir.as_os_str())[1].1.is_none());
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = env::join_paths([PathBuf::from("."), dir]).unwrap();
    let tools = inspect_path(&path);
    assert_eq!(tools[1].1.as_ref(), Some(&file));
    assert!(tools[0].1.is_none());
}
