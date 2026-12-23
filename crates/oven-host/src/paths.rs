use std::{borrow::Cow, path::Path};

/// Human-readable spelling only. Keep the original path for I/O and identity.
pub fn display_path(path: impl AsRef<Path>) -> String {
    let text = path.as_ref().to_string_lossy();
    #[cfg(windows)]
    if let Some(plain) = windows_path(&text) {
        return plain.into_owned();
    }
    text.into_owned()
}

#[cfg(any(windows, test))]
fn windows_path(text: &str) -> Option<Cow<'_, str>> {
    let rest = text
        .strip_prefix(r"\\?\")
        .or_else(|| text.strip_prefix(r"\\?/"))
        .or_else(|| text.strip_prefix("//?/"))?;
    if let Some(share) = rest
        .strip_prefix(r"UNC\")
        .or_else(|| rest.strip_prefix("UNC/"))
    {
        return Some(Cow::Owned(format!(r"\\{share}")));
    }
    Some(Cow::Borrowed(rest))
}

/// Accept a displayed absolute path under a canonical project root.
/// This is a lexical operation. Callers still validate the resulting file.
pub fn project_relative<'a>(path: &'a Path, root: &Path) -> Option<&'a Path> {
    if let Ok(relative) = path.strip_prefix(root) {
        return Some(relative);
    }
    #[cfg(windows)]
    if path.is_absolute()
        && let Some(plain) = windows_path(root.to_str()?)
        && Path::new(plain.as_ref()).is_absolute()
    {
        return path.strip_prefix(plain.as_ref()).ok();
    }
    None
}

/// A working directory for external shells. Preserve verbatim drive paths
/// when removing the prefix could change the file selected by Windows.
pub fn shell_path(path: &Path) -> Cow<'_, Path> {
    #[cfg(windows)]
    {
        use std::{
            ffi::OsString,
            path::{Component, Prefix},
        };
        let mut parts = path.components();
        if let Some(Component::Prefix(prefix)) = parts.next()
            && let Prefix::VerbatimUNC(server, share) = prefix.kind()
        {
            let mut unc = OsString::from(r"\\");
            unc.push(server);
            unc.push(r"\");
            unc.push(share);
            unc.push(parts.as_path());
            return Cow::Owned(unc.into());
        }
        Cow::Borrowed(dunce::simplified(path))
    }
    #[cfg(not(windows))]
    Cow::Borrowed(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_drive_and_share_spellings() {
        for (raw, expected) in [
            (r"\\?\C:\", r"C:\"),
            (r"\\?/C:/project", "C:/project"),
            ("//?/C:/project", "C:/project"),
            (r"\\?\D:\项目 1\src\main.rs", r"D:\项目 1\src\main.rs"),
            (r"\\?\UNC\server\share\项目", r"\\server\share\项目"),
            (r"\\?\UNC\wsl$\Ubuntu\home", r"\\wsl$\Ubuntu\home"),
        ] {
            assert_eq!(windows_path(raw).as_deref(), Some(expected));
            assert!(windows_path(expected).is_none());
        }
        for raw in [r"\\.\pipe\oven", r"relative\file", r"dir\\?\x"] {
            assert!(windows_path(raw).is_none());
        }
    }

    #[test]
    fn project_paths_respect_component_boundaries() {
        let root = Path::new("project");
        assert_eq!(
            project_relative(Path::new("project/a"), root),
            Some(Path::new("a"))
        );
        assert_eq!(project_relative(Path::new("project2/a"), root), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn literal_backslashes_are_ordinary_filename_characters() {
        let name = r"\\?\C:\file";
        assert_eq!(display_path(name), name);
        assert_eq!(shell_path(Path::new(name)).as_ref(), Path::new(name));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_round_trip_into_project_links_and_shells() {
        for (root, plain) in [
            (r"\\?\C:\项目", r"C:\项目"),
            (r"\\?\UNC\server\share\project", r"\\server\share\project"),
        ] {
            let root = Path::new(root);
            assert_eq!(display_path(root), plain);
            assert_eq!(shell_path(root).as_ref(), Path::new(plain));
            let file = Path::new(plain).join("notes.md");
            assert_eq!(project_relative(&file, root), Some(Path::new("notes.md")));
            assert_eq!(
                project_relative(Path::new(r"C:\项目2\notes.md"), root),
                None
            );
        }
        let special = Path::new(r"\\?\C:\folder.");
        assert_eq!(display_path(special), r"C:\folder.");
        assert_eq!(shell_path(special).as_ref(), special);
    }
}
