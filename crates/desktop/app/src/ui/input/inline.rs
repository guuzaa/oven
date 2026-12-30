//! Only object characters with an entry carry data. A literal U+FFFC is ordinary text.
use super::Field;
use crate::i18n::{Caption, Key, error::caption};
use gpui::{App, ClipboardItem, Context, Global, Window};
use oven_llm::ImageRef;
use std::{ops::Range, path::PathBuf, sync::Arc};

pub(crate) const OBJECT: &str = "\u{fffc}";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Item {
    File { path: PathBuf, bytes: Option<u64> },
    Image(ImageRef),
    Quote(Quote),
    Paste { text: Arc<str>, lines: usize },
}

pub(crate) type BlockId = (usize, usize, usize);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct QuotePart {
    pub block: BlockId,
    pub start: usize,
    pub excerpt: Range<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Quote {
    pub anchor: Option<Arc<oven_store::chat::Anchor>>,
    pub text: Arc<str>,
    pub owner: Option<gpui::EntityId>,
    pub parts: Arc<[QuotePart]>,
}

#[cfg(test)]
impl From<&str> for Quote {
    fn from(text: &str) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }
}

const MAX_PASTE_LINES: usize = 6;
const MAX_PASTE_CHARS: usize = 4096;

impl Item {
    pub(super) fn long_paste(text: &str) -> Option<Self> {
        let lines = text.split('\n').count();
        if lines <= MAX_PASTE_LINES && text.chars().nth(MAX_PASTE_CHARS).is_none() {
            return None;
        }
        Some(Self::Paste {
            text: text.into(),
            lines,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Inline {
    pub at: usize,
    pub item: Item,
}

impl Inline {
    pub fn end(&self) -> usize {
        self.at + OBJECT.len()
    }
}

#[derive(Default, Clone)]
pub(crate) struct Fragment {
    pub text: String,
    pub items: Vec<Inline>,
}

impl Fragment {
    pub(crate) fn message_clipboard(self, text: String, cx: &mut App) -> ClipboardItem {
        if self.items.is_empty() {
            return ClipboardItem::new_string(text);
        }
        let token = uuid::Uuid::new_v4().to_string();
        let clip = ClipboardItem::new_string_with_metadata(text, token.clone());
        cx.set_global(Copied { token, data: self });
        clip
    }

    pub fn push(&mut self, item: Item) {
        self.items.push(Inline {
            at: self.text.len(),
            item,
        });
        self.text.push_str(OBJECT);
    }

    pub fn images(&self) -> impl Iterator<Item = &ImageRef> {
        images(&self.items)
    }

    pub fn expand(&self, mut label: impl FnMut(&Item) -> String) -> String {
        let mut result = String::new();
        let mut last = 0;
        for entry in &self.items {
            result.push_str(&self.text[last..entry.at]);
            result.push_str(&label(&entry.item));
            last = entry.end();
        }
        result.push_str(&self.text[last..]);
        result
    }
}

fn images(items: &[Inline]) -> impl Iterator<Item = &ImageRef> {
    items.iter().filter_map(|a| match &a.item {
        Item::Image(image) => Some(image),
        _ => None,
    })
}

// The system clipboard gets portable text and an opaque token. Never deserialize
// an image handle, path or other capability from clipboard metadata.
struct Copied {
    token: String,
    data: Fragment,
}
impl Global for Copied {}

pub(super) struct Pending {
    id: uuid::Uuid,
    at: usize,
    replace_from: Option<usize>,
    result: Option<Result<Fragment, Caption>>,
}

impl Field {
    pub fn importing(&self) -> bool {
        !self.imports.is_empty()
    }

    pub fn begin_import(&mut self, at: Option<usize>) -> uuid::Uuid {
        let id = uuid::Uuid::new_v4();
        // Clipboard pastes replace a selection. Drops and the picker insert
        // at an explicit position, even when text happens to be selected.
        let selection = self.selection();
        self.imports.push_back(Pending {
            id,
            at: at.unwrap_or(selection.end),
            replace_from: (at.is_none() && !selection.is_empty()).then_some(selection.start),
            result: None,
        });
        id
    }
    pub fn finish_import(
        &mut self,
        id: uuid::Uuid,
        result: Result<Fragment, Caption>,
        cx: &mut Context<Self>,
    ) {
        if let Some(job) = self.imports.iter_mut().find(|j| j.id == id) {
            job.result = Some(result);
            self.apply_imports(cx);
        }
    }
    // Resolve in gesture order, even when a later file finishes decoding first.
    // The caret can move while a job is pending. Never interrupt marked text.
    pub(super) fn apply_imports(&mut self, cx: &mut Context<Self>) {
        while !self.composing() && self.imports.front().is_some_and(|job| job.result.is_some()) {
            let job = self.imports.pop_front().unwrap();
            let at = job.at;
            let range = job
                .replace_from
                .map(|start| start..at)
                .filter(|range| *range == self.selection())
                .unwrap_or(at..at);
            let batch = job.result.unwrap().and_then(|batch| {
                self.validate_insert(&range, &batch)?;
                Ok(batch)
            });
            match batch {
                Ok(batch) if !range.is_empty() => self.insert_fragment(range, batch, cx),
                Ok(batch) => self.insert_batch(at, batch, cx),
                Err(e) => {
                    cx.emit(InvalidInsert(e));
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn insert_batch(&mut self, at: usize, batch: Fragment, cx: &mut Context<Self>) {
        let len = batch.text.len();
        let (a, c) = (self.anchor, self.cursor);
        self.insert_fragment(at..at, batch, cx);
        for next in &mut self.imports {
            if next.at == at {
                next.at += len;
            }
        }
        if a != at || c != at {
            let adjust = |i| if i > at { i + len } else { i };
            self.anchor = adjust(a);
            self.cursor = adjust(c);
        }
    }

    pub fn images(&self) -> impl Iterator<Item = &ImageRef> {
        images(&self.items)
    }

    pub fn fragment(&self, range: Range<usize>) -> Fragment {
        Fragment {
            text: self.text[range.clone()].to_owned(),
            items: self
                .items
                .iter()
                .filter(|i| range.contains(&i.at))
                .map(|i| Inline {
                    at: i.at - range.start,
                    item: i.item.clone(),
                })
                .collect(),
        }
    }

    pub(super) fn copy_fragment(&self, range: Range<usize>, cx: &mut App) -> ClipboardItem {
        let data = self.fragment(range);
        if data.items.is_empty() {
            return ClipboardItem::new_string(data.text);
        }
        let token = uuid::Uuid::new_v4().to_string();
        let text = data.expand(|item| match item {
            Item::Quote(Quote { text: q, .. }) | Item::Paste { text: q, .. } => q.to_string(),
            Item::File { path, .. } => oven_host::display_path(path),
            Item::Image(_) => "[image]".to_owned(),
        });
        let mut clip = ClipboardItem::new_string_with_metadata(text, token.clone());
        if data.items.len() == 1
            && data.text == OBJECT
            && let Some(image) = data.images().next()
            && let Ok(bytes) = image.read()
        {
            let fmt = if image.media_type == "image/png" {
                gpui::ImageFormat::Png
            } else {
                gpui::ImageFormat::Jpeg
            };
            clip.entries
                .push(gpui::ClipboardEntry::Image(gpui::Image::from_bytes(
                    fmt,
                    bytes.to_vec(),
                )));
        }
        cx.set_global(Copied { token, data });
        clip
    }

    pub(super) fn paste_fragment(
        &mut self,
        clip: &ClipboardItem,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(saved) = cx
            .try_global::<Copied>()
            .filter(|c| clip.metadata() == Some(&c.token))
        else {
            return false;
        };
        let data = saved.data.clone();
        let range = self.selection();
        if let Err(error) = self.validate_insert(&range, &data) {
            cx.emit(InvalidInsert(error));
        } else {
            self.insert_fragment(range, data, cx);
            w.notify_text_input_changed(&self.focus);
        }
        true
    }

    fn validate_insert(&self, range: &Range<usize>, data: &Fragment) -> Result<(), Caption> {
        let mut all: Vec<_> = self
            .items
            .iter()
            .filter(|a| !range.contains(&a.at))
            .filter_map(|a| {
                if let Item::Image(image) = &a.item {
                    Some(image.clone())
                } else {
                    None
                }
            })
            .collect();
        all.extend(data.images().cloned());
        if all.is_empty() {
            Ok(())
        } else {
            oven_app::images::validate_attachments(&all)
                .map_err(|e| caption(e, Key::AttachmentFailed))
        }
    }

    pub(super) fn rebase(&mut self, r: Range<usize>, len: usize) {
        for job in &mut self.imports {
            // Never overwrite edits made while the clipboard was decoding.
            job.replace_from = None;
            let at = &mut job.at;
            if *at > r.end || (*at == r.end && !r.is_empty()) {
                *at = *at - r.len() + len;
            } else if *at > r.start {
                *at = r.start;
            }
        }
        self.items.retain_mut(|item| {
            if r.contains(&item.at) {
                return false;
            }
            if item.at >= r.end {
                item.at = item.at - r.len() + len;
            }
            true
        });
    }

    pub fn insert_fragment(&mut self, r: Range<usize>, mut data: Fragment, cx: &mut Context<Self>) {
        if self.composing()
            || !self.text.is_char_boundary(r.start)
            || !self.text.is_char_boundary(r.end)
        {
            return;
        }
        self.history
            .record(&self.text, self.anchor, self.cursor, false, &self.items);
        self.rebase(r.clone(), data.text.len());
        let at = self.items.partition_point(|i| i.at < r.start);
        for item in &mut data.items {
            item.at += r.start;
        }
        self.items.splice(at..at, data.items);
        self.cursor = r.start + data.text.len();
        self.anchor = self.cursor;
        self.text.replace_range(r, &data.text);
        self.markdown = Default::default();
        self.preferred_x = None;
        self.reveal.set(true);
        self.draft_layout.take();
        cx.notify();
    }

    pub fn insert_item(&mut self, item: Item, cx: &mut Context<Self>) {
        let mut data = Fragment::default();
        data.push(item);
        self.insert_fragment(self.selection(), data, cx);
    }
}

pub(crate) struct InvalidInsert(pub Caption);
impl gpui::EventEmitter<InvalidInsert> for Field {}
