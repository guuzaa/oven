use super::*;

pub(in crate::desktop) struct Browser {
    pub address: Entity<Field>,
    pub error: Option<String>,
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

impl Browser {
    pub(super) fn new(cx: &mut App) -> Self {
        Self {
            address: Field::new(Key::WebAddress, false, cx),
            error: None,
            #[cfg(any(target_os = "macos", windows))]
            view: None,
            #[cfg(any(target_os = "macos", windows))]
            visible: Default::default(),
        }
    }
    pub fn hide(&self) {
        #[cfg(any(target_os = "macos", windows))]
        if self.visible.replace(false)
            && let Some(view) = &self.view
        {
            let _ = view.set_visible(false);
            let _ = view.focus_parent();
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn load(&mut self, url: &str, w: &Window, cx: &mut Context<Desktop>) -> wry::Result<()> {
        if let Some(view) = &self.view {
            return view.load_url(url);
        }
        let (tx, mut rx) = tokio::sync::mpsc::channel(8);
        let view = wry::WebViewBuilder::new()
            .with_incognito(true)
            .with_visible(false)
            .with_focused(false)
            .with_url(url)
            .with_navigation_handler(|s| url::Url::parse(&s).is_ok_and(|url| allowed(&url)))
            .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
            .with_download_started_handler(|_, _| false)
            .with_on_page_load_handler(move |_, url| {
                let _ = tx.try_send(url);
            })
            .build_as_child(w)?;
        self.view = Some(std::rc::Rc::new(view));
        let field = self.address.downgrade();
        cx.spawn(async move |_, cx| {
            while let Some(url) = rx.recv().await {
                if field.update(cx, |f, cx| f.set(url, cx)).is_err() {
                    break;
                }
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
    pub(in crate::desktop) fn navigate_browser(&mut self, _w: &mut Window, cx: &mut Context<Self>) {
        let browser = &mut self
            .chats
            .get_mut(&self.active.unwrap())
            .unwrap()
            .dock
            .browser;
        if let Some(url) = address(&browser.address.read(cx).text) {
            browser.error = None;
            #[cfg(any(target_os = "macos", windows))]
            if let Err(e) = browser.load(&url, _w, cx) {
                browser.error = Some(e.to_string())
            }
            #[cfg(not(any(target_os = "macos", windows)))]
            cx.open_url(&url);
        } else {
            browser.error = Some(self.lang.get(Key::InvalidAddress).to_owned());
        }
        cx.notify();
    }

    pub(in crate::desktop) fn external_browser(&self, cx: &mut App) {
        let browser = &self.chats[&self.active.unwrap()].dock.browser;
        if let Some(url) = address(&browser.address.read(cx).text) {
            cx.open_url(&url);
        }
    }
}
#[cfg(test)]
mod tests {
    use super::address;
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
}
