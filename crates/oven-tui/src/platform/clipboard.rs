//! Local image paste and text copy, with an OSC52 fallback for copying.

use oven_app::images::{self, ClipboardImages};
use oven_errors::{Code, Report};
use oven_llm::ImageRef;

#[cfg(not(test))]
use std::sync::mpsc;
#[cfg(not(test))]
use std::time::Duration;

/// A clipboard that never answers — an unreachable X server, a manager that
/// hangs — must not freeze the UI: the copy runs on its own thread and the
/// caller waits for it only this long before falling back to OSC52.
#[cfg(not(test))]
const COPY_TIMEOUT: Duration = Duration::from_millis(250);

/// Called from the blocking import task, never from the terminal event loop.
pub(crate) fn paste_images(workspace: Option<&std::path::Path>) -> Result<Vec<ImageRef>, Report> {
    let mut clipboard = arboard::Clipboard::new().map_err(|e| {
        Report::new(
            Code::AttachmentFailed,
            format!("Cannot open clipboard: {e}"),
        )
    })?;
    if let Ok(paths) = clipboard.get().file_list()
        && !paths.is_empty()
    {
        return ClipboardImages::from_paths(paths)
            .ok_or_else(|| Report::new(Code::ImageFormat, "Choose PNG or JPEG files to paste"))?
            .load_from(workspace);
    }
    // arboard only reads TIFF on macOS. Use the original PNG/JPEG when available.
    #[cfg(target_os = "macos")]
    if let Some(bitmaps) = ClipboardImages::macos_bitmaps() {
        return bitmaps.load();
    }
    let image = clipboard.get_image().map_err(|_| {
        Report::new(
            Code::AttachmentFailed,
            "No clipboard image. Use /attach <path> instead.",
        )
    })?;
    let image = images::from_rgba(
        image.width as u32,
        image.height as u32,
        image.bytes.into_owned(),
    )?;
    Ok(vec![image])
}

/// Whether the text reached a clipboard.
#[cfg(not(test))]
pub fn copy(text: &str) -> bool {
    if text.is_empty() {
        return false;
    }
    let body = text.to_string();
    let (tx, rx) = mpsc::channel();
    let copied = std::thread::Builder::new()
        .name("oven-clipboard".into())
        .spawn(move || {
            let _ = tx.send(host_copy(&body));
        })
        .is_ok_and(|_| rx.recv_timeout(COPY_TIMEOUT).unwrap_or(false));
    copied || osc52(text)
}

/// Tests must not reach the clipboard of the machine running them: selecting
/// text in a rendered buffer succeeds as far as the transcript is concerned.
#[cfg(test)]
pub fn copy(_text: &str) -> bool {
    true
}

#[cfg(not(test))]
fn host_copy(text: &str) -> bool {
    arboard::Clipboard::new()
        .and_then(|mut c| c.set_text(text))
        .is_ok()
}

#[cfg(not(test))]
fn osc52(text: &str) -> bool {
    use std::io::{self, Write};

    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;

    let encoded = STANDARD.encode(text.as_bytes());
    write!(io::stdout(), "\x1b]52;c;{encoded}\x07")
        .and_then(|()| io::stdout().flush())
        .is_ok()
}
