//! Inline attachments share the editor's cursor, wrapping and selection.
//! Only ranges inserted by the composer carry data. Identical text typed by
//! the user stays ordinary text.
use super::{InputView, cursor_byte, theme};
use oven_llm::ImageRef;
use tui_textarea::{AtomicRange, TextArea};

enum Payload {
    Image(ImageRef),
}

impl Payload {
    fn label(&self) -> &'static str {
        match self {
            Self::Image(_) => "[image]",
        }
    }
}

pub(super) struct Attachment {
    start: usize, // byte offset in the newline-joined draft
    payload: Payload,
}

impl InputView {
    pub(crate) fn has_attachments(&self) -> bool {
        !self.attachments.is_empty()
    }

    pub(crate) fn images(&self) -> impl Iterator<Item = &ImageRef> {
        self.attachments.iter().map(|a| match &a.payload {
            Payload::Image(image) => image,
        })
    }

    pub(crate) fn image_near_cursor(&self) -> Option<&ImageRef> {
        let cursor = cursor_byte(&self.text(), self.textarea.cursor());
        let preceding = self.attachments.partition_point(|a| a.start < cursor);
        self.images().nth(preceding.saturating_sub(1))
    }

    pub(crate) fn set_image_draft(&mut self, text: &str, images: Vec<ImageRef>) {
        self.set_text(text);
        for image in images {
            self.insert_image(image);
        }
    }

    pub(crate) fn insert_image(&mut self, image: ImageRef) {
        self.insert_attachment(Payload::Image(image));
    }

    fn insert_attachment(&mut self, payload: Payload) {
        let label = payload.label();
        self.edit(|area| {
            area.insert_str(label);
        });
        let start = cursor_byte(&self.text(), self.textarea.cursor()) - label.len();
        let index = self.attachments.partition_point(|a| a.start < start);
        self.attachments
            .insert(index, Attachment { start, payload });
        self.sync_attachments(true);
        self.refresh_popups();
    }

    pub(crate) fn caption(&self) -> String {
        let mut text = self.text();
        for a in self.attachments.iter().rev() {
            text.replace_range(a.start..a.start + a.payload.label().len(), "");
        }
        text.trim().to_owned()
    }

    // Each edit clears the textarea's atomic ranges. The cursor after an
    // edit marks the beginning of the untouched suffix. Anchoring to it
    // distinguishes deletion of the first vs. second of two identical tags.
    pub(super) fn edit(&mut self, change: impl FnOnce(&mut TextArea<'static>)) {
        if self.attachments.is_empty() {
            change(&mut self.textarea);
            return;
        }
        let before = self.text();
        let selection = self
            .textarea
            .selection_range()
            .map(|(start, _)| cursor_byte(&before, start));
        change(&mut self.textarea);
        if !self.textarea.atomic_ranges().is_empty() {
            return;
        }
        let after = self.text();
        let end = cursor_byte(&after, self.textarea.cursor());
        let old_end = before.len().saturating_sub(after.len() - end);
        let prefix = end.min(old_end).min(selection.unwrap_or(usize::MAX));
        let count = self.attachments.len();
        self.attachments.retain_mut(|a| {
            let label = a.payload.label();
            if a.start >= old_end {
                a.start = end + (a.start - old_end);
            } else if a.start + label.len() > prefix {
                return false;
            }
            after.get(a.start..a.start + label.len()) == Some(label)
        });
        self.sync_attachments(count != self.attachments.len());
    }

    fn sync_attachments(&mut self, changed: bool) {
        // TextArea history holds strings only. Start a new undo boundary
        // when the attachment set changes so undo can't restore a bare tag.
        if changed {
            self.textarea
                .set_lines(self.textarea.lines().to_vec(), self.textarea.cursor());
        }
        self.textarea.clear_custom_highlight();
        let text = self.text();
        let mut ranges = Vec::new();
        for a in &self.attachments {
            let prefix = &text[..a.start];
            let row = prefix.matches('\n').count();
            let line = prefix.rsplit('\n').next().unwrap_or_default();
            let label = a.payload.label();
            // Atomic ranges use character columns. Highlight spans use bytes.
            let start_col = line.chars().count();
            ranges.push(AtomicRange {
                row,
                start_col,
                end_col: start_col + label.chars().count(),
            });
            self.textarea.custom_highlight(
                ((row, line.len()), (row, line.len() + label.len())),
                theme::accent(),
                1,
            );
        }
        self.textarea.set_atomic_ranges(ranges);
    }
}
