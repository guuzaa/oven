//! One immutable page ahead of the current transcript. The summary belongs
//! to the active context but never participates in prompt navigation or undo.
use super::{Collapsible, LineKind, Transcript, shift_of};
use oven_app::keybindings::{Keymap, Shortcut};
use oven_app::{HistoryEntry, session::ArchivedPage};
use ratatui::layout::{Position, Rect};

fn label(kind: LineKind, keys: &Keymap) -> Option<String> {
    let (name, key) = match kind {
        LineKind::Earlier => ("↑ Earlier messages", Shortcut::Earlier),
        LineKind::Newer => ("↓ Newer messages", Shortcut::Newer),
        LineKind::Compacted => ("Context compacted", Shortcut::Summary),
        _ => return None,
    };
    let binding = keys.primary(key);
    Some(if binding.is_empty() {
        name.to_owned()
    } else {
        format!("{name} · {binding}")
    })
}

impl Transcript {
    pub(crate) fn archive_image(&self, index: usize) -> Option<oven_llm::ImageRef> {
        self.archive_images.get(index).cloned()
    }

    fn seed_context(
        &mut self,
        entries: &[HistoryEntry],
        summarized: bool,
        keys: &Keymap,
        archived: bool,
    ) {
        let mut messages = entries;
        if summarized && let Some((first, rest)) = entries.split_first() {
            let text = first.message.text();
            let body = text
                .split_once("\n\n")
                .map_or(text.as_str(), |(_, body)| body);
            self.append_row(
                LineKind::Compacted,
                label(LineKind::Compacted, keys).unwrap(),
                Some(Collapsible::collapsed(body)),
            );
            messages = rest;
        }
        let timed = messages
            .iter()
            .map(|e| (e.message.as_ref(), e.timestamp, e.thinking_ms));
        self.seed_messages(timed, archived);
    }

    pub(crate) fn restore_context(
        &mut self,
        entries: &[HistoryEntry],
        summarized: bool,
        keep_page: bool,
        keys: &Keymap,
        keep_position: bool,
    ) {
        let mut fresh = Self::new();
        if keep_position {
            fresh.top = self.top;
        }
        if summarized {
            if keep_page && self.archive_rows > 0 {
                fresh.archive_images = std::mem::take(&mut self.archive_images);
                for row in self.rows.drain(..self.archive_rows) {
                    fresh.append_row(row.kind, row.text, row.collapsible);
                }
            } else {
                fresh.push_row(LineKind::Earlier, &label(LineKind::Earlier, keys).unwrap());
            }
            fresh.archive_rows = fresh.rows.len();
        }
        fresh.seed_context(entries, summarized, keys, false);
        if keep_page
            && summarized
            && let Some(previous) = self.rows.first()
            && previous.kind == LineKind::Compacted
            && let Some(detail) = &previous.collapsible
            && let Some(current) = fresh
                .rows
                .get_mut(fresh.archive_rows)
                .and_then(|row| row.collapsible.as_mut())
        {
            current.restore_open_state(detail.open_state());
        }
        *self = fresh;
    }

    pub(crate) fn archive_page(
        page: &ArchivedPage,
        newer: bool,
        area: Rect,
        keys: &Keymap,
    ) -> Self {
        let mut prefix = Self::new();
        prefix.area = area;
        if page.earlier.is_some() {
            prefix.push_row(LineKind::Earlier, &label(LineKind::Earlier, keys).unwrap());
        } else {
            prefix.push_row(LineKind::System, "Beginning of conversation");
        }
        prefix.seed_context(&page.messages, page.starts_with_summary, keys, true);
        if newer {
            prefix.push_row(LineKind::Newer, &label(LineKind::Newer, keys).unwrap());
        }
        prefix
    }

    /// Both prefixes are nonempty so the active rows keep their leading
    /// separators. Reuse the active Markdown layouts, including a live tail.
    pub(crate) fn replace_archive(&mut self, mut page: Self, automatic: bool) {
        let old = self.archive_rows;
        let new = page.rows.len();
        let old_lines = self
            .row_offsets
            .get(old)
            .copied()
            .unwrap_or(self.history_lines);
        if self.width() != page.width() {
            page.area = self.area;
            page.rewrap_all();
        }
        let delta = shift_of(old_lines, page.history_lines);
        let moved = |i: usize| i - old + new;
        for (offset, row) in self.row_offsets[old..]
            .iter_mut()
            .zip(&mut self.rows[old..])
        {
            *offset = offset.saturating_add_signed(delta);
            for header in &mut row.headers {
                header.line = header.line.saturating_add_signed(delta);
            }
        }
        self.history_lines = self.history_lines.saturating_add_signed(delta);
        self.rows.splice(..old, page.rows);
        self.layouts.splice(..old, page.layouts);
        self.row_offsets.splice(..old, page.row_offsets);
        let active = |i: &usize| *i >= old;
        page.prompt_rows
            .extend(self.prompt_rows.iter().copied().filter(active).map(moved));
        self.prompt_rows = page.prompt_rows;
        page.pending_folds
            .extend(self.pending_folds.iter().copied().filter(active).map(moved));
        self.pending_folds = page.pending_folds;
        page.resident.get_mut().extend(
            self.resident
                .get_mut()
                .iter()
                .copied()
                .filter(active)
                .map(moved),
        );
        self.resident = page.resident;
        self.activity_row = self.activity_row.map(moved);
        if let Some(changes) = &mut self.changes {
            changes.row = moved(changes.row);
        }
        self.archive_rows = new;
        self.archive_images = page.archive_images;
        self.clear_selection();
        self.hovered_collapsible = None;
        self.last_click = None;
        self.sticky_prompt = None;
        self.follow_hint = None;
        self.top = if automatic {
            self.top.map(|line| line.saturating_add_signed(delta))
        } else {
            Some(0)
        };
    }

    pub(crate) fn archive_visible(&self) -> bool {
        self.archive_rows > 0 && self.render_start == 0 && self.height() > 0
    }

    pub(crate) fn archive_click(&self, column: u16, row: u16) -> Option<Shortcut> {
        if self.archive_rows == 0
            || !self.area.contains(Position { x: column, y: row })
            || self.follow_hint == Some(row)
        {
            return None;
        }
        let line = self.screen_line_at(row);
        let idx = self.row_at_line(line)?;
        let (start, _) = self.row_wrapped_range(idx)?;
        if line < start {
            return None;
        }
        match self.rows[idx].kind {
            LineKind::Earlier => Some(Shortcut::Earlier),
            LineKind::Newer => Some(Shortcut::Newer),
            LineKind::Compacted if self.collapsible_header_at(row).is_some() => {
                Some(Shortcut::Summary)
            }
            _ => None,
        }
    }

    pub(crate) fn toggle_summary(&mut self, click: Option<u16>) {
        let idx = if let Some(row) = click {
            self.row_at_line(self.screen_line_at(row))
        } else {
            let end = self.render_start + self.height();
            self.rows
                .iter()
                .enumerate()
                .find(|(i, row)| {
                    row.kind == LineKind::Compacted
                        && self
                            .row_span(*i)
                            .is_some_and(|(a, b)| b > self.render_start && a < end)
                })
                .map(|(i, _)| i)
                .or(Some(self.archive_rows))
        };
        let Some(idx) = idx else { return };
        let Some(header) = self
            .rows
            .get(idx)
            .and_then(|row| row.headers.first())
            .cloned()
        else {
            return;
        };
        self.toggle_collapsible(idx, &header);
        if click.is_none()
            && !(self.render_start..self.render_start + self.height()).contains(&header.line)
        {
            self.top = Some(header.line);
        }
    }

    pub(crate) fn archive_labels(&mut self, keys: &Keymap) {
        if self.archive_rows == 0 {
            return;
        }
        for i in 0..=self.archive_rows.min(self.rows.len().saturating_sub(1)) {
            if let Some(text) = label(self.rows[i].kind, keys)
                && self.rows[i].text != text
            {
                self.rows[i].text = text;
                self.rewrap_row(i);
            }
        }
    }
}
