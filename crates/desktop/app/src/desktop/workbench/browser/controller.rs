use super::navigation::Navigation;
use super::{Browser, Desktop, Key, LocalSessionId, Tab, Tool, address, allowed, native};
use crate::runtime::{BrowserConnection, preferences::General};
use anyhow::{Result, anyhow, bail, ensure};
use gpui::{AsyncWindowContext, Context, PromptButton, PromptLevel, WeakEntity, Window};
use oven_app::{
    CancellationToken,
    browser::{BrowserAction as Action, BrowserOutput},
};
use oven_client::BrowserRequest;
use serde_json::{Value, json};
use std::{cell::RefCell, path::PathBuf, rc::Rc, sync::Mutex, time::Duration};
use tokio::sync::oneshot;
use url::Url;
use wry::WebView;

const MAX_TABS: usize = 8;
const POLL: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(super) struct PageState {
    pub(super) nav: Navigation,
    site: RefCell<Option<String>>,
    download: RefCell<Option<Download>>,
}

// Site consent is deliberately separate from ordinary document read access.
fn site_for(action: &Action, detail: &str) -> Option<String> {
    match action {
        Action::Navigate { .. }
        | Action::Reload
        | Action::Snapshot
        | Action::Style { .. }
        | Action::Wait { .. }
        | Action::Click { .. }
        | Action::Fill { .. }
        | Action::Select { .. }
        | Action::Scroll { .. } => {
            let url = Url::parse(detail).ok()?;
            allowed(&url).then(|| url.origin().ascii_serialization())
        }
        _ => None,
    }
}

struct Download {
    url: String,
    path: Option<PathBuf>,
    done: oneshot::Sender<bool>,
}

impl PageState {
    pub(super) fn check_site(&self, url: &str) {
        let mut site = self.site.borrow_mut();
        if let Some(origin) = site.as_ref()
            && !Url::parse(url)
                .is_ok_and(|u| allowed(&u) && u.origin().ascii_serialization() == *origin)
        {
            site.take();
        }
    }

    fn describe_element(&self, args: &Value) -> Result<String> {
        let Some(reference) = args["ref"].as_str() else {
            return Ok(String::new());
        };
        self.nav
            .elements
            .borrow()
            .lines()
            .find_map(|line| {
                let (id, label) = line.strip_prefix('[')?.split_once("] ")?;
                (id == reference).then(|| label.to_owned())
            })
            .ok_or_else(|| anyhow!("Stale element. Take another snapshot."))
    }

    fn permits(&self, site: &Option<String>) -> bool {
        site.is_some() && self.site.borrow().as_ref() == site.as_ref()
    }

    pub(super) fn revoke(&self) {
        self.site.take();
        self.nav.revoke();
        self.download.borrow_mut().take();
    }

    pub(super) fn start_download(&self, url: &str, destination: &mut PathBuf) -> bool {
        let mut slot = self.download.borrow_mut();
        if let Some(request) = slot.as_mut()
            && !request.done.is_closed()
            && request.url == url
            && let Some(path) = request.path.take()
            && path.is_absolute()
            && !path.exists()
        {
            *destination = path;
            return true;
        }
        false
    }

    pub(super) fn finish_download(&self, url: &str, success: bool) {
        let mut slot = self.download.borrow_mut();
        if slot
            .as_ref()
            .is_some_and(|d| d.path.is_none() && d.url == url)
            && let Some(request) = slot.take()
        {
            let _ = request.done.send(success);
        }
    }
}

impl Browser {
    pub fn continuous(&self) -> bool {
        self.state.site.borrow().is_some()
    }

    pub fn controlling(&self) -> bool {
        !self.paused && (self.running.is_some() || self.continuous())
    }

    pub fn pause(&mut self) {
        self.paused = true;
        if self.running.is_some()
            && self.state.nav.loading()
            && let Some(view) = &self.view
        {
            native::stop_loading(view);
            self.state.nav.finish();
        }
        self.revoke();
    }

    fn finish_action(&mut self, cancelled: bool) {
        self.running.take();
        if cancelled {
            self.revoke();
        }
    }

    fn interrupt(&self) {
        if let Some(token) = &self.running {
            token.cancel();
        }
    }

    pub fn revoke(&self) {
        self.interrupt();
        if let Some(view) = &self.view
            && !self.state.nav.loading()
        {
            let _ = view.evaluate_script(
                "window.__ovenBrowser?.({action:'clear_cursor'},'',location.href)",
            );
        }
        for tab in std::iter::once(&self.current).chain(&self.others) {
            tab.state.revoke();
        }
    }

    pub fn numbers(&self) -> Vec<u32> {
        let mut all = self.others.iter().map(|t| t.number).collect::<Vec<_>>();
        all.push(self.number);
        all.sort_unstable();
        all
    }

    pub fn tab_label(&self, number: u32) -> Option<String> {
        let tab = std::iter::once(&self.current)
            .chain(&self.others)
            .find(|t| t.number == number)?;
        let url = Url::parse(&tab.location).ok()?;
        Some(url[url::Position::BeforeHost..url::Position::AfterPort].to_owned())
    }

    pub fn new_tab(&mut self, cx: &mut Context<Desktop>) -> Result<()> {
        ensure!(
            self.others.len() + 1 < MAX_TABS,
            "Close a browser tab first"
        );
        self.current.hide();
        let next = Tab::new(self.next, cx);
        self.next += 1;
        self.others.push(std::mem::replace(&mut self.current, next));
        self.reveal_tab();
        Ok(())
    }

    fn reveal_tab(&self) {
        // The tab strip is sorted by number, while others follows switching order.
        let index = self
            .others
            .iter()
            .filter(|tab| tab.number < self.number)
            .count();
        self.tabs_scroll.scroll_to_item(index);
    }

    pub fn switch(&mut self, number: u32) -> Result<()> {
        if self.number == number {
            return Ok(());
        }
        let other = self
            .others
            .iter_mut()
            .find(|t| t.number == number)
            .ok_or_else(|| anyhow!("Unknown tab"))?;
        self.current.hide();
        std::mem::swap(other, &mut self.current);
        self.reveal_tab();
        Ok(())
    }

    pub fn close(&mut self, number: u32, cx: &mut Context<Desktop>) -> Result<()> {
        if self.number == number {
            self.current.hide();
            self.current = self.others.pop().unwrap_or_else(|| {
                self.next += 1;
                Tab::new(self.next - 1, cx)
            });
        } else {
            let index = self
                .others
                .iter()
                .position(|t| t.number == number)
                .ok_or_else(|| anyhow!("Unknown tab"))?;
            self.others.remove(index);
        }
        self.reveal_tab();
        Ok(())
    }

    fn approval_target(&self, action: &Action, url: &str) -> Result<String> {
        Ok(match action {
            Action::Navigate { url } | Action::NewTab { url } => {
                address(url).ok_or_else(|| anyhow!("Invalid address"))?
            }
            Action::Tabs | Action::SwitchTab { .. } | Action::CloseTab { .. } => {
                self.describe_tabs()
            }
            _ => {
                ensure!(
                    !self.state.nav.loading(),
                    "Page is loading. Wait for navigation to finish"
                );
                let parsed =
                    Url::parse(url).map_err(|_| anyhow!("Navigate to an HTTP page first"))?;
                ensure!(allowed(&parsed), "Unsupported page");
                // Include the exact route in the local approval prompt.
                url.to_owned()
            }
        })
    }

    fn describe_tabs(&self) -> String {
        std::iter::once(&self.current)
            .chain(&self.others)
            .map(|tab| {
                let origin = Url::parse(&tab.location)
                    .map(|u| u.origin().ascii_serialization())
                    .unwrap_or_default();
                format!(
                    "{} {} {}",
                    tab.number,
                    if tab.number == self.number {
                        "active"
                    } else {
                        ""
                    },
                    origin
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Desktop {
    pub(in crate::desktop) fn interrupt_browser(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.browser_unobscured() {
            return false;
        }
        let Some(session) = self.active_session_mut() else {
            return false;
        };
        if !session.dock.browser.controlling() {
            return false;
        }
        session.dock.browser.pause();
        cx.notify();
        true
    }

    pub(in crate::desktop) fn listen_browser(
        &self,
        id: LocalSessionId,
        connection: BrowserConnection,
        cx: &mut Context<Self>,
    ) {
        let BrowserConnection {
            enabled,
            requests: mut rx,
        } = connection;
        enabled.send_replace(cx.global::<General>().browser_use);
        let settings = cx.observe_global::<General>(move |_, cx| {
            let active = cx.global::<General>().browser_use;
            enabled.send_if_modified(|v| std::mem::replace(v, active) != active);
        });
        let window = self.window;
        let source = self.sessions[&id].tx.downgrade();
        cx.spawn(async move |desktop, cx| {
            let _settings = settings;
            let Ok(mut window_cx) = window.update(cx, |_, w, cx| w.to_async(cx)) else {
                return;
            };
            while let Some(BrowserRequest { action, mut reply }) = rx.recv().await {
                if reply.is_closed() {
                    continue;
                }
                let started = desktop.update_in(&mut window_cx, |s, w, cx| {
                    let session = s
                        .sessions
                        .get(&id)
                        .ok_or_else(|| anyhow!("Session closed"))?;
                    ensure!(
                        !session.access_changed && session.owns_worker(&source),
                        "Session closed"
                    );
                    s.start_browser_action(id, &action, w, cx)
                });
                let token = match started {
                    Ok(Ok(token)) => token,
                    Ok(Err(err)) => {
                        let _ = reply.send(Err(err.to_string()));
                        continue;
                    }
                    Err(_) => break,
                };
                let result = tokio::select! {
                    biased;
                    _=reply.closed()=>None,
                    _=token.cancelled()=>Some(Err(anyhow!("User took control of the browser"))),
                    result=run(&desktop,id,action,&mut window_cx)=>Some(result),
                };
                let _ = desktop.update(cx, |s, cx| {
                    let session = s.sessions.get_mut(&id).filter(|s| s.owns_worker(&source))?;
                    session.dock.browser.finish_action(result.is_none());
                    cx.notify();
                    Some(())
                });
                if let Some(result) = result {
                    let _ = reply.send(result.map_err(|err| err.to_string()));
                }
            }
        })
        .detach();
    }

    fn start_browser_action(
        &mut self,
        id: LocalSessionId,
        action: &Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<CancellationToken> {
        ensure!(
            self.active == Some(id) && self.showing_workspace(),
            "Session is not visible"
        );
        let prefs = cx.global::<General>();
        ensure!(prefs.browser_use, "Browser control is disabled in settings");
        let permitted = match action {
            Action::Screenshot => prefs.browser_screenshots,
            Action::Upload { .. } | Action::Download { .. } => prefs.browser_files,
            Action::Console | Action::Network => prefs.browser_diagnostics,
            _ => true,
        };
        ensure!(permitted, "Browser operation disabled in settings");
        let session = &self.sessions[&id];
        ensure!(
            !session.frame.levels.session.read_only && !session.dock.browser.paused,
            "Browser control is paused or read-only"
        );
        ensure!(
            session.dock.browser.running.is_none(),
            "Browser already busy"
        );
        if !self.browser_unobscured() {
            ensure!(self.can_show_browser(), "Browser is obscured");
            self.select_tool(Some(Tool::Browser), w, cx);
            ensure!(self.browser_unobscured(), "Browser is obscured");
        }
        let token = CancellationToken::new();
        self.sessions.get_mut(&id).unwrap().dock.browser.running = Some(token.clone());
        cx.notify();
        Ok::<_, anyhow::Error>(token)
    }

    fn controlled(&mut self, id: LocalSessionId) -> Result<&mut Browser> {
        ensure!(
            self.active == Some(id) && self.browser_unobscured(),
            "Browser hidden"
        );
        let session = self
            .sessions
            .get_mut(&id)
            .ok_or_else(|| anyhow!("Session closed"))?;
        let browser = &mut session.dock.browser;
        ensure!(
            !session.frame.levels.session.read_only
                && !browser.paused
                && browser.running.as_ref().is_some_and(|t| !t.is_cancelled()),
            "Browser control ended"
        );
        Ok(browser)
    }
}

struct Authorization {
    state: Rc<PageState>,
    revision: u64,
    url: String,
    grant_read: bool,
    grant_site: Option<String>,
}

fn reads_page(action: &Action) -> bool {
    matches!(
        action,
        Action::Snapshot
            | Action::Wait { .. }
            | Action::Style { .. }
            | Action::Network
            | Action::Console
    )
}

fn permission_labels(action: &Action, diagnostics: bool) -> (Key, Key) {
    if reads_page(action) {
        let title = if diagnostics {
            Key::BrowserReadDiagnostics
        } else {
            Key::BrowserRead
        };
        (title, Key::BrowserAllowRead)
    } else if matches!(action, Action::Screenshot) {
        (Key::BrowserCapture, Key::BrowserSendCapture)
    } else {
        (Key::BrowserConfirm, Key::Approve)
    }
}

async fn authorize(
    desktop: &WeakEntity<Desktop>,
    id: LocalSessionId,
    action: &Action,
    args: &Value,
    cx: &mut AsyncWindowContext,
) -> Result<Authorization> {
    let read = reads_page(action);
    let (state, view, url, detail) = desktop.update_in(cx, |s, _, _| {
        let browser = s.controlled(id)?;
        let state = browser.state.clone();
        if let Some(view) = &browser.view {
            state.nav.recover_load(view);
        }
        let url = browser
            .view
            .as_deref()
            .map(native::current_url)
            .transpose()?
            .unwrap_or_default();
        let detail = browser.approval_target(action, &url)?;
        state.check_site(&url);
        Ok::<_, anyhow::Error>((state, browser.view.clone(), url, detail))
    })??;
    // A SPA can leave the approved route and return before the next call.
    // Check its generation before reusing grants and again inside each action.
    if !matches!(
        action,
        Action::Navigate { .. }
            | Action::NewTab { .. }
            | Action::Reload
            | Action::Tabs
            | Action::SwitchTab { .. }
            | Action::CloseTab { .. }
    ) {
        let page = Page {
            view: view.as_deref().ok_or_else(|| anyhow!("Navigate first"))?,
            state: &state,
            url: &url,
            revision: state.nav.revision.get(),
        };
        state.nav.sync_route(page.route().await?);
    }
    let (revision, approval, site) = desktop.update_in(cx, |s, w, cx| {
        let lang = s.lang;
        ensure!(
            Rc::ptr_eq(&state, &s.controlled(id)?.state),
            "Active tab changed"
        );
        let site = site_for(action, &detail);
        let authorized = state.permits(&site) || (read && state.nav.can_read(&url));
        let target = state.describe_element(args)?;
        let approval = if authorized {
            None
        } else {
            ensure!(!w.has_active_prompt(), "Another dialog is open");
            let (title, allow) =
                permission_labels(action, cx.global::<General>().browser_diagnostics);
            let mut buttons = vec![
                PromptButton::cancel(lang.get(Key::CancelDelete)),
                PromptButton::new(lang.get(allow)),
            ];
            let mut detail = format!("{detail}\n{args}\n{target}");
            if let Some(origin) = &site {
                buttons.push(PromptButton::new(lang.get(Key::BrowserAllowSite)));
                detail = format!("{origin}\n{}\n\n{detail}", lang.get(Key::BrowserSiteHint));
            }
            Some(w.prompt(
                PromptLevel::Warning,
                lang.get(title),
                Some(&detail),
                &buttons,
                cx,
            ))
        };
        Ok::<_, anyhow::Error>((state.nav.revision.get(), approval, site))
    })??;
    let grant_site = match approval {
        None => None,
        Some(answer) => match answer.await? {
            1 => None,
            2 if site.is_some() => site.clone(),
            _ => {
                state.revoke();
                bail!("User declined browser action");
            }
        },
    };
    Ok(Authorization {
        grant_read: read && grant_site.is_none() && !state.permits(&site),
        state,
        revision,
        url,
        grant_site,
    })
}

async fn run(
    desktop: &WeakEntity<Desktop>,
    id: LocalSessionId,
    action: Action,
    cx: &mut AsyncWindowContext,
) -> Result<BrowserOutput> {
    let args = serde_json::to_value(&action)?;
    let Authorization {
        state,
        revision,
        url,
        grant_read,
        grant_site,
    } = authorize(desktop, id, &action, &args, cx).await?;
    let (view, state, navigation) = desktop.update_in(cx, |s, w, cx| {
        let browser = s.controlled(id)?;
        ensure!(
            Rc::ptr_eq(&state, &browser.state)
                && revision == state.nav.revision.get()
                && browser
                    .view
                    .as_deref()
                    .map(native::current_url)
                    .transpose()?
                    .unwrap_or_default()
                    == url,
            "Page changed during authorization"
        );
        if grant_read {
            state.nav.grant_read(&url);
        }
        if let Some(origin) = grant_site {
            state.site.replace(Some(origin));
        }
        let mut navigation = false;
        match &action {
            Action::Navigate { url } | Action::NewTab { url } => {
                let target = address(url).ok_or_else(|| anyhow!("Invalid address"))?;
                if matches!(action, Action::NewTab { .. }) {
                    browser.new_tab(cx)?;
                }
                browser
                    .address
                    .update(cx, |field, cx| field.set(target.clone(), cx));
                browser.error = None;
                browser.state.check_site(&target);
                browser
                    .load(id, &target, w, cx)
                    .inspect_err(|_| browser.state.revoke())?;
                navigation = true;
            }
            Action::Reload => {
                let view = browser.view.as_ref().ok_or_else(|| anyhow!("No page"))?;
                state.nav.begin();
                view.reload().inspect_err(|_| state.nav.finish())?;
                navigation = true;
            }
            Action::SwitchTab { tab } => browser.switch(*tab)?,
            Action::CloseTab { tab } => browser.close(*tab, cx)?,
            _ => {}
        }
        cx.notify();
        Ok::<_, anyhow::Error>((browser.view.clone(), browser.state.clone(), navigation))
    })??;
    if matches!(
        action,
        Action::Tabs | Action::SwitchTab { .. } | Action::CloseTab { .. }
    ) {
        return desktop.update_in(cx, |s, _, _| {
            Ok(BrowserOutput::Text(s.controlled(id)?.describe_tabs()))
        })?;
    }
    let view = view.ok_or_else(|| anyhow!("Navigate first"))?;
    if navigation {
        return wait_for_page(&state, &view, cx)
            .await
            .inspect_err(|_| state.revoke());
    }
    let page = Page {
        view: &view,
        state: &state,
        url: &url,
        revision,
    };
    page.perform(action, args, desktop, id, cx).await
}

async fn wait_for_page(
    state: &PageState,
    view: &WebView,
    cx: &mut AsyncWindowContext,
) -> Result<BrowserOutput> {
    loop {
        if !state.nav.loading() {
            let url = Url::parse(&native::current_url(view)?)?;
            state.check_site(url.as_str());
            ensure!(allowed(&url), "Navigation did not reach an HTTP page");
            return Ok(BrowserOutput::Text(format!(
                "Loaded {}{}",
                url.origin().ascii_serialization(),
                url.path()
            )));
        }
        if state.nav.recover_load(view) {
            // Only cancel a navigation initiated by this approved tool call.
            native::stop_loading(view);
            bail!("Navigation failed or timed out");
        }
        cx.background_executor().timer(POLL).await;
    }
}

struct Page<'a> {
    view: &'a WebView,
    state: &'a PageState,
    url: &'a str,
    revision: u64,
}

impl Page<'_> {
    fn check(&self) -> Result<()> {
        ensure!(
            !self.state.nav.loading()
                && self.state.nav.revision.get() == self.revision
                && native::current_url(self.view)? == self.url,
            "Page changed. Take a new snapshot"
        );
        Ok(())
    }

    async fn route(&self) -> Result<u64> {
        let route = self
            .evaluate(&json!({"action":"route"}))
            .await?
            .ok_or_else(|| anyhow!("Missing page route"))?;
        self.check()?;
        Ok(route.parse()?)
    }

    async fn evaluate(&self, args: &Value) -> Result<Option<String>> {
        self.check()?;
        let prefix = uuid::Uuid::new_v4().simple().to_string();
        let script = format!(
            "window.__ovenBrowser({},\"e{}\",{},{})",
            args,
            &prefix[..12],
            serde_json::to_string(self.url)?,
            self.state.nav.route.get()
        );
        let (tx, rx) = oneshot::channel();
        let tx = Mutex::new(Some(tx));
        self.view
            .evaluate_script_with_callback(&script, move |value| {
                if let Some(tx) = tx.lock().unwrap().take() {
                    let _ = tx.send(value);
                }
            })?;
        let raw = rx.await?;
        ensure!(raw.len() <= 128 * 1024, "Page result too large");
        let result: Value =
            serde_json::from_str(&raw).map_err(|_| anyhow!("Page unavailable or navigating"))?;
        if let Some(error) = result["error"].as_str() {
            bail!("{error}")
        }
        ensure!(result.get("value").is_some(), "No response from page");
        Ok(result["value"].as_str().map(str::to_owned))
    }

    async fn perform(
        &self,
        action: Action,
        args: Value,
        desktop: &WeakEntity<Desktop>,
        id: LocalSessionId,
        cx: &mut AsyncWindowContext,
    ) -> Result<BrowserOutput> {
        // Keep the movement cancellable. The real action re-checks the document
        // and resolves the element again after the pointer arrives.
        if matches!(
            action,
            Action::Click { .. }
                | Action::Select { .. }
                | Action::Fill { .. }
                | Action::Pointer { .. }
                | Action::Upload { .. }
                | Action::Style { .. }
        ) {
            let reduced = desktop.read_with(cx, |_, cx| cx.reduce_motion())?;
            let aim = json!({"action":"aim","ref":args["ref"],"x":args["x"],"y":args["y"],"reduced":reduced});
            if self.evaluate(&aim).await?.as_deref() == Some("moving") {
                cx.background_executor()
                    .timer(Duration::from_millis(225))
                    .await;
            }
        }
        match action {
            Action::Screenshot => {
                self.evaluate(&json!({"action":"clear_cursor"})).await?;
                self.check()?;
                let png = native::screenshot(self.view).await?;
                ensure!(
                    self.route().await? == self.state.nav.route.get(),
                    "Page changed during capture"
                );
                return Ok(BrowserOutput::Png(png));
            }
            Action::Download { r#ref } => {
                let href = self
                    .evaluate(&json!({"action":"download_url","ref":r#ref}))
                    .await?
                    .ok_or_else(|| anyhow!("Missing link"))?;
                ensure!(allowed(&Url::parse(&href)?), "Invalid download URL");
                let picker = desktop.update_in(cx, |s, _, cx| {
                    s.controlled(id)?;
                    Ok::<_, anyhow::Error>(
                        cx.prompt_for_new_path(&s.sessions[&id].root, Some("download")),
                    )
                })??;
                let path = picker.await??.ok_or_else(|| anyhow!("Save cancelled"))?;
                ensure!(
                    path.is_absolute() && !path.try_exists()?,
                    "Choose a new file"
                );
                let (done, rx) = oneshot::channel();
                self.state.download.replace(Some(Download {
                    url: href.clone(),
                    path: Some(path),
                    done,
                }));
                self.evaluate(&json!({"action":"download","url":href,"ref":r#ref}))
                    .await?;
                ensure!(rx.await?, "Download failed");
                return Ok(BrowserOutput::Text("Download completed".into()));
            }
            _ => {}
        }
        for _ in 0..100 {
            if let Some(value) = self.evaluate(&args).await? {
                if matches!(
                    action,
                    Action::Click { .. }
                        | Action::Back
                        | Action::Forward
                        | Action::Fill { .. }
                        | Action::Select { .. }
                ) {
                    return Ok(BrowserOutput::Text(value));
                }
                self.check()?;
                let result = match &action {
                    Action::Snapshot => {
                        self.state.nav.elements.replace(
                            value
                                .lines()
                                .filter(|line| line.starts_with("[e"))
                                .collect::<Vec<_>>()
                                .join("\n"),
                        );
                        value
                    }
                    Action::Pointer { x, y } => {
                        native::pointer(self.view, (*x).into(), (*y).into()).await?;
                        "Pointer click dispatched".to_owned()
                    }
                    Action::Press { key } => {
                        native::press(self.view, key).await?;
                        "Key dispatched".to_owned()
                    }
                    Action::Upload { .. } => {
                        #[derive(serde::Deserialize)]
                        struct Point {
                            x: f64,
                            y: f64,
                        }
                        let point: Point = serde_json::from_str(&value)?;
                        native::pointer(self.view, point.x, point.y).await?;
                        "File picker requested. User must choose the file.".to_owned()
                    }
                    _ => value,
                };
                return Ok(BrowserOutput::Text(result));
            }
            ensure!(
                matches!(action, Action::Wait { .. }),
                "Missing action result"
            );
            cx.background_executor().timer(POLL).await;
        }
        bail!("Timed out waiting for text")
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Download, Key, PageState, permission_labels, site_for};
    use tokio::sync::oneshot;

    #[test]
    fn approval_buttons_describe_the_granted_scope() {
        assert_eq!(
            permission_labels(&Action::Snapshot, false),
            (Key::BrowserRead, Key::BrowserAllowRead)
        );
        assert_eq!(
            permission_labels(&Action::Snapshot, true),
            (Key::BrowserReadDiagnostics, Key::BrowserAllowRead)
        );
        assert_eq!(
            permission_labels(&Action::Screenshot, true),
            (Key::BrowserCapture, Key::BrowserSendCapture)
        );
        assert_eq!(
            permission_labels(&Action::Reload, true),
            (Key::BrowserConfirm, Key::Approve)
        );
    }

    #[test]
    fn revoked_references_require_a_new_snapshot_even_after_resuming() {
        let state = PageState::default();
        let args = serde_json::json!({"ref":"e123456789abc-1"});
        state
            .nav
            .elements
            .replace("[e123456789abc-1] button Run".into());
        assert_eq!(state.describe_element(&args).unwrap(), "button Run");
        state.revoke();
        state.nav.grant_read("https://example.org/");
        assert!(state.describe_element(&args).is_err());
    }

    #[test]
    fn continuous_access_requires_an_explicit_grant_and_the_same_origin() {
        let state = PageState::default();
        let url = "https://example.org/app";
        let grant = site_for(&Action::Snapshot, url);
        assert!(!state.permits(&grant));
        state.site.replace(grant);
        state.check_site("https://example.org/next#route");
        assert!(state.permits(&site_for(&Action::Click { r#ref: "e1".into() }, url)));
        for action in [
            Action::Screenshot,
            Action::Network,
            Action::Console,
            Action::Tabs,
            Action::Pointer { x: 0, y: 0 },
            Action::Press {
                key: "Enter".into(),
            },
            Action::Upload { r#ref: "e1".into() },
            Action::Download { r#ref: "e1".into() },
        ] {
            assert!(!state.permits(&site_for(&action, url)));
        }
        for other in [
            "https://example.org:8443/",
            "http://example.org/",
            "https://other.example.org/",
        ] {
            state.site.replace(site_for(&Action::Snapshot, url));
            assert!(!state.permits(&site_for(&Action::Navigate { url: other.into() }, other)));
            state.check_site(other);
            state.check_site(url);
            assert!(!state.permits(&site_for(&Action::Snapshot, url)));
        }
        state.site.replace(site_for(&Action::Snapshot, url));
        state.revoke();
        assert!(!state.permits(&site_for(&Action::Snapshot, url)));
    }
    #[test]
    fn download_permission_binds_url_destination_and_lifetime() {
        let state = PageState::default();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("saved");
        let mut destination = dir.path().join("unapproved");
        let url = "https://example.org/file";
        let (done, mut result) = oneshot::channel();
        state.download.replace(Some(Download {
            url: url.into(),
            path: Some(path.clone()),
            done,
        }));
        assert!(!state.start_download("https://example.org/other", &mut destination));
        assert!(state.start_download(url, &mut destination));
        assert_eq!(destination, path);
        assert!(!state.start_download(url, &mut destination));
        state.finish_download(url, true);
        assert_eq!(result.try_recv(), Ok(true));
        let (done, rx) = oneshot::channel();
        drop(rx);
        state.download.replace(Some(Download {
            url: url.into(),
            path: Some(path),
            done,
        }));
        assert!(!state.start_download(url, &mut destination));
    }
}
