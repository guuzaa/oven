//! Run with `cargo test -p oven-desktop --test browser_check -- --ignored`.
#[cfg(target_os = "macos")]
#[path = "../src/desktop/workbench/browser/macos.rs"]
mod native;
#[cfg(windows)]
#[path = "../src/desktop/workbench/browser/windows.rs"]
mod native;
#[cfg(any(target_os = "macos", windows))]
#[allow(unused_imports)] // libtest unit tests are disabled in this target.
#[path = "../src/desktop/workbench/browser/navigation.rs"]
mod navigation;
#[cfg(any(target_os = "macos", windows))]
#[allow(unused_imports)] // This target owns the main thread.
#[path = "../src/desktop/workbench/report/page.rs"]
mod report;
#[cfg(target_os = "macos")]
#[path = "../src/desktop/workbench/report/escape.rs"]
mod report_escape;

#[cfg(not(any(target_os = "macos", windows)))]
fn main() {}

#[cfg(any(target_os = "macos", windows))]
fn main() {
    // This test owns the main thread, so libtest cannot handle #[ignore].
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.iter().any(|arg| arg == "--list") {
        println!("browser_check: test");
        return;
    }
    if !args
        .iter()
        .any(|arg| matches!(arg.as_str(), "--ignored" | "--include-ignored"))
    {
        println!("test browser_check ... ignored (requires a graphical session)");
        return;
    }
    gpui_platform::application().run(fixture::run);
}

#[cfg(any(target_os = "macos", windows))]
mod fixture {
    use super::{native, navigation, report};
    use gpui::{AppContext, Empty, WindowOptions};
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::{rc::Rc, sync::Mutex, time::Duration};
    use tokio::sync::oneshot;
    use wry::{PageLoadEvent, WebViewBuilder};

    // A real origin lets the fixture exercise the History API and hash navigation.
    fn serve_fixture() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/start", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut socket in listener.incoming().flatten() {
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                let request = BufReader::new(&socket).lines();
                if request.map_while(Result::ok).any(|s| s.is_empty()) {
                    let _ = write!(
                        socket,
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{FIXTURE}",
                        FIXTURE.len()
                    );
                }
            }
        });
        url
    }

    async fn eval(view: &wry::WebView, script: &str) -> anyhow::Result<String> {
        let (tx, rx) = oneshot::channel();
        let tx = Mutex::new(Some(tx));
        view.evaluate_script_with_callback(script, move |result| {
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(result);
            }
        })?;
        Ok(rx.await?)
    }

    #[cfg(target_os = "macos")]
    async fn check_report_escape(view: &wry::WebView) -> anyhow::Result<()> {
        use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType};
        use objc2_foundation::{NSPoint, NSString};
        use wry::WebViewExtMacOS;
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let _listener = super::report_escape::Escape::listen(view, tx).unwrap();
        view.set_visible(true)?;
        view.focus()?;
        let web = view.webview();
        let window = web.window().unwrap();
        anyhow::ensure!(window.makeFirstResponder(Some(&web)));
        let key = NSString::from_str("\u{1b}");
        let event = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
            NSEventType::KeyDown, NSPoint::new(0.,0.), NSEventModifierFlags::empty(),
            0.,window.windowNumber(), None, &key, &key, false, 53).unwrap();
        window.postEvent_atStart(&event, true);
        anyhow::ensure!(rx.recv().await.is_some(), "focused report lost Escape");
        view.focus_parent()?;
        view.set_visible(false)?;
        Ok(())
    }

    async fn wait_for_report(
        view: &wry::WebView,
        cx: &gpui::AsyncApp,
        selector: &str,
    ) -> anyhow::Result<()> {
        let probe =
            format!("document.readyState === 'complete' && !!document.querySelector('{selector}')");
        for _ in 0..100 {
            match eval(view, &probe).await {
                Ok(result) if result == "true" => return Ok(()),
                Ok(_) => {}
                // Wry queues scripts without their callbacks until WebKit's
                // first load finishes. Only repeat a read-only readiness check.
                Err(e) if e.is::<oneshot::error::RecvError>() => {}
                Err(e) => return Err(e),
            }
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
        }
        anyhow::bail!("report did not finish loading {selector}")
    }

    async fn check_report(view: &wry::WebView, cx: &gpui::AsyncApp) -> anyhow::Result<()> {
        wait_for_report(view, cx, "summary").await?;
        let result = eval(view, r#"(() => {
            const visible = id => getComputedStyle(document.getElementById(id)).display !== 'none'
            if (!visible('settled') || visible('initial')) return 'initial state'
            document.querySelector('label[for=first]').click()
            document.querySelector('summary').click()
            if (visible('settled') || !visible('initial') || !document.querySelector('details').open) return 'controls'
            if (window.__ovenBrowser || location.href !== 'about:blank' || !document.querySelector('meta[http-equiv]')) return 'isolation'
            return 'ok'
        })()"#).await?;
        anyhow::ensure!(result.contains("ok"), "offline report failed: {result}");
        #[cfg(target_os = "macos")]
        check_report_escape(view).await?;
        view.load_url("http://127.0.0.1:1/blocked")?;
        cx.background_executor()
            .timer(Duration::from_millis(120))
            .await;
        anyhow::ensure!(
            native::current_url(view)? == "about:blank",
            "report navigated"
        );
        // Exercise the native script switch independently of the template's CSP.
        view.load_html(
            "<title>off</title><script>document.title='on'</script><p id='loaded'>report</p>",
        )?;
        wait_for_report(view, cx, "#loaded").await?;
        anyhow::ensure!(
            eval(view, "document.title === 'off'").await? == "true",
            "report script ran or failed to load"
        );
        Ok(())
    }

    async fn check(view: &wry::WebView, cx: &gpui::AsyncApp) -> anyhow::Result<()> {
        const CHECK: &str = r#"(() => {
            const act=(action,args={})=>window.__ovenBrowser({action,...args},"test",location.href);
            const check=(v,m)=>{if(!v) throw Error(m)};
            try {
                const span = document.createElement("div");
                span.style.cssText = "position:absolute;top:170px;white-space:pre;line-height:25px";
                span.textContent = "First line" + "\n".repeat(25) + "private last line";
                document.body.append(span);
                const s=act("snapshot").value;
                check(s.includes("First line"),s);
                check(s.includes('Name') && s.includes('Visible start') && s.includes('Inside container') && !s.includes('private'),s);
                scrollTo(0,document.body.scrollHeight);
                const bottom=act("snapshot").value;
                check(bottom.includes("private end") && !bottom.includes("Visible start"),bottom);
                scrollTo(0,0);
                act("snapshot");
                const before = document.documentElement.childElementCount;
                check(act("aim",{ref:"test-1"}).value,"cursor");
                check(document.documentElement.childElementCount===before+1,"missing cursor");
                check(document.elementFromPoint(75,40).localName==="button","cursor intercepted input");
                check(!act("snapshot").value.includes("Oven"),"cursor leaked into snapshot");
                act("clear_cursor");
                check(document.documentElement.childElementCount===before,"cursor cleanup");
                check(act("style",{ref:"test-1"}).value.includes("140"),"style");
                act("click",{ref:"test-1"});
                act("fill",{ref:"test-2",value:"hello"});
                check(document.querySelector('input').value==="hello","fill");
                check(act("fill",{ref:"test-3",value:"x"}).error,"password");
                act("select",{ref:"test-4",value:"two"});
                check(document.querySelector('select').value==="two","select");
                check(act("console").value.includes("fixture warning"),"console");
                check(act("network").value,"network");
                check(act("scroll",{delta:50}).value && scrollY > 0,"scroll");
                check(act("wait",{text:"Sample"}).value,"wait");
                check(act("click",{ref:"missing"}).error,"stale");
                check(count===1,"click");
                return "pass";
            } catch(e) {return String(e)}
        })()"#;
        let result = eval(view, CHECK).await?;
        anyhow::ensure!(result == r#""pass""#, "DOM fixture failed: {result}");
        let image = native::screenshot(view).await?;
        anyhow::ensure!(image.starts_with("iVBORw0KGgo"), "invalid PNG");
        native::pointer(view, 50., 45.).await?;
        native::press(view, "ArrowDown").await?;
        for _ in 0..30 {
            if eval(view, "count===2 && keys===1").await? == "true" {
                return Ok(());
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        anyhow::bail!("native input failed: {}", eval(view, "[count,keys]").await?)
    }

    async fn check_navigation(
        view: &wry::WebView,
        nav: &navigation::Navigation,
        cx: &gpui::AsyncApp,
    ) -> anyhow::Result<()> {
        let url = native::current_url(view)?;
        let route = "Number(window.__ovenBrowser({action:'route'},'',location.href).value)";
        let initial = eval(view, route).await?.parse()?;
        nav.sync_route(initial);
        nav.grant_read(&url);
        anyhow::ensure!(nav.can_read(&url));
        eval(view, "history.pushState({},'', '/private'); console.warn('private message'); setTimeout(() => fetch('/private-data'), 20)").await?;
        let diagnostics = "['network','console'].map(action=>window.__ovenBrowser({action},'',location.href).value).join(' ')";
        for _ in 0..30 {
            if eval(view, diagnostics).await?.contains("private-data") {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
        let private = eval(view, diagnostics).await?;
        anyhow::ensure!(
            private.contains("private-data") && private.contains("private message"),
            "{private}"
        );
        eval(view, "history.replaceState({},'', '/start')").await?;
        anyhow::ensure!(native::current_url(view)? == url);
        let stale = format!(
            "!!window.__ovenBrowser({{action:'console'}},'',location.href,{initial}).error"
        );
        anyhow::ensure!(eval(view, &stale).await? == "true", "stale action accepted");
        nav.sync_route(eval(view, route).await?.parse()?);
        anyhow::ensure!(!nav.can_read(&url), "route round trip kept read access");
        anyhow::ensure!(
            !eval(view, diagnostics).await?.contains("private"),
            "diagnostics leaked"
        );

        let anchor = format!("{url}#anchor");
        nav.grant_read(&url);
        nav.begin_url(view, &anchor);
        view.load_url(&anchor)?;
        for _ in 0..30 {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            if nav.recover_load(view) {
                native::stop_loading(view);
                anyhow::bail!("anchor misreported as a failed load");
            }
            if !nav.loading() {
                break;
            }
        }
        anyhow::ensure!(
            !nav.loading() && native::current_url(view)? == anchor && !nav.can_read(&anchor),
            "anchor navigation did not finish or retained authorization"
        );
        #[cfg(target_os = "macos")]
        {
            // A forbidden HTTP port exercises WKWebView's provisional failure.
            nav.begin();
            view.load_url("http://127.0.0.1:1/")?;
            for _ in 0..30 {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if nav.recover_load(view) {
                    native::stop_loading(view);
                    break;
                }
                if !nav.loading() {
                    break;
                }
            }
            anyhow::ensure!(!nav.loading(), "failed load blocked the next navigation");
            nav.begin();
            view.load_html("<p>Recovered</p>")?;
            while nav.loading() {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
            }
            anyhow::ensure!(
                eval(view, "document.body.innerText")
                    .await?
                    .contains("Recovered")
            );
        }
        Ok(())
    }

    const FIXTURE: &str = r#"<button style="position:fixed;left:5px;top:5px;width:140px;height:70px" onclick="count++">Run</button>
        <p style="margin-top:100px">Sample</p>
        <input aria-label="Name"><input type="password" value="private">
        <select><option>one</option><option>two</option></select>
        <div style="height:30px;overflow:auto">Inside container<div style="height:70px"></div>
            private clipped text<button aria-label="private clipped button">hidden</button></div>
        <div style="opacity:0">private transparent<button aria-label="private transparent button">hidden</button></div>
        <div role="region">Visible start<div style="height:1200px"></div>private end</div>
        <div style="position:absolute;left:1800px;top:100px">private side</div>
        <script>let count=0, keys=0; onkeydown=()=>keys++;console.warn('fixture warning')</script>"#;

    pub(super) fn run(cx: &mut gpui::App) {
        let window = cx.open_window(WindowOptions::default(), |window, cx| {
            let html = report::render(include_str!("../../../../docs/visual-results/report.html"))
                .unwrap();
            let page = report::open(window, &html).unwrap();
            let (loaded, ready) = oneshot::channel();
            let (escape, mut keys) = tokio::sync::mpsc::channel(1);
            let tx = Mutex::new(Some(loaded));
            let nav = Rc::new(navigation::Navigation::default());
            let events = nav.clone();
            let view = WebViewBuilder::new()
                .with_incognito(true)
                .with_ipc_handler(move |msg| {
                    if msg.body() == "oven:escape" {
                        let _ = escape.try_send(());
                    }
                })
                .with_initialization_script_for_main_only(
                    include_str!("../src/desktop/workbench/browser/escape.js"),
                    false,
                )
                .with_bounds(wry::Rect {
                    position: wry::dpi::LogicalPosition::new(0., 0.).into(),
                    size: wry::dpi::LogicalSize::new(600., 380.).into(),
                })
                .with_initialization_script(include_str!(
                    "../src/desktop/workbench/browser/page.js"
                ))
                .with_url(serve_fixture())
                .with_on_page_load_handler(move |event, _| {
                    let finished = matches!(event, PageLoadEvent::Finished);
                    events.on_load(event);
                    if finished && let Some(tx) = tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                })
                .build_as_child(window)
                .unwrap();
            cx.spawn(async move |cx| {
                let deadline = cx.background_executor().timer(Duration::from_secs(20));
                let test = async {
                    ready.await?;
                    check_report(&page, cx).await?;
                    drop(page);
                    check(&view, cx).await?;
                    native::press(&view, "Escape").await?;
                    anyhow::ensure!(keys.recv().await.is_some(), "missing WebView Escape");
                    check_navigation(&view, &nav, cx).await
                };
                let result: anyhow::Result<()> = tokio::select! {
                    _ = deadline => Err(anyhow::anyhow!("browser timed out")),
                    result = test => result,
                };
                if let Err(error) = result {
                    eprintln!("{error}");
                    std::process::exit(1)
                }
                println!("Offline report, DOM, viewport, screenshot, input and navigation passed");
                cx.update(|cx| cx.quit());
            })
            .detach();
            cx.new(|_| Empty)
        });
        cx.spawn(async move |_| {
            if let Err(error) = window.await {
                eprintln!("Could not open browser test window: {error}");
                std::process::exit(1);
            }
        })
        .detach();
        cx.activate(true);
    }
}
