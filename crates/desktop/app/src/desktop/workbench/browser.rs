use super::*;

#[cfg(any(target_os = "macos", windows))]
mod controller;
#[cfg(target_os = "macos")]
#[path = "browser/macos.rs"]
mod native;
#[cfg(windows)]
#[path = "browser/windows.rs"]
mod native;
#[cfg(any(target_os = "macos", windows))]
mod navigation;

pub(in crate::desktop) struct Browser {
    current: Tab,
    #[cfg(any(target_os = "macos", windows))]
    pub tabs_scroll: ScrollHandle,
    #[cfg(any(target_os = "macos", windows))]
    others: Vec<Tab>,
    #[cfg(any(target_os = "macos", windows))]
    next: u32,
    #[cfg(any(target_os = "macos", windows))]
    pub paused: bool,
    #[cfg(any(target_os = "macos", windows))]
    pub running: Option<oven_app::CancellationToken>,
}

impl std::ops::Deref for Browser {
    type Target = Tab;
    fn deref(&self) -> &Tab {
        &self.current
    }
}
impl std::ops::DerefMut for Browser {
    fn deref_mut(&mut self) -> &mut Tab {
        &mut self.current
    }
}

impl Browser {
    pub(super) fn new(cx: &mut Context<Desktop>) -> Self {
        Self {
            current: Tab::new(1, cx),
            #[cfg(any(target_os = "macos", windows))]
            tabs_scroll: ScrollHandle::new(),
            #[cfg(any(target_os = "macos", windows))]
            others: Vec::new(),
            #[cfg(any(target_os = "macos", windows))]
            next: 2,
            #[cfg(any(target_os = "macos", windows))]
            paused: false,
            #[cfg(any(target_os = "macos", windows))]
            running: None,
        }
    }

    pub fn hide(&self) {
        #[cfg(any(target_os = "macos", windows))]
        if self.controlling() {
            self.revoke();
        }
        self.current.hide();
    }
}

pub(in crate::desktop) struct Tab {
    #[cfg(any(target_os = "macos", windows))]
    pub number: u32,
    #[cfg(any(target_os = "macos", windows))]
    state: std::rc::Rc<controller::PageState>,
    pub address: Entity<Field>,
    pub error: Option<Caption>,
    #[cfg(any(target_os = "macos", windows))]
    location: String,
    #[cfg(any(target_os = "macos", windows))]
    view: Option<std::rc::Rc<wry::WebView>>,
    #[cfg(any(target_os = "macos", windows))]
    visible: std::rc::Rc<std::cell::Cell<bool>>,
}

fn allowed(url: &url::Url) -> bool {
    matches!(url.scheme(), "http" | "https")
        && url.has_host()
        && url.username().is_empty()
        && url.password().is_none()
}

fn address(text: &str) -> Option<String> {
    let text = text.trim();
    let url = if text.contains("://") {
        url::Url::parse(text)
    } else {
        url::Url::parse(&format!("http://{text}"))
    }
    .ok()?;
    allowed(&url).then(|| url.into())
}

impl Tab {
    fn new(_number: u32, cx: &mut Context<Desktop>) -> Self {
        let field = Field::new(Key::WebAddress, false, cx);
        cx.observe(&field, |s, field, cx| {
            if let Some(c) = s.active_session_mut()
                && c.dock.browser.address == field
                && c.dock.browser.error.is_some()
                && address(&field.read(cx).text).is_some()
            {
                c.dock.browser.error = None;
                cx.notify();
            }
        })
        .detach();
        Self {
            address: field,
            #[cfg(any(target_os = "macos", windows))]
            number: _number,
            #[cfg(any(target_os = "macos", windows))]
            state: Default::default(),
            #[cfg(any(target_os = "macos", windows))]
            location: String::new(),
            error: None,
            #[cfg(any(target_os = "macos", windows))]
            view: None,
            #[cfg(any(target_os = "macos", windows))]
            visible: Default::default(),
        }
    }
    pub fn hide(&self) {
        #[cfg(any(target_os = "macos", windows))]
        self.state.revoke();
        #[cfg(any(target_os = "macos", windows))]
        if self.visible.replace(false)
            && let Some(view) = &self.view
        {
            let _ = view.set_visible(false);
            let _ = view.focus_parent();
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn page_loaded(&mut self, url: String, cx: &mut App) {
        let field = self.address.read(cx);
        if !field.composing() && field.text == self.location && field.text != url {
            self.address.update(cx, |f, cx| f.set(url.clone(), cx));
        }
        self.location = url;
    }

    #[cfg(any(target_os = "macos", windows))]
    fn load(
        &mut self,
        id: LocalSessionId,
        url: &str,
        w: &Window,
        cx: &mut Context<Desktop>,
    ) -> wry::Result<()> {
        self.location = self.address.read(cx).text.clone();
        if let Some(view) = &self.view {
            self.state.nav.begin_url(view, url);
            return view.load_url(url).inspect_err(|_| self.state.nav.finish());
        }
        self.state.nav.begin();
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let (escape, mut keys) = tokio::sync::mpsc::channel(1);
        let state = self.state.clone();
        let downloads = state.clone();
        let completed = state.clone();
        let view = wry::WebViewBuilder::new()
            .with_initialization_script(include_str!("browser/page.js"))
            .with_initialization_script_for_main_only(include_str!("browser/escape.js"), false)
            // The child view receives its own key events. The only supported
            // page message can withdraw control, never request or grant it.
            .with_ipc_handler(move |msg| {
                if msg.body() == "oven:escape" {
                    let _ = escape.try_send(());
                }
            })
            .with_incognito(true)
            .with_visible(false)
            .with_focused(false)
            .with_url(url)
            .with_navigation_handler(|s| url::Url::parse(&s).is_ok_and(|url| allowed(&url)))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(move |url, path| downloads.start_download(&url, path))
            .with_download_completed_handler(move |url, _, success| {
                completed.finish_download(&url, success)
            })
            .with_on_page_load_handler(move |event, url| {
                state.check_site(&url);
                state.nav.on_load(event);
                let _ = tx.try_send(url);
            })
            .build_as_child(w)
            .inspect_err(|_| self.state.nav.finish())?;
        self.view = Some(std::rc::Rc::new(view));
        let source = std::rc::Rc::downgrade(&self.state);
        cx.spawn(async move |desktop, cx| {
            while keys.recv().await.is_some() {
                let _ = desktop.update(cx, |s, cx| {
                    let tab = source.upgrade()?;
                    let current = &s.active_session()?.dock.browser.state;
                    (s.active == Some(id) && std::rc::Rc::ptr_eq(&tab, current))
                        .then(|| s.interrupt_browser(cx))
                });
            }
        })
        .detach();
        let field = self.address.downgrade();
        cx.spawn(async move |desktop, cx| {
            while let Some(url) = rx.recv().await {
                let _ = desktop.update(cx, |s, cx| {
                    let browser = &mut s.sessions.get_mut(&id)?.dock.browser;
                    let address = field.upgrade()?;
                    let tab = std::iter::once(&mut browser.current)
                        .chain(&mut browser.others)
                        .find(|tab| tab.address == address)?;
                    tab.page_loaded(url, cx);
                    cx.notify();
                    Some(())
                });
            }
        })
        .detach();
        Ok(())
    }

    pub fn preview(&self) -> Option<AnyElement> {
        #[cfg(any(target_os = "macos", windows))]
        {
            let view = self.view.clone()?;
            let visible = self.visible.clone();
            Some(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, _, _| {
                        let pos = bounds.origin;
                        let size = bounds.size;
                        let _ = view.set_bounds(wry::Rect {
                            position: wry::dpi::LogicalPosition::new(
                                f32::from(pos.x),
                                f32::from(pos.y),
                            )
                            .into(),
                            size: wry::dpi::LogicalSize::new(
                                f32::from(size.width),
                                f32::from(size.height),
                            )
                            .into(),
                        });
                        if !visible.replace(true) {
                            let _ = view.set_visible(true);
                        }
                    },
                )
                .w_full()
                .flex_1()
                .into_any_element(),
            )
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            None
        }
    }
}

impl Desktop {
    pub(in crate::desktop) fn navigate_browser(
        &mut self,
        external: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(id) = self.active else { return };
        let browser = &mut self.sessions.get_mut(&id).unwrap().dock.browser;
        #[cfg(any(target_os = "macos", windows))]
        browser.revoke();
        let field = browser.address.read(cx);
        if field.composing() {
            return;
        }
        let url = address(&field.text);
        cx.notify();
        let Some(url) = url else {
            browser.error = Some(Key::InvalidAddress.into());
            browser.address.read(cx).focus.clone().focus(w, cx);
            return;
        };
        browser.error = None;
        if external || cfg!(target_os = "linux") {
            cx.open_url(&url);
            return;
        }
        #[cfg(any(target_os = "macos", windows))]
        if let Err(e) = browser.load(id, &url, w, cx) {
            browser.error = Some(crate::i18n::error::diagnostic(
                Key::BrowserFailed,
                e.to_string(),
            ));
        }
    }
}
#[cfg(test)]
mod tests {
    use super::address;
    #[cfg(any(target_os = "macos", windows))]
    use {
        super::{Field, Key, Tab},
        gpui::TestAppContext,
    };

    #[test]
    fn preview_accepts_dev_servers_and_http_only() {
        assert_eq!(
            address("localhost:3000").as_deref(),
            Some("http://localhost:3000/")
        );
        assert!(address("https://example.org").is_some());
        for url in [
            "file:///etc/hosts",
            "javascript:alert(1)",
            "data:text/html,test",
            "https://user:pwd@host",
            "",
        ] {
            assert_eq!(address(url), None);
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    #[gpui::test]
    fn redirects_do_not_overwrite_an_address_being_edited(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let field = Field::new(Key::WebAddress, false, cx);
            let mut browser = Tab {
                number: 1,
                state: Default::default(),
                address: field.clone(),
                location: String::new(),
                error: None,
                view: None,
                visible: Default::default(),
            };
            browser.page_loaded("https://example.org/".into(), cx);
            assert_eq!(field.read(cx).text, "https://example.org/");
            field.update(cx, |f, cx| f.set("localhost:300".into(), cx));
            browser.page_loaded("https://example.org/next".into(), cx);
            assert_eq!(field.read(cx).text, "localhost:300");
        });
    }
}
