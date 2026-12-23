use gpui::{App, ClipboardEntry, ClipboardItem};
use oven_app::images::ClipboardImages;

pub(super) fn take(item: &mut ClipboardItem, mixed: bool, _cx: &App) -> Option<ClipboardImages> {
    let mut images = Vec::new();
    let mut paths = Vec::new();
    for entry in &mut item.entries {
        match entry {
            ClipboardEntry::Image(image) => images.push(std::mem::take(&mut image.bytes)),
            ClipboardEntry::ExternalPaths(files) => paths.extend_from_slice(files.paths()),
            ClipboardEntry::String(_) => {}
        }
    }
    if !images.is_empty() {
        return Some(ClipboardImages::Encoded(images.into()));
    }
    // GPUI can return just the URL when a browser offers both text and an image.
    #[cfg(target_os = "macos")]
    if paths.is_empty() && !_cx.is_test() {
        return ClipboardImages::macos_bitmaps();
    }
    if mixed && !paths.is_empty() {
        return Some(ClipboardImages::Files(paths));
    }
    ClipboardImages::from_paths(paths)
}
