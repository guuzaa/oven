//! Host operations have no model schema, tool name, or prompt. Every request
//! is authorized at the point of use, including the second half of an edit.
use crate::{resolve_within, run_shell_command};
use async_trait::async_trait;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::sync::{Arc, atomic::AtomicU64};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
    Execute,
    External,
    Delegate,
}

macro_rules! operations {
    ($($id:ident: $name:literal => $access:ident),* $(,)?) => {
        #[derive(Clone,Copy,Debug,PartialEq,Eq,serde::Deserialize)]
        pub enum Operation { $(#[serde(rename=$name)] $id,)* }
        impl Operation {
            pub fn name(self)->&'static str {match self {$(Self::$id=>$name,)*}}
            pub fn access(self)->Access {match self {$(Self::$id=>Access::$access,)*}}
        }
    }
}
operations! {
    Read:"fs.read"=>Read, Stat:"fs.stat"=>Read, List:"fs.list"=>Read,
    Snapshot:"fs.snapshot"=>Read, Write:"fs.write"=>Write, Batch:"text.batch"=>Read,
    Glob:"search.glob"=>Read,Grep:"search.grep"=>Read,Run:"process.run"=>Execute,
    Get:"http.get"=>Read,
    Skill:"skills.read"=>Read, Ask:"ui.ask"=>Read, Todos:"todo.replace"=>Write,
    Spawn:"agent.spawn"=>Delegate, Control:"agent.control"=>Delegate,
    Reports:"agent.reports"=>Read, Models:"models.list"=>Read,
    Watch:"session.watch"=>Read,
    Browse:"memory.list"=>Read, Recall:"memory.read"=>Read, Find:"memory.search"=>Read,
    Put:"memory.put"=>Write, Forget:"memory.forget"=>Write,
}

/// Returned only by trusted host services for the exact borrowed operation.
pub enum Execution {
    Direct,
    Restricted,
}

/// The embedding application owns live session objects and approval channels.
#[async_trait]
pub trait Services: Sync {
    fn public_get_only(&self) -> bool {
        false
    }
    async fn authorize(&self, op: Operation, args: &Value) -> Result<Execution, String>;
    async fn session(&self, op: Operation, args: &Value) -> Result<Value, String>;
}

#[derive(Debug, Clone)]
pub struct Workspace {
    pub(crate) root: PathBuf,
    pub(crate) boundary: Result<oven_sandbox::files::Root, String>,
    pub(crate) scan_budget: Option<Arc<AtomicU64>>,
}

pub(crate) fn field<'a>(args: &'a Value, key: &str) -> Result<&'a str, String> {
    args[key]
        .as_str()
        .ok_or_else(|| format!("missing '{key}' string argument"))
}

fn version(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
impl Workspace {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            boundary: oven_sandbox::files::Root::new(&root).map_err(|e| e.to_string()),
            root,
            scan_budget: None,
        }
    }
    pub fn unchanged_root(&self) -> bool {
        self.boundary
            .as_ref()
            .is_ok_and(|root| root.still_at(&self.root))
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn with_scan_budget(mut self, bytes: u64) -> Self {
        self.scan_budget = Some(Arc::new(AtomicU64::new(bytes)));
        self
    }

    // Reject dangling links and existing ancestors that lead outside the root,
    // even when the final file does not exist yet.
    fn checked_path(&self, rel: &str) -> Result<PathBuf, String> {
        let path = resolve_within(&self.root, rel).map_err(|e| e.to_string())?;
        let mut base = path.as_path();
        while base != self.root
            && base
                .symlink_metadata()
                .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        {
            base = base.parent().ok_or("missing parent")?;
        }
        let root = self.root.canonicalize().map_err(|e| {
            format!(
                "cannot resolve workspace root {}: {e}",
                crate::display_path(&self.root)
            )
        })?;
        if base != self.root
            && !base
                .canonicalize()
                .map_err(|e| format!("cannot resolve path {}: {e}", crate::display_path(base)))?
                .starts_with(root)
        {
            return Err(crate::PathError::EscapesRoot {
                path: crate::display_path(&path),
            }
            .to_string());
        }
        Ok(path)
    }
    pub(crate) async fn resolve(&self, rel: &str) -> Result<PathBuf, String> {
        let workspace = self.clone();
        let rel = rel.to_owned();
        tokio::task::spawn_blocking(move || workspace.checked_path(&rel))
            .await
            .map_err(|e| e.to_string())?
    }

    pub async fn invoke(
        &self,
        services: &dyn Services,
        op: Operation,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        use Operation::*;
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let execution = services.authorize(op, args).await?;
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        if matches!(execution, Execution::Restricted)
            && matches!(
                op,
                Read | Stat | List | Snapshot | Write | Glob | Grep | Run
            )
        {
            return self.guarded(op, args, cancel).await;
        }
        match op {
            Read | Stat | List | Snapshot | Write => {
                let workspace = self.clone();
                let args = args.clone();
                let cancel = cancel.clone();
                tokio::task::spawn_blocking(move || workspace.file(op, &args, &cancel))
                    .await
                    .map_err(|e| e.to_string())?
            }
            Glob => self.glob(args, cancel).await,
            Grep => self.grep(args, cancel).await,
            Batch => crate::batch::batch(args),
            Run => {
                let timeout = args["timeout_ms"]
                    .as_u64()
                    .filter(|v| (1..=86_400_000).contains(v))
                    .ok_or("invalid timeout_secs")?;
                let result = run_shell_command(
                    field(args, "command")?,
                    &self.root,
                    Duration::from_millis(timeout),
                    Some(cancel),
                )
                .await
                .map_err(|e| match e {
                    crate::CommandError::Cancelled { .. } => "cancelled".to_string(),
                    other => other.to_string(),
                })?;
                let code = result
                    .status
                    .filter(|s| !s.success())
                    .map_or(0, |s| s.code().unwrap_or(-1));
                Ok(json!({"stdout":result.stdout,"stderr":result.stderr,"code":code}))
            }
            Get => tokio::select! {
                ()=cancel.cancelled()=>Err("cancelled".into()),
                result=async {
                    let url = field(args,"url")?;
                    if matches!(execution,Execution::Restricted) || services.public_get_only() {
                        crate::http::public_get(url, services).await
                    } else {
                        crate::http::get(url).await
                    }
                }=>result
            },
            _ => services.session(op, args).await,
        }
    }

    fn list_entries(
        &self,
        mut entries: fs::ReadDir,
        limit: usize,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let mut items = Vec::new();
        for item in entries.by_ref().take(limit) {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            let entry = item.map_err(|e| e.to_string())?;
            let kind = entry.file_type().map_err(|e| e.to_string())?;
            let path = entry.path();
            let relative = path.strip_prefix(&self.root).map_err(|e| e.to_string())?;
            items.push(json!({
                "name": entry.file_name().to_string_lossy(),
                "path": crate::display_path(relative),
                "is_file": kind.is_file(),
                "is_dir": kind.is_dir(),
                "is_symlink": kind.is_symlink(),
            }));
        }
        items.sort_unstable_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        let truncated = entries
            .next()
            .transpose()
            .map_err(|e| e.to_string())?
            .is_some();
        Ok(json!({"entries":items, "truncated":truncated}))
    }

    fn file(
        &self,
        op: Operation,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let rel = field(args, "path")?;
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        let path = self.checked_path(rel)?;
        let limit = || args["limit"].as_u64().and_then(|n| n.try_into().ok());
        match op {
            Operation::Stat => {
                let m = fs::metadata(path).map_err(|e| e.to_string())?;
                Ok(json!({"bytes":m.len(),"is_file":m.is_file(),"is_dir":m.is_dir()}))
            }
            Operation::List => {
                let mut entries = fs::read_dir(path).map_err(|e| e.to_string())?;
                let limit = limit().unwrap_or(100);
                if args["with_types"] == true {
                    return self.list_entries(entries, limit, cancel);
                }
                let mut names = Vec::new();
                while names.len() < limit {
                    let Some(entry) = entries.next().transpose().map_err(|e| e.to_string())? else {
                        break;
                    };
                    names.push(entry.file_name().to_string_lossy().into_owned());
                }
                names.sort();
                Ok(json!(names))
            }
            Operation::Write => {
                let content = field(args, "content")?;
                let expected = args
                    .get("expected_version")
                    .map(|v| v.as_str().ok_or("invalid expected_version"))
                    .transpose()?;
                let identity = args["expected_identity"]
                    .as_str()
                    .zip(args["max_bytes"].as_u64());
                write_checked(
                    &path,
                    content,
                    expected,
                    identity,
                    args["create_new"] == true,
                    cancel,
                )?;
                Ok(json!({"path":crate::display_path(&path),"bytes":content.len()}))
            }
            Operation::Read | Operation::Snapshot => {
                if !path.is_file() {
                    return Err(format!("not a file: {}", crate::display_path(&path)));
                }
                let error = |e| format!("read {}: {e}", crate::display_path(&path));
                if op == Operation::Snapshot {
                    if let Some(max) = args["max_bytes"].as_u64() {
                        return edit_snapshot(&path, max);
                    }
                    let text = fs::read_to_string(&path).map_err(error)?;
                    return Ok(
                        json!({"path":crate::display_path(&path),"version":version(text.as_bytes()),"content":text}),
                    );
                }
                let reader = std::io::BufReader::new(fs::File::open(&path).map_err(error)?);
                crate::read_range::read_range(reader, rel, args, cancel)
            }
            _ => Err("invalid file operation".into()),
        }
    }
}

fn edit_snapshot(path: &Path, max: u64) -> Result<Value, String> {
    let rel = crate::display_path(path);
    let error = |e| format!("read {rel}: {e}");
    use std::io::Read;
    let meta = fs::symlink_metadata(path).map_err(error)?;
    if !meta.is_file() || meta.permissions().readonly() || meta.len() > max {
        return Err(format!(
            "expected a writable regular file up to {max} bytes: {rel}"
        ));
    }
    let mut text = String::new();
    fs::File::open(path)
        .map_err(error)?
        .take(max.saturating_add(1))
        .read_to_string(&mut text)
        .map_err(error)?;
    if text.len() as u64 > max || text.contains('\0') {
        return Err(format!("oversized or binary file: {rel}"));
    }
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!("{}:{}", meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let identity = crate::display_path(path.canonicalize().map_err(error)?);
    Ok(json!({"version":version(text.as_bytes()),"identity":identity,"content":text}))
}

// Serialize the version check and publication across Oven sessions in this process.
// A same-directory temporary file preserves the old contents on failed publication.
fn write_checked(
    path: &Path,
    content: &str,
    expected: Option<&str>,
    identity: Option<(&str, u64)>,
    create_new: bool,
    cancel: &CancellationToken,
) -> Result<(), String> {
    static WRITES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = WRITES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let error = |e: std::io::Error| format!("write {}: {e}", crate::display_path(path));
    if cancel.is_cancelled() {
        return Err("cancelled".into());
    }
    if create_new && path.symlink_metadata().is_ok() {
        return Err(format!(
            "file already exists: {}",
            crate::display_path(path)
        ));
    }
    let path = if !create_new && identity.is_none() && path.is_symlink() {
        fs::canonicalize(path).map_err(error)?
    } else {
        path.to_owned()
    };
    let parent = path.parent().ok_or("missing parent")?;
    fs::create_dir_all(parent).map_err(error)?;
    let permissions = match fs::metadata(&path) {
        Ok(metadata) if metadata.permissions().readonly() => {
            return Err(format!("read-only file: {}", crate::display_path(&path)));
        }
        Ok(metadata) => Some(metadata.permissions()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(error(e)),
    };
    let builder = &mut tempfile::Builder::new();
    #[cfg(unix)]
    if permissions.is_none() {
        // Let the kernel apply the process umask at creation, as fs::write does.
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o666));
    }
    let mut tmp = builder.tempfile_in(parent).map_err(error)?;
    use std::io::Write;
    tmp.write_all(content.as_bytes()).map_err(error)?;
    if let Some(permissions) = permissions {
        tmp.as_file().set_permissions(permissions).map_err(error)?;
    }
    let stale = match (expected, identity) {
        (Some(expected), Some((id, max))) => {
            let snapshot = edit_snapshot(&path, max)?;
            snapshot["identity"] != id || snapshot["version"] != expected
        }
        (Some(expected), None) => version(&fs::read(&path).map_err(error)?) != expected,
        _ => false,
    };
    if stale {
        return Err(format!(
            "file changed since read: {}",
            crate::display_path(&path)
        ));
    }
    if cancel.is_cancelled() {
        return Err("cancelled".into());
    }
    if create_new {
        tmp.persist_noclobber(&path).map_err(|e| error(e.error))?;
    } else {
        tmp.persist(&path).map_err(|e| error(e.error))?;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn path_resolution_identifies_an_unavailable_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("missing");
    let workspace = Workspace::new(&root);
    let error = workspace.checked_path(".").unwrap_err();
    assert!(error.contains(&format!(
        "cannot resolve workspace root {}:",
        root.display()
    )));
}

#[cfg(all(test, unix))]
#[test]
fn path_resolution_distinguishes_dangling_links_from_new_paths() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let workspace = Workspace::new(dir.path());
    let link = dir.path().join("link");
    symlink("missing", &link).unwrap();
    let error = workspace.checked_path("link/file").unwrap_err();
    assert!(error.contains(&format!("cannot resolve path {}:", link.display())));
    assert_eq!(
        workspace.checked_path("new/file").unwrap(),
        dir.path().join("new/file")
    );
}

#[cfg(all(test, unix))]
#[test]
fn atomic_write_respects_umask_and_preserves_existing_mode() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let ordinary = dir.path().join("ordinary");
    let target = dir.path().join("target");
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    fs::write(&ordinary, "reference").unwrap();
    let cancel = CancellationToken::new();
    write_checked(&target, "first", None, None, false, &cancel).unwrap();
    assert_eq!(mode(&target), mode(&ordinary));
    fs::set_permissions(&target, fs::Permissions::from_mode(0o750)).unwrap();
    write_checked(&target, "replacement", None, None, false, &cancel).unwrap();
    assert_eq!(mode(&target), 0o750);
}
