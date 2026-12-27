use super::snapshot::{Content, Eol, Files};
use crate::session::changes::{Edits, applied_edits, edit_batch, reverse_edits, undo_fingerprint};
use oven_llm::{ContentBlock, Message};
use oven_proto::{APPLY_EDITS, ChangeKind, ChangedFile, Incomplete};
use similar::{Algorithm, ChangeTag, TextDiff};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    time::Instant,
};

const MAX_PREVIEW: usize = 2 * 1024 * 1024;

// Never persist an arbitrary line discovered by a workspace scan. Even a
// tool-edited file may have concurrent edits or pre-existing private text.
#[derive(Default)]
pub(super) struct Evidence {
    files: HashMap<String, FileEvidence>,
    edit_bytes: usize,
}

#[derive(Default)]
struct FileEvidence {
    lines: HashSet<(char, String)>,
    batches: Vec<Edits>,
    blocked: bool,
}

impl FileEvidence {
    fn proof(&self, old: &str, new: &str, conversion: Eol) -> Option<[u8; 32]> {
        if self.blocked || self.batches.is_empty() {
            return None;
        }
        let (draft, _) = reverse_edits(new, &self.batches)?;
        // A unique match may be on an entirely different line after a
        // script or another editor has changed the file.
        (conversion.clean(&draft) == old).then(|| undo_fingerprint(new, &draft))
    }
}

impl Evidence {
    pub fn collect<'a>(root: &Path, messages: impl Iterator<Item = &'a Message>) -> Self {
        let mut calls = HashMap::new();
        let mut evidence = Self::default();
        let mut remaining = MAX_PREVIEW;
        for block in messages.flat_map(|m| &m.content) {
            match block {
                ContentBlock::ToolUse(call)
                    if matches!(
                        call.name(),
                        "file_edit" | "file_write" | APPLY_EDITS | oven_proto::PTC_TOOL
                    ) =>
                {
                    calls.insert(call.id(), call);
                }
                ContentBlock::ToolResult {
                    tool_use_id,
                    content,
                    is_error: false,
                    ..
                } => {
                    let Some(call) = calls.remove(tool_use_id.as_str()) else {
                        continue;
                    };
                    if !matches!(call.name(), APPLY_EDITS | oven_proto::PTC_TOOL) {
                        evidence.record(root, call, &mut remaining);
                        continue;
                    }
                    let [ContentBlock::Text { text }] = content.as_slice() else {
                        continue;
                    };
                    for edit in applied_edits(text).unwrap_or_default() {
                        evidence.record(root, &edit, &mut remaining);
                    }
                }
                _ => {}
            }
        }
        evidence
    }

    fn record(&mut self, root: &Path, call: &oven_llm::ToolUse, remaining: &mut usize) {
        let args = call.input();
        let Some(path) = args["path"].as_str() else {
            return;
        };
        let Some(path) = crate::session::changes::tool_path(root, path) else {
            return;
        };
        let file = self.files.entry(path).or_default();
        if !file.blocked {
            if let Some(batch) = edit_batch(call) {
                let bytes = std::mem::size_of_val(&*batch)
                    + batch.iter().map(|(a, b)| a.len() + b.len()).sum::<usize>();
                if self.edit_bytes + bytes <= MAX_PREVIEW {
                    file.batches.push(batch);
                    self.edit_bytes += bytes;
                } else {
                    file.blocked = true;
                }
            } else {
                file.blocked = true;
            }
        }
        let lines = &mut file.lines;
        let mut keep = |sign, source: &serde_json::Value| {
            for line in source
                .as_str()
                .unwrap_or_default()
                .split_inclusive('\n')
                .map(line_body)
            {
                let Some(rest) =
                    remaining.checked_sub(line.len() + std::mem::size_of::<(char, String)>())
                else {
                    break;
                };
                *remaining = rest;
                lines.insert((sign, line.to_owned()));
            }
        };
        if call.name() == "file_write" {
            keep('+', &args["content"])
        } else if let Some(edits) = args["edit"].as_array() {
            for edit in edits {
                keep('-', &edit["old_string"]);
                keep('+', &edit["new_string"]);
            }
        }
    }
}

fn line_body(line: &str) -> &str {
    line.strip_suffix("\r\n")
        .or_else(|| line.strip_suffix('\n'))
        .unwrap_or(line)
}

// Git splits at LF only. The default unified formatter also treats a final
// lone CR as a line ending, joining the next diff record to that same line.
fn preview_text(diff: &TextDiff<'_, '_, str>, limit: usize) -> Option<String> {
    use std::fmt::Write;

    let mut text = String::new();
    for hunk in diff.unified_diff().context_radius(0).iter_hunks() {
        writeln!(text, "{}", hunk.header()).ok()?;
        for change in hunk.iter_changes() {
            write!(text, "{}{}", change.tag(), change.value()).ok()?;
            if !change.value().ends_with('\n') {
                text.push_str("\n\\ No newline at end of file\n");
            }
            if text.len() > limit {
                return None;
            }
        }
    }
    Some(text)
}

fn diff(
    file: &mut ChangedFile,
    old: &str,
    new: &str,
    evidence: Option<&FileEvidence>,
    remaining: &mut usize,
    deadline: Instant,
) {
    let mut added = 0;
    let mut removed = 0;
    let lines = evidence.map(|e| &e.lines);
    let mut preview = lines.is_some();
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Histogram)
        .deadline(deadline)
        .diff_slices(
            &old.split_inclusive('\n').collect::<Vec<_>>(),
            &new.split_inclusive('\n').collect::<Vec<_>>(),
        );
    for change in diff.iter_all_changes() {
        let sign = match change.tag() {
            ChangeTag::Equal => continue,
            ChangeTag::Insert => {
                added += 1;
                '+'
            }
            ChangeTag::Delete => {
                removed += 1;
                '-'
            }
        };
        if preview && let Some(lines) = lines {
            let value = line_body(change.value());
            preview = lines.contains(&(sign, value.to_owned()));
        }
    }
    if Instant::now() >= deadline {
        return;
    }
    file.lines = Some((added, removed));
    if preview
        && *remaining > 0
        && let Some(text) = preview_text(&diff, *remaining)
    {
        *remaining -= text.len();
        file.preview = Some(text);
    }
}

pub(super) fn compare(
    mut before: Files,
    after: Files,
    evidence: Evidence,
    deadline: Instant,
    incomplete: &mut Option<Incomplete>,
) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut remaining = MAX_PREVIEW;
    for (path, end) in after {
        let start = before
            .remove(&path)
            .unwrap_or(Content::Unknown(Incomplete::Limit));
        use Content::{Known, Missing, Unknown};
        let (kind, old, new, conversion) = match (start, end) {
            (Unknown(reason), _) | (_, Unknown(reason)) => {
                incomplete.get_or_insert(reason);
                continue;
            }
            (Missing, Missing) => continue,
            (Missing, Known { text, .. }) => {
                (ChangeKind::Added, Some(String::new()), text, Eol::Raw)
            }
            (Known { text, .. }, Missing) => {
                (ChangeKind::Deleted, text, Some(String::new()), Eol::Raw)
            }
            (
                Known {
                    digest: a,
                    text: old,
                    ..
                },
                Known {
                    digest: b,
                    text: new,
                    conversion,
                },
            ) => {
                if a == b {
                    continue;
                }
                (ChangeKind::Modified, old, new, conversion)
            }
        };
        let mut file = ChangedFile {
            undo_fingerprint: None,
            path,
            kind,
            lines: None,
            preview: None,
        };
        if let (Some(old), Some(new)) = (old, new)
            && Instant::now() < deadline
        {
            let evidence = evidence.files.get(&file.path);
            if kind == ChangeKind::Modified {
                file.undo_fingerprint = evidence.and_then(|e| e.proof(&old, &new, conversion));
            }
            let new = conversion.clean(&new);
            diff(&mut file, &old, &new, evidence, &mut remaining, deadline);
        }
        files.push(file);
    }
    files
}
