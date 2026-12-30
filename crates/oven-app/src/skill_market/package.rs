use super::{MAX_ARCHIVE, MarketError};
use crate::{SKILL_FILE, capabilities::skills::parse_description, dirs, trust::hidden_label_char};
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use tempfile::Builder;
use zip::ZipArchive;

const MAX_FILES: usize = 256;
const MAX_EXPANDED: u64 = 16 * 1024 * 1024;
const MAX_DOCUMENT: usize = 128 * 1024;
const MAX_PATH: usize = 512;
const MAX_DEPTH: usize = 16;
const MAX_NAME: usize = 128;
const ORIGIN: &str = ".oven-source.json";
const UNIX_TYPE: u32 = 0o170000;
const DIRECTORY: u32 = 0o040000;
const REGULAR_FILE: u32 = 0o100000;

/// A reviewed snapshot. All files are validated before the first filesystem write.
#[derive(Debug)]
pub struct Package {
    name: String,
    document: String,
    files: BTreeMap<String, Vec<u8>>,
    origin: String,
}

fn portable_component(part: &str) -> bool {
    if part.is_empty()
        || part.ends_with(['.', ' '])
        || part.contains(['\\', ':', '<', '>', '"', '|', '?', '*'])
        || part.chars().any(hidden_label_char)
    {
        return false;
    }
    let stem = part
        .split('.')
        .next()
        .unwrap_or_default()
        .trim_end()
        .to_ascii_uppercase();
    !matches!(
        stem.as_str(),
        "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$"
    ) && !stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|suffix| {
            suffix.len() == 1 && suffix.as_bytes()[0].is_ascii_digit()
                || matches!(suffix, "¹" | "²" | "³")
        })
}

pub(super) fn valid_name(name: &str) -> bool {
    name.len() <= MAX_NAME
        && !name.starts_with('.')
        && portable_component(name)
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn unpack(bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, MarketError> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|_| MarketError::Package)?;
    if archive.len() > MAX_FILES {
        return Err(MarketError::Limit);
    }
    archive
        .validate_header_consistency()
        .map_err(|_| MarketError::Package)?;
    let mut remaining = MAX_EXPANDED;
    let mut paths = HashSet::new();
    let mut files = BTreeMap::new();
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|_| MarketError::Package)?;
        let name = entry.name().map_err(|_| MarketError::Package)?;
        let path = name.strip_suffix('/').unwrap_or(&name);
        let kind = entry.unix_mode().unwrap_or_default() & UNIX_TYPE;
        if !matches!(kind, 0 | REGULAR_FILE | DIRECTORY)
            || entry.is_symlink()
            || entry.encrypted()
            || entry.enclosed_name().is_none()
            || path.len() > MAX_PATH
            || path.split('/').count() > MAX_DEPTH
            || !path.split('/').all(portable_component)
            || !paths.insert(path.to_lowercase())
        {
            return Err(MarketError::Package);
        }
        if entry.is_dir() {
            continue;
        }
        let path = path.to_owned();
        let size = entry.size();
        remaining = remaining.checked_sub(size).ok_or(MarketError::Limit)?;
        let mut data = Vec::with_capacity(size as usize);
        entry
            .take(size + 1)
            .read_to_end(&mut data)
            .map_err(|_| MarketError::Package)?;
        if data.len() as u64 != size {
            return Err(MarketError::Package);
        }
        files.insert(path, data);
    }
    if files.contains_key(SKILL_FILE) {
        return Ok(files);
    }
    // ModelScope wraps all files under a single directory tagged with a revision.
    let (root, _) = files
        .keys()
        .next()
        .and_then(|path| path.split_once('/'))
        .ok_or(MarketError::Package)?;
    let prefix = format!("{root}/");
    files
        .into_iter()
        .map(|(path, bytes)| {
            let relative = path.strip_prefix(&prefix).ok_or(MarketError::Package)?;
            Ok((relative.to_owned(), bytes))
        })
        .collect()
}

impl Package {
    /// Decode on a blocking worker. The archive may have one enclosing directory.
    pub fn from_zip(name: String, url: String, bytes: &[u8]) -> Result<Self, MarketError> {
        if !valid_name(&name) {
            return Err(MarketError::Package);
        }
        if bytes.len() > MAX_ARCHIVE {
            return Err(MarketError::Limit);
        }
        let mut files = unpack(bytes)?;
        let raw = files.remove(SKILL_FILE).ok_or(MarketError::Package)?;
        if raw.len() > MAX_DOCUMENT {
            return Err(MarketError::Limit);
        }
        let document = String::from_utf8(raw).map_err(|_| MarketError::Package)?;
        if parse_description(&document).is_none()
            || files.keys().any(|path| path.eq_ignore_ascii_case(ORIGIN))
        {
            return Err(MarketError::Package);
        }
        let origin = json!({
            "url": url,
            "archive_sha256": format!("{:x}", Sha256::digest(bytes)),
        })
        .to_string();
        Ok(Self {
            name,
            document,
            files,
            origin,
        })
    }

    pub fn document(&self) -> &str {
        &self.document
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn attachments(&self) -> impl ExactSizeIterator<Item = &str> {
        self.files.keys().map(String::as_str)
    }

    /// Publish in the user config home, outside any project overlay. Staging next
    /// to skills keeps partially written directories invisible to SkillRegistry.
    pub fn install(&self, home: &Path) -> Result<PathBuf, MarketError> {
        let skills = home.join("skills");
        for dir in [home, &skills] {
            dirs::create_private_dir(dir).map_err(|_| MarketError::Write)?;
            if !dir.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                return Err(MarketError::Write);
            }
        }
        let target = skills.join(&self.name);
        if target.symlink_metadata().is_ok() {
            return Err(MarketError::Exists);
        }
        let stage = Builder::new()
            .prefix(".skill-")
            .tempdir_in(home)
            .map_err(|_| MarketError::Write)?;
        self.write_to(stage.path())
            .map_err(|_| MarketError::Write)?;
        publish(stage.path(), &target).map_err(|e| {
            if e.kind() == io::ErrorKind::AlreadyExists || target.symlink_metadata().is_ok() {
                MarketError::Exists
            } else {
                MarketError::Write
            }
        })?;
        let _ = stage.keep();
        Ok(target.join(SKILL_FILE))
    }

    fn write_to(&self, stage: &Path) -> io::Result<()> {
        for (name, data) in &self.files {
            let path = stage.join(name);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            File::create_new(path)?.write_all(data)?;
        }
        File::create_new(stage.join(ORIGIN))?.write_all(self.origin.as_bytes())?;
        File::create_new(stage.join(SKILL_FILE))?.write_all(self.document.as_bytes())
    }
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
fn publish(stage: &Path, target: &Path) -> io::Result<()> {
    Ok(renameat_with(
        CWD,
        stage,
        CWD,
        target,
        RenameFlags::NOREPLACE,
    )?)
}

#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
fn publish(stage: &Path, target: &Path) -> io::Result<()> {
    fs::rename(stage, target)
}

#[cfg(test)]
pub(super) mod tests {
    use super::{MAX_DOCUMENT, MAX_EXPANDED, MAX_FILES, MarketError, ORIGIN, Package, SKILL_FILE};
    use crate::SkillRegistry;
    use std::fs;
    use std::io::{Cursor, Write};
    use zip::{ZipWriter, write::SimpleFileOptions};

    pub const DOC: &str = "---\ndescription: Test instructions\n---\nTest body\n";
    const URL: &str = "https://example.org/skills/owner/review";

    pub fn archive(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        for &(name, body) in entries {
            zip.start_file(name, SimpleFileOptions::default()).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn review(bytes: &[u8]) -> Result<Package, MarketError> {
        Package::from_zip("review".into(), URL.into(), bytes)
    }

    #[tokio::test]
    async fn publishes_only_the_reviewed_package_and_never_overwrites() {
        let home = tempfile::tempdir().unwrap();
        let bytes = archive(&[
            ("wrapper/SKILL.md", DOC),
            ("wrapper/ref/info.txt", "example"),
        ]);
        let package = review(&bytes).unwrap();
        assert_eq!(package.document(), DOC);
        assert_eq!(package.attachments().collect::<Vec<_>>(), ["ref/info.txt"]);
        let skills = home.path().join("skills");
        assert!(!skills.exists());
        let path = package.install(home.path()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), DOC);
        assert_eq!(
            fs::read_to_string(skills.join("review/ref/info.txt")).unwrap(),
            "example"
        );
        assert!(
            fs::read_to_string(skills.join("review").join(ORIGIN))
                .unwrap()
                .contains(URL)
        );
        let mut registry = SkillRegistry::new();
        registry.load_from_dirs(&[skills]).await;
        assert_eq!(registry.ids(), ["review"]);
        fs::write(&path, "edited").unwrap();
        assert_eq!(package.install(home.path()), Err(MarketError::Exists));
        assert_eq!(fs::read_to_string(path).unwrap(), "edited");
    }

    #[test]
    fn rejects_unsafe_names_and_invalid_instructions() {
        let bytes = archive(&[(SKILL_FILE, DOC)]);
        for name in [
            "",
            "..",
            "../other",
            "x/y",
            "bad\\path",
            "C:",
            "NUL",
            "con.txt",
            "x.",
        ] {
            assert_eq!(
                Package::from_zip(name.into(), URL.into(), &bytes).unwrap_err(),
                MarketError::Package
            );
        }
        for path in [
            "../other",
            "a/../file",
            "/etc/hosts",
            "C:/x",
            "a\\x",
            "a//x",
            "reports/image\u{202e}gpj.js",
            "reports/log\u{2028}2",
            "scripts/run\u{200b}.py",
            "skill.md",
            ORIGIN,
        ] {
            let bytes = archive(&[(SKILL_FILE, DOC), (path, "outside")]);
            assert_eq!(review(&bytes).unwrap_err(), MarketError::Package, "{path}");
        }
        for entries in [
            vec![(SKILL_FILE, "no metadata")],
            vec![("a/SKILL.md", DOC), ("b/other", "x")],
            vec![("empty.txt", "x")],
        ] {
            assert_eq!(
                review(&archive(&entries)).unwrap_err(),
                MarketError::Package
            );
        }
        assert_eq!(review(b"invalid zip").unwrap_err(), MarketError::Package);
    }

    #[test]
    fn rejects_links_and_excessive_expansion() {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        zip.add_symlink("other", "../target", SimpleFileOptions::default())
            .unwrap();
        zip.start_file(SKILL_FILE, SimpleFileOptions::default())
            .unwrap();
        zip.write_all(DOC.as_bytes()).unwrap();
        assert_eq!(
            review(&zip.finish().unwrap().into_inner()).unwrap_err(),
            MarketError::Package
        );
        let large = "x".repeat(MAX_DOCUMENT + 1);
        assert_eq!(
            review(&archive(&[(SKILL_FILE, &large)])).unwrap_err(),
            MarketError::Limit
        );
        let names: Vec<_> = (0..MAX_FILES).map(|i| format!("file-{i}")).collect();
        let mut entries = vec![(SKILL_FILE, DOC)];
        entries.extend(names.iter().map(|s| (s.as_str(), "")));
        assert_eq!(review(&archive(&entries)).unwrap_err(), MarketError::Limit);
        let bomb = "x".repeat(MAX_EXPANDED as usize);
        assert_eq!(
            review(&archive(&[(SKILL_FILE, DOC), ("big", &bomb)])).unwrap_err(),
            MarketError::Limit
        );
    }

    #[test]
    fn failed_write_leaves_no_partial_skill_or_staging_directory() {
        let home = tempfile::tempdir().unwrap();
        let package = review(&archive(&[
            (SKILL_FILE, DOC),
            ("file", "x"),
            ("file/sub", "x"),
        ]))
        .unwrap();
        assert_eq!(package.install(home.path()), Err(MarketError::Write));
        assert_eq!(fs::read_dir(home.path()).unwrap().count(), 1);
        assert_eq!(fs::read_dir(home.path().join("skills")).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlinked_skills_directory() {
        use std::os::unix::fs::symlink;
        let home = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        symlink(other.path(), home.path().join("skills")).unwrap();
        let package = review(&archive(&[(SKILL_FILE, DOC)])).unwrap();
        assert_eq!(package.install(home.path()), Err(MarketError::Write));
        assert_eq!(fs::read_dir(other.path()).unwrap().count(), 0);
    }
}
