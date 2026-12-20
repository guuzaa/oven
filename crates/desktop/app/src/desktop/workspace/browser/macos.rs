use anyhow::{Result, anyhow, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use block2::RcBlock;
use objc2::AnyThread;
use objc2_app_kit::{
    NSBitmapImageFileType, NSBitmapImageRep, NSEvent, NSEventModifierFlags, NSEventType, NSImage,
};
use objc2_foundation::{NSDictionary, NSError, NSPoint, NSString};
use std::cell::RefCell;
use tokio::sync::oneshot;
use wry::{WebView, WebViewExtMacOS};

pub(super) fn current_url(view: &WebView) -> Result<String> {
    // Wry 0.53 unwraps WKWebView.URL, which can be nil after a failed first load.
    // SAFETY: This and the navigation checks run on the owning UI thread.
    let url = unsafe { view.webview().URL().and_then(|url| url.absoluteString()) };
    Ok(url.map(|s| s.to_string()).unwrap_or_default())
}

pub(super) fn is_loading(view: &WebView) -> bool {
    // SAFETY: Called on the owning UI thread.
    unsafe { view.webview().isLoading() }
}

pub(super) fn stop_loading(view: &WebView) {
    // SAFETY: Called on the owning UI thread.
    unsafe { view.webview().stopLoading() }
}

fn png(image: &NSImage) -> Option<String> {
    let data = image.TIFFRepresentation()?;
    let bitmap = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &data)?;
    // SAFETY: An empty options dictionary has no values with mismatched types.
    let data = unsafe {
        bitmap
            .representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())?
    };
    (data.length() <= 9 * 1024 * 1024).then(|| STANDARD.encode(data.to_vec()))
}

pub(super) async fn screenshot(view: &WebView) -> Result<String> {
    let (tx, rx) = oneshot::channel();
    let sender = RefCell::new(Some(tx));
    let callback = RcBlock::new(move |image: *mut NSImage, _error: *mut NSError| {
        if let Some(tx) = sender.take() {
            // SAFETY: WebKit keeps the nullable result alive throughout this block.
            let _ = tx.send(unsafe { image.as_ref() }.and_then(png));
        }
    });
    // SAFETY: Called on GPUI's main thread. The copied block owns its sender.
    unsafe {
        view.webview()
            .takeSnapshotWithConfiguration_completionHandler(None, &callback);
    }
    rx.await?
        .ok_or_else(|| anyhow!("WebKit screenshot failed or exceeded 9 MiB"))
}

pub(super) async fn pointer(view: &WebView, x: f64, y: f64) -> Result<()> {
    let web = view.webview();
    let window = web.window().ok_or_else(|| anyhow!("No browser window"))?;
    let size = web.bounds().size;
    ensure!(
        x >= 0. && y >= 0. && x < size.width && y < size.height,
        "Outside viewport"
    );
    let point = NSPoint::new(x, if web.isFlipped() { y } else { size.height - y });
    let pos = web.convertPoint_toView(point, None);
    for kind in [NSEventType::LeftMouseDown, NSEventType::LeftMouseUp] {
        let event = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind, pos, NSEventModifierFlags::empty(), 0., window.windowNumber(), None, 0, 1, 1.
        ).ok_or_else(|| anyhow!("Cannot create mouse event"))?;
        if kind == NSEventType::LeftMouseDown {
            web.mouseDown(&event);
        } else {
            web.mouseUp(&event);
        }
    }
    Ok(())
}

pub(super) async fn press(view: &WebView, key: &str) -> Result<()> {
    let (code, text) = match key {
        "Enter" => (36, "\r"),
        "Escape" => (53, "\u{1b}"),
        "Tab" => (48, "\t"),
        "ArrowLeft" => (123, "\u{f702}"),
        "ArrowRight" => (124, "\u{f703}"),
        "ArrowDown" => (125, "\u{f701}"),
        "ArrowUp" => (126, "\u{f700}"),
        "Backspace" => (51, "\u{7f}"),
        "Space" => (49, " "),
        _ => anyhow::bail!("Unsupported key"),
    };
    let web = view.webview();
    let window = web.window().ok_or_else(|| anyhow!("No browser window"))?;
    let chars = NSString::from_str(text);
    for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            kind, NSPoint::new(0., 0.), NSEventModifierFlags::empty(), 0.,
            window.windowNumber(), None, &chars, &chars, false, code
        ).ok_or_else(|| anyhow!("Cannot create key event"))?;
        if kind == NSEventType::KeyDown {
            web.keyDown(&event);
        } else {
            web.keyUp(&event);
        }
    }
    Ok(())
}
