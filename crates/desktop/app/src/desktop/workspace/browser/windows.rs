use anyhow::{Result, anyhow, ensure};
use serde_json::{Value, json};
use tokio::sync::oneshot;
use webview2_com::CallDevToolsProtocolMethodCompletedHandler;
use windows::core::HSTRING;
use wry::{WebView, WebViewExtWindows};

pub(super) fn current_url(view: &WebView) -> Result<String> {
    Ok(view.url()?)
}

pub(super) fn stop_loading(view: &WebView) {
    // SAFETY: The WebView2 controller is on its owning UI thread.
    let _ = unsafe { view.webview().Stop() };
}

// Only the three fixed methods below are callable. No debugging port is opened.
async fn command(view: &WebView, method: &str, params: Value) -> Result<Value> {
    let (tx, rx) = oneshot::channel();
    let callback =
        CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |status, data| {
            let _ = tx.send(status.map(|_| data));
            Ok(())
        }));
    // SAFETY: The WebView2 controller and the handler are used on their owning UI thread.
    unsafe {
        view.webview().CallDevToolsProtocolMethod(
            &HSTRING::from(method),
            &HSTRING::from(params.to_string()),
            &callback,
        )?;
    }
    let data: Value = serde_json::from_str(&rx.await??)?;
    ensure!(data.get("error").is_none(), "WebView2 command failed");
    Ok(data)
}

pub(super) async fn screenshot(view: &WebView) -> Result<String> {
    let result = command(
        view,
        "Page.captureScreenshot",
        json!({"format":"png","captureBeyondViewport":false}),
    )
    .await?;
    result["data"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| anyhow!("WebView2 screenshot failed"))
}

pub(super) async fn pointer(view: &WebView, x: f64, y: f64) -> Result<()> {
    let size = view.bounds()?.size.to_logical::<f64>(1.);
    ensure!(
        x >= 0. && y >= 0. && x < size.width && y < size.height,
        "Outside viewport"
    );
    for kind in ["mousePressed", "mouseReleased"] {
        command(
            view,
            "Input.dispatchMouseEvent",
            json!({"type":kind,"x":x,"y":y,"button":"left","clickCount":1}),
        )
        .await?;
    }
    Ok(())
}

pub(super) async fn press(view: &WebView, key: &str) -> Result<()> {
    let code = match key {
        "Enter" => 13,
        "Escape" => 27,
        "Tab" => 9,
        "ArrowLeft" => 37,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "ArrowUp" => 38,
        "Backspace" => 8,
        "Space" => 32,
        _ => anyhow::bail!("Unsupported key"),
    };
    for kind in ["keyDown", "keyUp"] {
        let text = match (kind, key) {
            ("keyDown", "Enter") => "\r",
            ("keyDown", "Space") => " ",
            _ => "",
        };
        let params = json!({
            "type": kind,
            "key": if key == "Space" { " " } else { key },
            "code": key,
            "windowsVirtualKeyCode": code,
            "text": text,
        });
        command(view, "Input.dispatchKeyEvent", params).await?;
    }
    Ok(())
}
