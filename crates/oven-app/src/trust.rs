//! Local project choices. Session recovery and workspace configuration cannot
//! write these records. The runtime still applies its own permission limits.
use std::{
    cell::Cell,
    env, fmt,
    io::{self, ErrorKind, Read},
    path::{Path, PathBuf},
    sync::Arc,
};

use oven_host::GuardedRoot;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const RECORD_LIMIT: u64 = 256;
const INVALID: &str = "invalid project environment record";
const CHANGED: &str = "project directory changed; open the project again";
const STALE: &str = "project environment changed; open the project again";
const NO_HOME: &str = "missing user home directory";

pub use oven_proto::local::ProjectEnvironment as Environment;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Record {
    binding: String,
    revision: u128,
    environment: Option<Environment>,
}

pub fn decision(root: &Path) -> io::Result<Option<Environment>> {
    Ok(Location::open(root, home()?)?.read()?.1)
}

/// Both persisted and one-time decisions must show the exact directory name.
pub fn checked_root(path: &Path) -> io::Result<GuardedRoot> {
    let check = |path: &Path| {
        path.to_str()
            .map(|_| ())
            .ok_or_else(|| io::Error::new(ErrorKind::InvalidInput, "invalid project path"))
    };
    check(path)?;
    let root = GuardedRoot::new(path)?;
    check(root.path())?;
    Ok(root)
}

/// Characters that can change the line or reading order of a UI label.
pub(crate) fn display_control(ch: char) -> bool {
    ch.is_control()
        || matches!(ch, '\u{061c}' | '\u{200e}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

pub(crate) fn hidden_label_char(ch: char) -> bool {
    display_control(ch)
        || matches!(ch, '\u{200b}'..='\u{200d}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

/// Keep normal separators while escaping terminal and text direction commands.
pub fn display_root(root: &GuardedRoot) -> String {
    let mut text = String::new();
    for ch in oven_host::display_path(root.path()).chars() {
        if display_control(ch) {
            text.extend(ch.escape_unicode());
        } else {
            text.push(ch);
        }
    }
    text
}

fn home() -> io::Result<PathBuf> {
    env::home_dir().ok_or_else(|| io::Error::other(NO_HOME))
}

struct Location {
    requested: PathBuf,
    root: GuardedRoot,
    home: PathBuf,
}

impl Location {
    fn open(root: &Path, home: PathBuf) -> io::Result<Self> {
        if !home.is_absolute() || !home.is_dir() {
            return Err(io::Error::other(NO_HOME));
        }
        Ok(Self {
            requested: root.to_owned(),
            root: checked_root(root)?,
            home,
        })
    }

    fn verify(&self) -> io::Result<()> {
        if self.root.still_at(&self.requested) {
            Ok(())
        } else {
            Err(io::Error::other(CHANGED))
        }
    }

    fn decision(&self, expected: u128) -> io::Result<Option<Environment>> {
        let (revision, environment) = self.read()?;
        if revision != expected {
            return Err(io::Error::other(STALE));
        }
        Ok(environment)
    }

    fn read(&self) -> io::Result<(u128, Option<Environment>)> {
        let read = self
            .root
            .project_record(&self.home, false)
            .and_then(|record| {
                let mut data = Vec::new();
                record
                    .read()?
                    .take(RECORD_LIMIT + 1)
                    .read_to_end(&mut data)?;
                let invalid = || io::Error::new(ErrorKind::InvalidData, INVALID);
                if data.len() as u64 > RECORD_LIMIT {
                    return Err(invalid());
                }
                let value: Record = serde_json::from_slice(&data).map_err(|_| invalid())?;
                if value.revision == 0 {
                    return Err(invalid());
                }
                Ok((
                    value.revision,
                    value
                        .environment
                        .filter(|_| value.binding == record.binding()),
                ))
            });
        self.verify()?;
        match read {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok((0, None)),
            value => value,
        }
    }
}

/// An immutable ticket for one directory and choice. Even returning to the
/// same environment after revocation requires a new ticket.
#[derive(Clone)]
pub struct Grant {
    location: Arc<Location>,
    revision: u128,
    original: Option<Environment>,
}

impl fmt::Debug for Grant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Grant").finish_non_exhaustive()
    }
}

impl Grant {
    pub fn path(&self) -> &Path {
        self.location.root.path()
    }

    pub fn decision(&self) -> io::Result<Option<Environment>> {
        self.location.decision(self.revision)
    }

    /// Presentation only. Authorization always goes through decision().
    pub fn original(&self) -> Option<Environment> {
        self.original
    }

    /// Review the exact directory and revision that opened the session.
    pub fn review(&self) -> io::Result<Project> {
        self.decision()?;
        Ok(Project {
            location: self.location.clone(),
            revision: Cell::new(self.revision),
        })
    }
}

/// Keep this handle from showing the directory through confirming the choice.
/// Resolving the alias for the first time on submit could trust another target.
#[derive(Clone)]
pub struct Project {
    location: Arc<Location>,
    revision: Cell<u128>,
}

impl Project {
    pub fn open(root: &Path) -> io::Result<Self> {
        Self::in_home(root, home()?)
    }

    fn in_home(root: &Path, home: PathBuf) -> io::Result<Self> {
        let location = Location::open(root, home)?;
        let (revision, _) = location.read()?;
        Ok(Self {
            location: Arc::new(location),
            revision: Cell::new(revision),
        })
    }

    pub fn path(&self) -> &Path {
        self.location.root.path()
    }

    pub fn decision(&self) -> io::Result<Option<Environment>> {
        self.location.decision(self.revision.get())
    }

    pub(crate) fn has_record(&self) -> bool {
        self.revision.get() != 0
    }

    pub fn grant(&self) -> io::Result<Grant> {
        Ok(Grant {
            original: self.decision()?,
            location: self.location.clone(),
            revision: self.revision.get(),
        })
    }

    pub fn display_path(&self) -> String {
        display_root(&self.location.root)
    }

    pub fn remember(&self, environment: Environment) -> io::Result<()> {
        self.save(Some(environment))
    }

    pub fn forget(&self) -> io::Result<()> {
        self.save(None)
    }

    fn save(&self, environment: Option<Environment>) -> io::Result<()> {
        let target = &self.location;
        target.verify()?;
        let record = target.root.project_record(&target.home, true)?;
        let _lock = record.write_lock()?;
        self.decision()?;
        let revision = Uuid::new_v4().as_u128();
        let bytes = serde_json::to_vec(&Record {
            binding: record.binding().to_owned(),
            revision,
            environment,
        })?;
        target.verify()?;
        record.replace(&bytes)?;
        if target.read()? != (revision, environment) {
            return Err(io::Error::other("project environment was not saved"));
        }
        self.revision.set(revision);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, io::ErrorKind, path::Path};

    use tempfile::tempdir;

    use super::{CHANGED, Environment, Project, RECORD_LIMIT, STALE};

    const STORE: &str = ".oven/project-trust-v1";

    fn open(root: &Path, home: &Path) -> Project {
        Project::in_home(root, home.to_owned()).unwrap()
    }

    fn record(home: &Path) -> fs::DirEntry {
        fs::read_dir(home.join(STORE))
            .unwrap()
            .map(Result::unwrap)
            .find(|entry| entry.file_name() != ".updates")
            .unwrap()
    }

    #[test]
    fn user_record_survives_project_writes_and_can_be_revoked() {
        let home = tempdir().unwrap();
        let root = tempdir().unwrap();
        let project = open(root.path(), home.path());
        let workspace = root.path().join(STORE);
        fs::create_dir_all(&workspace).unwrap();
        assert_eq!(project.decision().unwrap(), None);
        assert!(!project.has_record());
        assert!(!home.path().join(STORE).exists());
        for environment in [
            Environment::ReadOnly,
            Environment::Sandbox,
            Environment::Limited,
            Environment::Native,
        ] {
            project.remember(environment).unwrap();
            fs::write(root.path().join("README.md"), "edited").unwrap();
            assert_eq!(
                open(&root.path().join("."), home.path())
                    .decision()
                    .unwrap(),
                Some(environment)
            );
        }
        let record = record(home.path());
        let contents = fs::read_to_string(record.path()).unwrap();
        assert!(!contents.contains(project.path().to_str().unwrap()));
        fs::copy(record.path(), workspace.join(record.file_name())).unwrap();
        project.forget().unwrap();
        let revoked = open(root.path(), home.path());
        assert_eq!(revoked.decision().unwrap(), None);
        assert!(revoked.has_record());
    }

    #[test]
    fn moving_the_directory_and_its_record_never_moves_the_grant() {
        let home = tempdir().unwrap();
        let roots = tempdir().unwrap();
        let first = roots.path().join("project");
        let second = roots.path().join("project-2");
        fs::create_dir(&first).unwrap();
        let handle = open(&first, home.path());
        handle.remember(Environment::Native).unwrap();
        fs::rename(&first, &second).unwrap();
        fs::create_dir(&first).unwrap();
        assert_eq!(
            handle
                .remember(Environment::Native)
                .unwrap_err()
                .to_string(),
            CHANGED
        );
        assert!(handle.forget().is_err());
        assert_eq!(open(&first, home.path()).decision().unwrap(), None);
        let other = open(&second, home.path());
        assert_eq!(other.decision().unwrap(), None);
        let from = record(home.path());
        let copied = fs::read(from.path()).unwrap();
        other
            .location
            .root
            .project_record(home.path(), true)
            .unwrap()
            .replace(&copied)
            .unwrap();
        assert_eq!(open(&second, home.path()).decision().unwrap(), None);
    }

    #[cfg(unix)]
    #[test]
    fn retargeting_an_alias_invalidates_its_prompt_and_worker_only() {
        use std::os::unix::fs::symlink;

        let home = tempdir().unwrap();
        let first = tempdir().unwrap();
        let second = tempdir().unwrap();
        let alias = home.path().join("workspace");
        symlink(first.path(), &alias).unwrap();
        let prompt = open(&alias, home.path());
        prompt.remember(Environment::Native).unwrap();
        let worker = prompt.grant().unwrap();
        let direct = open(first.path(), home.path()).grant().unwrap();
        assert_eq!(worker.decision().unwrap(), Some(Environment::Native));

        fs::remove_file(&alias).unwrap();
        symlink(second.path(), &alias).unwrap();
        let replacement = open(&alias, home.path());
        assert_eq!(replacement.decision().unwrap(), None);
        replacement.remember(Environment::Sandbox).unwrap();
        assert!(worker.decision().is_err());
        assert!(prompt.grant().is_err());
        assert!(prompt.remember(Environment::Native).is_err());
        assert!(prompt.forget().is_err());
        assert_eq!(replacement.decision().unwrap(), Some(Environment::Sandbox));
        assert_eq!(direct.decision().unwrap(), Some(Environment::Native));
    }

    #[test]
    fn a_worker_needs_a_new_grant_even_after_restoring_native() {
        let root = tempdir().unwrap();
        let home = tempdir().unwrap();
        let project = open(root.path(), home.path());
        project.remember(Environment::Native).unwrap();
        let grant = project.grant().unwrap();
        assert_eq!(grant.path(), project.path());
        assert!(!format!("{grant:?}").contains(project.path().to_str().unwrap()));
        let worker = grant.clone();
        std::thread::scope(|scope| {
            scope.spawn(|| assert_eq!(worker.decision().unwrap(), Some(Environment::Native)));
        });
        project.remember(Environment::ReadOnly).unwrap();
        assert!(grant.decision().is_err());
        project.remember(Environment::Native).unwrap();
        assert!(worker.decision().is_err());
        let fresh = project.grant().unwrap();
        assert_eq!(fresh.decision().unwrap(), Some(Environment::Native));
        fs::remove_file(record(home.path()).path()).unwrap();
        let reopened = open(root.path(), home.path());
        reopened.remember(Environment::Native).unwrap();
        assert!(fresh.decision().is_err());
    }

    #[test]
    fn a_competing_writer_cannot_replace_or_clear_a_saved_decision() {
        let root = tempdir().unwrap();
        let home = tempdir().unwrap();
        let project = open(root.path(), home.path());
        project.remember(Environment::ReadOnly).unwrap();
        let record = project
            .location
            .root
            .project_record(home.path(), false)
            .unwrap();
        let held = record.write_lock().unwrap();
        assert_eq!(
            project.remember(Environment::Native).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
        assert_eq!(project.forget().unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(project.decision().unwrap(), Some(Environment::ReadOnly));
        drop(held);
        project.remember(Environment::Sandbox).unwrap();
        assert_eq!(project.decision().unwrap(), Some(Environment::Sandbox));
    }

    #[test]
    fn a_stale_confirmation_cannot_undo_a_concurrent_revocation() {
        let root = tempdir().unwrap();
        let home = tempdir().unwrap();
        let first = open(root.path(), home.path());
        let second = first.clone();
        second.remember(Environment::ReadOnly).unwrap();
        let earlier = open(root.path(), home.path());
        second.forget().unwrap();
        for pending in [first, earlier] {
            assert_eq!(
                pending
                    .remember(Environment::Native)
                    .unwrap_err()
                    .to_string(),
                STALE
            );
        }
        assert_eq!(open(root.path(), home.path()).decision().unwrap(), None);
    }

    #[test]
    fn damaged_records_fail_closed_without_interpreting_partial_data() {
        let root = tempdir().unwrap();
        let home = tempdir().unwrap();
        let project = open(root.path(), home.path());
        let record = project
            .location
            .root
            .project_record(home.path(), true)
            .unwrap();
        for bytes in [b"{".as_slice(), &vec![b' '; RECORD_LIMIT as usize + 1]] {
            record.replace(bytes).unwrap();
            assert_eq!(
                project.decision().unwrap_err().kind(),
                ErrorKind::InvalidData
            );
        }
    }

    #[test]
    fn normal_paths_have_no_debug_quotes_or_escaped_separators() {
        let root = tempdir().unwrap();
        let path = root.path().join("source folder");
        fs::create_dir(&path).unwrap();
        let directory = super::checked_root(&path).unwrap();
        assert_eq!(
            super::display_root(&directory),
            oven_host::display_path(directory.path())
        );
    }

    #[cfg(unix)]
    #[test]
    fn reject_non_unicode_input_before_directory_lookup() {
        use std::os::unix::ffi::OsStrExt;
        let path = Path::new(std::ffi::OsStr::from_bytes(b"invalid\xff"));
        assert_eq!(
            super::checked_root(path).err().unwrap().kind(),
            ErrorKind::InvalidInput
        );
    }

    // macOS does not permit such names on disk.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_valid_alias_cannot_hide_an_unrepresentable_path() {
        use std::os::unix::{ffi::OsStrExt, fs::symlink};
        let root = tempdir().unwrap();
        let path = root.path().join(std::ffi::OsStr::from_bytes(b"target\xff"));
        fs::create_dir(&path).unwrap();
        let alias = root.path().join("alias");
        symlink(&path, &alias).unwrap();
        assert!(super::checked_root(&alias).is_err());
        assert!(Project::in_home(&alias, root.path().to_owned()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn display_does_not_interpret_terminal_or_text_direction_commands() {
        let root = tempdir().unwrap();
        let home = tempdir().unwrap();
        let path = root.path().join("项目\x1b[31m\n\u{202e}txt");
        fs::create_dir(&path).unwrap();
        let project = open(&path, home.path());
        assert!(
            project
                .display_path()
                .ends_with(r"项目\u{1b}[31m\u{a}\u{202e}txt")
        );
        assert_eq!(project.path(), path.canonicalize().unwrap());
        let temporary = super::checked_root(&path).unwrap();
        assert_eq!(project.display_path(), super::display_root(&temporary));
    }

    #[cfg(unix)]
    #[test]
    fn user_directory_and_preference_files_cannot_be_redirected() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let root = tempdir().unwrap();
        let home = tempdir().unwrap();
        let project = open(root.path(), home.path());
        let oven = home.path().join(".oven");
        symlink(root.path(), &oven).unwrap();
        assert!(project.remember(Environment::Native).is_err());
        assert!(project.decision().is_err());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
        fs::remove_file(&oven).unwrap();
        project.remember(Environment::Native).unwrap();
        let record = record(home.path()).path();
        let substitute = root.path().join("copy");
        fs::hard_link(&record, &substitute).unwrap();
        assert!(project.decision().is_err());
        assert!(project.forget().is_err());
        fs::remove_file(&record).unwrap();
        symlink(&substitute, &record).unwrap();
        assert!(project.decision().is_err());
        assert!(project.remember(Environment::Native).is_err());
        fs::remove_file(&record).unwrap();
        fs::rename(&substitute, &record).unwrap();
        fs::set_permissions(&record, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(project.decision().is_err());
    }
}
