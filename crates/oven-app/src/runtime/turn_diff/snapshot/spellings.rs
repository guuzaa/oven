//! Resolve spelling collisions using the directory entry, even when both
//! names can open the same file. Remember only names needed by this capture.
use oven_proto::Incomplete;
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap},
    io,
    path::Path,
    time::Instant,
};
use unicase::UniCase;

#[cfg(unix)]
use std::fs::File as Handle;
#[cfg(not(unix))]
use std::path::Path as Handle;

#[derive(Default)]
pub(super) struct Spellings {
    directories: HashMap<String, Directory>,
    precompose: bool,
}

#[derive(Default)]
struct Directory {
    found: HashMap<String, bool>,
    scanned: bool,
}

// Use the same equivalence for discovery and snapshot collisions. Most
// directory entries are already lowercase ASCII and need no allocation.
fn folded(name: &str) -> Cow<'_, str> {
    if name
        .bytes()
        .all(|b| b.is_ascii() && !b.is_ascii_uppercase())
    {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(UniCase::new(name).to_folded_case())
    }
}

impl Spellings {
    pub fn new(paths: &BTreeSet<String>, precompose: bool) -> Self {
        let mut seen = HashMap::new();
        let mut names = Self {
            precompose,
            ..Self::default()
        };
        for path in paths {
            if let Some(other) = seen.insert(folded(path), path) {
                names.require(path, other);
                names.require(other, path);
            }
        }
        names
    }

    fn require(&mut self, path: &str, other: &str) {
        let mut start = 0;
        for (name, alt) in path.split('/').zip(other.split('/')) {
            if name != alt {
                let parent = &path[..start];
                self.directories
                    .entry(parent.to_owned())
                    .or_default()
                    .found
                    .insert(name.into(), false);
            }
            start += name.len() + 1;
        }
    }

    pub fn check(&mut self, parent: &str, name: &str, dir: &Handle) -> io::Result<()> {
        let Some(names) = self.directories.get_mut(parent) else {
            return Ok(());
        };
        if !names.scanned {
            entries(dir, self.precompose, |name| {
                if let Some(found) = names.found.get_mut(name) {
                    *found = true;
                }
            })?;
            names.scanned = true;
        }
        if names.found.get(name) == Some(&false) {
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(())
    }
}

// Git for macOS may report NFC names even when readdir returns decomposed
// Unicode. Do not merge distinct names on other filesystems or fold case here.
fn git_name(name: &str, precompose: bool) -> Cow<'_, str> {
    #[cfg(target_os = "macos")]
    if precompose && !name.is_ascii() {
        use unicode_normalization::UnicodeNormalization;
        return Cow::Owned(name.nfc().collect());
    }
    #[cfg(not(target_os = "macos"))]
    let _ = precompose;
    Cow::Borrowed(name)
}

fn entries(dir: &Handle, precompose: bool, mut visit: impl FnMut(&str)) -> io::Result<()> {
    #[cfg(unix)]
    for entry in rustix::fs::Dir::read_from(dir)? {
        if let Ok(name) = entry?.file_name().to_str() {
            visit(&git_name(name, precompose));
        }
    }
    #[cfg(not(unix))]
    for entry in dir.read_dir()? {
        if let Some(name) = entry?.file_name().to_str() {
            visit(&git_name(name, precompose));
        }
    }
    Ok(())
}

// Each directory on the way to a tracked file is read once. Only
// retain matches for requested components, never the directory's full listing.
pub(in super::super) fn tracked_aliases(
    root: &Path,
    data: &[u8],
    precompose: bool,
    deadline: Instant,
) -> (Vec<String>, Option<Incomplete>) {
    let paths = data
        .split(|&b| b == 0)
        .filter_map(|p| std::str::from_utf8(p).ok())
        .filter(|p| crate::session::changes::valid_path(p))
        .map(|p| (p, p))
        .collect::<Vec<_>>();
    let mut pending = vec![(String::new(), paths)];
    let mut aliases = Vec::new();
    let mut incomplete = None;
    while let Some((parent, paths)) = pending.pop() {
        if Instant::now() >= deadline {
            return (aliases, Some(Incomplete::Limit));
        }
        let mut matches = HashMap::new();
        for (_, path) in &paths {
            let component = path.split('/').next().unwrap();
            matches.insert(folded(component), None);
        }
        let result = visit_directory(root, &parent, precompose, |name| {
            let key = folded(name);
            if let Some(slot) = matches.get_mut(key.as_ref()) {
                if slot.is_some() {
                    // A case-sensitive directory can contain both names.
                    matches.remove(key.as_ref());
                } else {
                    *slot = Some(name.to_owned());
                }
            }
        });
        match result {
            Ok(()) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                ) =>
            {
                continue;
            }
            Err(_) => {
                // A symlink or inaccessible parent cannot establish any
                // spellings here. Keep Git's candidates and scan siblings.
                incomplete = Some(Incomplete::Unreadable);
                continue;
            }
        }
        let mut children = HashMap::new();
        let prefix = if parent.is_empty() {
            parent
        } else {
            parent + "/"
        };
        for (tracked, path) in paths {
            let (first, rest) = path.split_once('/').unwrap_or((path, ""));
            let Some(Some(name)) = matches.get(folded(first).as_ref()) else {
                continue;
            };
            if rest.is_empty() {
                if tracked.strip_prefix(&prefix) != Some(name.as_str()) {
                    aliases.push(tracked.to_owned());
                    aliases.push(format!("{prefix}{name}"));
                }
            } else {
                children
                    .entry(name)
                    .or_insert_with(Vec::new)
                    .push((tracked, rest));
            }
        }
        for (name, paths) in children {
            pending.push((format!("{prefix}{name}"), paths));
        }
    }
    (aliases, incomplete)
}

fn visit_directory(
    root: &Path,
    parent: &str,
    precompose: bool,
    visit: impl FnMut(&str),
) -> io::Result<()> {
    #[cfg(unix)]
    let dir = if parent.is_empty() {
        Handle::open(root)?
    } else {
        super::open(root, parent, &mut Spellings::default())?
    };
    #[cfg(not(unix))]
    let dir = super::checked_path(root, parent, &mut Spellings::default(), true)?;
    entries(&dir, precompose, visit)
}

#[cfg(test)]
mod tests {
    use super::Spellings;

    #[test]
    fn directory_rename_only_checks_the_parent_and_shares_name_lookups() {
        let paths = ["lib/a", "Lib/a", "lib/b", "Lib/b", "other/file"]
            .map(String::from)
            .into();
        let names = Spellings::new(&paths, false);
        assert_eq!(names.directories.len(), 1);
        assert_eq!(names.directories[""].found.len(), 2);
        assert!(names.directories[""].found.contains_key("lib"));
        assert!(names.directories[""].found.contains_key("Lib"));
    }

    #[test]
    fn disabled_precomposition_preserves_the_directory_entry() {
        let name = "e\u{301}A";
        assert_eq!(super::git_name(name, false), name);
        #[cfg(target_os = "macos")]
        assert_eq!(super::git_name(name, true), "éA");
    }
}
