use super::*;
use crate::i18n::error::describe;
use crate::{Desktop, model::Page};
use std::{
    io::{self, Write},
    path::Path,
};
use tempfile::NamedTempFile;

fn save_answer(path: &Path, source: &str) -> io::Result<()> {
    let permissions = match path.symlink_metadata() {
        Ok(meta) if meta.is_file() && !meta.permissions().readonly() => Some(meta.permissions()),
        Ok(_) => return Err(io::ErrorKind::PermissionDenied.into()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut file = NamedTempFile::new_in(parent)?;
    file.write_all(source.as_bytes())?;
    if let Some(mode) = permissions {
        file.as_file().set_permissions(mode)?;
    }
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

impl Session {
    pub(super) fn retry_stopped(
        &self,
        index: usize,
        can_branch: bool,
        style: TranscriptContext,
        target: WeakEntity<Desktop>,
    ) -> Option<Stateful<Div>> {
        let history = &self.frame.history;
        if !can_branch
            || !self.idle()
            || index + 1 != history.blocks.len()
            || history.blocks[index].kind != BlockKind::Stopped
        {
            return None;
        }
        let user = self.activity.turns.last()?.user;
        let prompt = &history.blocks[user];
        if prompt.branch_action() != Some(Key::Edit)
            || prompt.body.trim().is_empty()
            || history.deferred_message(user).is_some()
        {
            return None;
        }
        // Reuse the edit confirmation so stopping never silently replays a tool call.
        let history = history.clone();
        Some(
            style
                .theme
                .button(
                    ("retry-stopped", index),
                    style.lang.get(Key::EditSend),
                    false,
                )
                .debug_selector(|| "retry-stopped".into())
                .on_click(move |_, w, cx| {
                    let _ = target.update(cx, |s, cx| {
                        if style
                            .current(s)
                            .is_some_and(|c| history.same_generation(&c.frame.history))
                        {
                            s.message_action(user, Key::Edit, w, cx);
                        }
                    });
                }),
        )
    }

    pub(in crate::desktop) fn export_answer(&self, index: usize, cx: &mut Context<Desktop>) {
        let source = Page::answer_source(&self.frame.history.blocks, index);
        let dialog = cx.prompt_for_new_path(&self.root, Some("answer.md"));
        let executor = cx.background_executor().clone();
        Desktop::on_task(
            async move {
                let Some(path) = dialog.await?? else {
                    return Ok::<_, anyhow::Error>(());
                };
                executor
                    .spawn(async move { save_answer(&path, &source) })
                    .await?;
                Ok(())
            },
            cx,
            |s, result, _| {
                if let Err(e) = result {
                    s.error = Some(describe(Key::ExportFailed, e).into());
                }
            },
        );
    }
}
