use super::*;
use crate::{
    i18n::error::{Localized, describe},
    runtime::files::{check_text, read},
};
use anyhow::{Result, ensure};
use oven_app::session::changes::{reverse_edits, undo_fingerprint};
use std::{
    fs,
    io::Write,
    path::{Component, Path},
};

#[derive(Default)]
pub(in crate::desktop) struct Explorer {
    pub dir: PathBuf,
    pub entries: Vec<(PathBuf, bool)>,
    pub cursor: Option<usize>,
    pub scroll: UniformListScrollHandle,
    pub error: Option<Caption>,
    pub loading: bool,
    request: u64,
}
#[derive(Clone)]
pub(in crate::desktop) enum DocumentAction {
    Line(usize),
    Undo(Vec<crate::model::outcome::Edits>, Option<[u8; 32]>),
}

pub(in crate::desktop) struct Document {
    pub field: Entity<Field>,
    pub original: Option<String>,
    pending: Option<DocumentAction>,
    pub saving: bool,
    pub confirm: bool,
    pub error: Option<Caption>,
}
impl Document {
    fn apply_pending(&mut self, w: &mut Window, cx: &mut Context<Desktop>) -> bool {
        let Some(original) = &self.original else {
            return true;
        };
        let Some(action) = self.pending.take() else {
            return true;
        };
        let line = match action {
            DocumentAction::Line(line) => line,
            DocumentAction::Undo(batches, expected) => {
                if !self.can_reload(cx) {
                    return false;
                }
                let Some((draft, line)) = reverse_edits(original, &batches) else {
                    return false;
                };
                if expected.is_some_and(|hash| undo_fingerprint(original, &draft) != hash) {
                    return false;
                }
                self.field
                    .update(cx, |f, cx| f.replace_file_contents(&draft, w, cx));
                line
            }
        };
        self.field.update(cx, |f, cx| {
            if !f.composing() {
                f.reveal_line(line, cx);
            }
        });
        true
    }

    pub fn can_reload(&self, cx: &App) -> bool {
        self.original.is_some()
            && !self.saving
            && !self.dirty(cx)
            && !self.field.read(cx).composing()
    }

    pub fn dirty(&self, cx: &App) -> bool {
        self.original
            .as_ref()
            .is_some_and(|s| s != &self.field.read(cx).text)
    }
}

// Only ordinary entries reached from the workspace tree can be opened.
pub(in crate::desktop) fn resolve(root: &Path, relative: &Path) -> Result<PathBuf> {
    let root = root.canonicalize()?;
    let mut path = root.clone();
    for part in relative.components() {
        ensure!(
            matches!(part, Component::Normal(_)),
            Localized(Key::WorkspacePathOnly)
        );
        path.push(part);
        ensure!(
            !path.symlink_metadata()?.is_symlink(),
            Localized(Key::SymlinkUnsupported)
        );
    }
    ensure!(
        path.canonicalize()?.starts_with(root),
        Localized(Key::WorkspacePathOnly)
    );
    Ok(path)
}

fn directory(root: &Path, dir: &Path) -> Result<Vec<(PathBuf, bool)>> {
    let mut entries = vec![];
    for entry in fs::read_dir(resolve(root, dir)?)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() || kind.is_file() {
            entries.push((dir.join(entry.file_name()), kind.is_dir()));
        }
    }
    entries.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    Ok(entries)
}

fn guarded_save(root: &Path, relative: &Path, original: &str, text: &str) -> Result<()> {
    check_text(text.as_bytes())?;
    oven_host::GuardedRoot::new(root)?
        .write(
            relative,
            text.as_bytes(),
            oven_host::GuardedVersion {
                version: Some(&oven_host::guarded_digest(original.as_bytes())),
                identity: None,
                create: false,
                executable: false,
            },
            &Default::default(),
        )
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::InvalidData {
                anyhow::Error::from(Localized(Key::FileConflict))
            } else {
                e.into()
            }
        })
}

fn save(root: &Path, relative: &Path, original: &str, text: &str) -> Result<()> {
    check_text(text.as_bytes())?;
    let path = resolve(root, relative)?;
    let permissions = path.metadata()?.permissions();
    ensure!(!permissions.readonly(), Localized(Key::FileReadOnly));
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(text.as_bytes())?;
    tmp.as_file().set_permissions(permissions)?;
    tmp.as_file().sync_all()?;
    let current = resolve(root, relative)?;
    ensure!(current == path, Localized(Key::FileConflict));
    match read(&path) {
        Ok(current) if current == original => {}
        Err(e) if !e.is::<Localized>() => return Err(e),
        _ => return Err(Localized(Key::FileConflict).into()),
    }
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(windows)]
fn choose_application(parent: isize, path: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::Shell::{OAIF_EXEC, OAIF_HIDE_REGISTRATION, OPENASINFO, SHOpenWithDialog},
    };
    let name: Vec<_> = oven_host::shell_path(path)
        .as_os_str()
        .encode_wide()
        .chain([0])
        .collect();
    let info = OPENASINFO {
        pcszFile: name.as_ptr(),
        pcszClass: std::ptr::null(),
        oaifInFlags: OAIF_EXEC | OAIF_HIDE_REGISTRATION,
    };
    // The shell owns the modal loop on this dedicated STA. Keep the UTF-16 buffer
    // alive until the dialog returns and don't change the user's default handler.
    let hr = unsafe {
        let init = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
        ensure!(init >= 0, "COM initialization failed ({init:#x})");
        let result = SHOpenWithDialog(parent as _, &info);
        CoUninitialize();
        result
    };
    if hr < 0 && hr != windows::core::HRESULT::from_win32(1223).0 {
        return Err(windows::core::Error::from_hresult(windows::core::HRESULT(hr)).into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn choose_application(title: &'static str, path: &Path) -> Result<()> {
    use std::process::Command;
    // Pass file names as argv, never as script or shell source.
    let choice = Command::new("/usr/bin/osascript")
        .args(["-l", "JavaScript", "-e", include_str!("open_with.js")])
        .arg(path)
        .arg(title)
        .output()?;
    ensure!(
        choice.status.success(),
        "{}",
        String::from_utf8_lossy(&choice.stderr)
    );
    let Some(app) = serde_json::from_slice::<Option<PathBuf>>(&choice.stdout)? else {
        return Ok(());
    };
    ensure!(app.is_absolute(), "Invalid application URL");
    let opened = Command::new("/usr/bin/open")
        .arg("-a")
        .arg(app)
        .arg(path)
        .output()?;
    ensure!(
        opened.status.success(),
        "{}",
        String::from_utf8_lossy(&opened.stderr)
    );
    Ok(())
}

impl Desktop {
    #[cfg(any(windows, target_os = "macos"))]
    pub(in crate::desktop) fn open_with(
        &mut self,
        id: LocalSessionId,
        relative: PathBuf,
        _w: &Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(windows)]
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if self.active != Some(id) {
            return;
        }
        let c = &self.sessions[&id];
        if c.dock
            .docs
            .get(&relative)
            .is_some_and(|doc| doc.dirty(cx) || doc.saving || doc.field.read(cx).composing())
        {
            self.error = Some(Key::SaveBeforeOpen.into());
            cx.notify();
            return;
        }
        #[cfg(target_os = "macos")]
        let parent = self.lang.get(Key::OpenWith);
        #[cfg(windows)]
        let parent = match HasWindowHandle::window_handle(_w).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(raw)) => raw.hwnd.get(),
            _ => 0,
        };
        let root = c.root.clone();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let task = std::thread::Builder::new()
            .name("oven-open-with".into())
            .spawn(move || {
                let result = resolve(&root, &relative).and_then(|path| {
                    ensure!(path.metadata()?.is_file(), Localized(Key::RegularFileOnly));
                    choose_application(parent, &path)
                });
                let _ = tx.send(result);
            });
        Self::on_task(
            async move {
                task?;
                rx.await?
            },
            cx,
            move |s, result, cx| {
                if let Err(e) = result
                    && let Some(c) = s.sessions.get_mut(&id)
                {
                    c.local_error(describe(Key::FileOpenFailed, e));
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn explorer_key(&mut self, key: &str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(session) = self.active_session_mut() else {
            return;
        };
        let explorer = &mut session.dock.explorer;
        match key {
            "up" | "down" | "home" | "end" if !explorer.entries.is_empty() => {
                let count = explorer.entries.len();
                let index = match key {
                    "home" => 0,
                    "end" => count - 1,
                    _ => keyboard::next_index(count, explorer.cursor, key == "up").unwrap(),
                };
                explorer.cursor = Some(index);
                explorer
                    .scroll
                    .scroll_to_item(index, ScrollStrategy::Nearest);
                cx.notify();
            }
            "left" | "backspace" => {
                if let Some(parent) = explorer.dir.parent() {
                    let dir = parent.to_owned();
                    self.browse_dir(dir, w, cx);
                }
            }
            "enter" | "right" => {
                if let Some(index) = explorer.cursor {
                    self.open_entry(index, w, cx);
                }
            }
            _ => {}
        }
    }

    pub(in crate::desktop) fn open_entry(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.active_session_mut() else {
            return;
        };
        let explorer = &mut session.dock.explorer;
        let Some((path, folder)) = explorer.entries.get(index).cloned() else {
            return;
        };
        explorer.cursor = Some(index);
        if folder {
            self.browse_dir(path, w, cx);
        } else {
            self.select_tool(Some(Tool::Document(path)), w, cx);
        }
    }

    pub(in crate::desktop) fn browse_dir(
        &mut self,
        dir: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.active.unwrap();
        let c = self.sessions.get_mut(&id).unwrap();
        let root = c.root.clone();
        c.dock.focus.focus(w, cx);
        let state = &mut c.dock.explorer;
        let restore = if dir == state.dir {
            state
                .cursor
                .and_then(|i| state.entries.get(i))
                .map(|(path, _)| path.clone())
        } else {
            state.scroll = UniformListScrollHandle::new();
            (state.dir.parent() == Some(dir.as_path())).then(|| state.dir.clone())
        };
        state.cursor = None;
        state.dir = dir.clone();
        state.entries.clear();
        state.error = None;
        state.loading = true;
        state.request += 1;
        let request = state.request;
        let restricted = c.frame.levels.permissions.settings.guard_context();
        let job = cx.background_spawn(async move {
            if !restricted {
                return directory(&root, &dir);
            }
            let mut entries = oven_host::GuardedRoot::new(&root)?
                .list(&dir, false, &Default::default())?
                .entries
                .into_iter()
                .map(|entry| (entry.relative, entry.directory))
                .collect::<Vec<_>>();
            entries.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            Ok(entries)
        });
        Self::on_task(job, cx, move |s, result, _| {
            let Some(c) = s.sessions.get_mut(&id) else {
                return;
            };
            let state = &mut c.dock.explorer;
            if state.request != request {
                return;
            }
            state.loading = false;
            match result {
                Ok(entries) => {
                    if let Some(path) = restore
                        && let Some(index) = entries.iter().position(|(p, _)| *p == path)
                    {
                        state.cursor = Some(index);
                        state.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
                    }
                    state.entries = entries;
                }
                Err(e) => state.error = Some(describe(Key::FolderOpenFailed, e)),
            }
        });
        cx.notify();
    }
    pub(in crate::desktop) fn open_result(
        &mut self,
        path: PathBuf,
        action: DocumentAction,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = self.active_session() else {
            return;
        };
        if matches!(action, DocumentAction::Undo(..)) && (session.read_only() || !session.idle()) {
            return;
        }
        let path = oven_host::project_relative(&path, &session.root).unwrap_or(&path);
        let path = path.strip_prefix(".").unwrap_or(path).to_owned();
        if path.as_os_str().is_empty()
            || path
                .components()
                .any(|part| !matches!(part, Component::Normal(_)))
        {
            return;
        }
        let refresh =
            session.dock.docs.contains_key(&path) && matches!(action, DocumentAction::Undo(..));
        self.select_tool(Some(Tool::Document(path.clone())), w, cx);
        if refresh {
            self.read_document(path.clone(), w, cx);
        }
        if let Some(doc) = self
            .active_session_mut()
            .and_then(|c| c.dock.docs.get_mut(&path))
        {
            doc.pending = Some(action);
            if !doc.apply_pending(w, cx) {
                self.error = Some(Key::UndoConflict.into());
            }
        }
        cx.notify();
    }

    pub(in crate::desktop) fn read_document(
        &mut self,
        path: PathBuf,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.active.unwrap();
        let c = self.sessions.get_mut(&id).unwrap();
        if c.dock
            .docs
            .get(&path)
            .is_some_and(|doc| match doc.original {
                Some(_) => !doc.can_reload(cx),
                None => doc.error.is_none(),
            })
        {
            return;
        }
        c.dock.focus.focus(w, cx);
        let root = c.root.clone();
        let field = Field::new(Key::FileContents, false, cx);
        let observed = path.clone();
        cx.observe(&field, move |s, field, cx| {
            if let Some(doc) = s
                .sessions
                .get_mut(&id)
                .and_then(|c| c.dock.docs.get_mut(&observed))
                && doc.field == field
                && doc.confirm
                && !doc.dirty(cx)
            {
                doc.confirm = false;
            }
            cx.notify();
        })
        .detach();
        c.dock.docs.insert(
            path.clone(),
            Document {
                field: field.clone(),
                original: None,
                pending: None,
                saving: false,
                confirm: false,
                error: None,
            },
        );
        cx.notify();
        let relative = path.clone();
        let restricted = is_report(&path) || c.frame.levels.permissions.settings.guard_context();
        let job = cx.background_spawn(async move {
            if restricted {
                return crate::runtime::files::read_handle(
                    oven_host::GuardedRoot::new(&root)?.open(&relative)?,
                );
            }
            read(&resolve(&root, &relative)?)
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |s, w, cx| {
                let Some(c) = s.sessions.get_mut(&id) else {
                    return;
                };
                let Some(doc) = c.dock.docs.get_mut(&path).filter(|d| d.field == field) else {
                    return;
                };
                match result {
                    Ok(text) => {
                        field.update(cx, |f, cx| f.set_file(&path, text.clone(), cx));
                        doc.original = Some(text);
                    }
                    Err(e) => doc.error = Some(describe(Key::FileOpenFailed, e)),
                }
                let selected = s.active == Some(id)
                    && c.dock.open
                    && c.dock.active == Some(Tool::Document(path));
                let preview = selected && matches!(c.dock.report, Some(Report::Pending));
                let applied = doc.apply_pending(w, cx);
                // A queued undo can turn the first read into an unsaved draft.
                let blocked = preview && doc.original.is_some() && !doc.can_reload(cx);
                if !applied {
                    s.error = Some(Key::UndoConflict.into());
                } else if blocked {
                    s.error = Some(Key::SaveBeforeOpen.into());
                }
                if preview {
                    c.dock.report = doc
                        .original
                        .as_deref()
                        .filter(|_| applied && !blocked)
                        .map(|source| Report::open(source, w, cx));
                }
                if selected
                    && doc.original.is_some()
                    && c.dock.report.is_none()
                    && c.dock.focus.is_focused(w)
                {
                    field.read(cx).focus.clone().focus(w, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }
    pub(in crate::desktop) fn save_document(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let id = self.active.unwrap();
        let c = self.sessions.get_mut(&id).unwrap();
        let permissions = c.frame.levels.permissions.settings;
        let Some(doc) = c.dock.docs.get_mut(&path) else {
            return;
        };
        if doc.saving || !doc.dirty(cx) || doc.field.read(cx).composing() {
            return;
        }
        doc.saving = true;
        doc.error = None;
        let field = doc.field.clone();
        let original = doc.original.clone().unwrap();
        let text = field.update(cx, |f, _| f.snapshot_for_save());
        let root = c.root.clone();
        let relative = path.clone();
        let job = cx.background_spawn(async move {
            if permissions.guard_context() {
                ensure!(
                    permissions.profile != oven_app::PermissionProfile::ReadOnly,
                    Localized(Key::FileReadOnly)
                );
                guarded_save(&root, &relative, &original, &text)?;
            } else {
                save(&root, &relative, &original, &text)?;
            }
            Ok::<_, anyhow::Error>(text)
        });
        Self::on_task(job, cx, move |s, result, _| {
            let Some(doc) = s
                .sessions
                .get_mut(&id)
                .and_then(|c| c.dock.docs.get_mut(&path))
                .filter(|d| d.field == field)
            else {
                return;
            };
            doc.saving = false;
            match result {
                Ok(text) => {
                    doc.original = Some(text);
                    doc.confirm = false;
                }
                Err(e) => doc.error = Some(describe(Key::FileSaveFailed, e)),
            }
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Key, Path, describe, fs, read, resolve, save};
    use crate::runtime::files::TEXT_LIMIT;
    #[test]
    fn undo_requires_unique_matches_and_reverses_calls_in_order() {
        let edits = vec![
            vec![("a".into(), "b".into())].into(),
            vec![("b".into(), "后".into())].into(),
        ];
        assert_eq!(
            super::reverse_edits("first\n后", &edits),
            Some(("first\na".into(), 2))
        );
        assert!(super::reverse_edits("后 后", &edits).is_none());
        assert!(super::reverse_edits("missing", &edits).is_none());
        assert!(super::reverse_edits("b 后", &edits).is_none());
    }

    #[test]
    fn editor_checks_disk_and_rejects_unreadable_targets() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let name = Path::new("demo.rs");
        let path = root.join(name);
        fs::write(&path, "before").unwrap();
        save(root, name, "before", "after").unwrap();
        assert!(save(root, name, "before", "stale").is_err());
        assert_eq!(read(&path).unwrap(), "after");
        let outside = resolve(root, Path::new("../outside")).unwrap_err();
        assert_eq!(
            describe(Key::FileOpenFailed, outside),
            Key::WorkspacePathOnly.into()
        );
        let large = "a".repeat(TEXT_LIMIT + 1);
        let oversize = save(root, name, "after", &large).unwrap_err();
        assert_eq!(
            describe(Key::FileSaveFailed, oversize),
            Key::EditsTooLarge.into()
        );
        assert_eq!(read(&path).unwrap(), "after");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&path, root.join("link")).unwrap();
            let link = resolve(root, Path::new("link")).unwrap_err();
            assert_eq!(
                describe(Key::FileOpenFailed, link),
                Key::SymlinkUnsupported.into()
            );
        }
        for bytes in [vec![0], vec![255], vec![1; TEXT_LIMIT + 1]] {
            fs::write(&path, bytes).unwrap();
            assert!(read(&path).is_err());
        }
    }
}
