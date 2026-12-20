use super::native;
use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};
use url::Url;
use wry::{PageLoadEvent, WebView};

const LOAD_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Default)]
pub(super) struct Navigation {
    loading_since: Cell<Option<Instant>>,
    pending_anchor: RefCell<Option<Url>>,
    read_grant: RefCell<Option<(String, u64)>>,
    pub(super) route: Cell<u64>,
    pub(super) revision: Cell<u64>,
    pub(super) elements: RefCell<String>,
}

impl Navigation {
    pub(super) fn revoke(&self) {
        self.read_grant.take();
        self.elements.borrow_mut().clear();
    }

    pub(super) fn grant_read(&self, url: &str) {
        self.read_grant
            .replace(Some((url.to_owned(), self.revision.get())));
    }

    pub(super) fn can_read(&self, url: &str) -> bool {
        // A hash or history change can skip both Wry load events.
        let permitted = self
            .read_grant
            .borrow()
            .as_ref()
            .is_some_and(|(granted, rev)| granted == url && *rev == self.revision.get());
        if !permitted && self.read_grant.borrow().is_some() {
            self.revoke();
        }
        permitted
    }

    pub(super) fn loading(&self) -> bool {
        self.loading_since.get().is_some()
    }

    fn invalidate(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
        self.revoke();
    }

    pub(super) fn sync_route(&self, route: u64) {
        if self.route.replace(route) != route {
            self.invalidate();
        }
    }

    pub(super) fn begin(&self) {
        self.pending_anchor.take();
        self.loading_since.set(Some(Instant::now()));
        self.invalidate();
    }

    pub(super) fn begin_url(&self, view: &WebView, target: &str) {
        self.begin();
        if let Ok(current) = native::current_url(view)
            && let (Ok(mut from), Ok(to)) = (Url::parse(&current), Url::parse(target))
            && from.fragment() != to.fragment()
        {
            from.set_fragment(to.fragment());
            if from == to {
                self.pending_anchor.replace(Some(to));
            }
        }
    }

    pub(super) fn finish(&self) {
        self.pending_anchor.take();
        self.loading_since.set(None);
        self.invalidate();
    }

    pub(super) fn on_load(&self, event: PageLoadEvent) {
        match event {
            // A commit or redirect must not extend the original deadline.
            PageLoadEvent::Started if self.loading() => self.invalidate(),
            PageLoadEvent::Started => self.begin(),
            PageLoadEvent::Finished => self.finish(),
        }
    }

    // Also checked before actions after a manual load or a cancelled tool.
    pub(super) fn recover_load(&self, view: &WebView) -> bool {
        let Some(started) = self.loading_since.get() else {
            return false;
        };
        let elapsed = started.elapsed();
        // A fragment-only load can complete without either Wry callback.
        let reached_anchor = self.pending_anchor.borrow().as_ref().is_some_and(|target| {
            native::current_url(view).is_ok_and(|url| url == target.as_str())
        });
        #[cfg(target_os = "macos")]
        let reached_anchor = reached_anchor && !native::is_loading(view);
        if reached_anchor {
            self.finish();
            return false;
        }
        // WKWebView may reject a provisional navigation without a Wry event.
        // Leave a short grace period for an asynchronous load to start.
        #[cfg(target_os = "macos")]
        let failed = elapsed >= Duration::from_millis(300) && !native::is_loading(view);
        #[cfg(windows)]
        let failed = false;
        self.recover_if_stalled(elapsed, failed)
    }

    fn recover_if_stalled(&self, elapsed: Duration, failed: bool) -> bool {
        if failed || elapsed >= LOAD_TIMEOUT {
            self.finish();
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_url_after_a_route_round_trip_requires_fresh_access() {
        let nav = Navigation::default();
        let url = "https://example.org/start";
        nav.grant_read(url);
        nav.elements.replace("[e1] button".into());
        nav.sync_route(0);
        assert!(nav.can_read(url));
        nav.sync_route(2);
        assert!(!nav.can_read(url));
        assert!(nav.elements.borrow().is_empty());
    }

    #[test]
    fn read_grants_require_the_same_route_and_document() {
        let nav = Navigation::default();
        let url = "https://example.org/app?q=1#public";
        for route in [
            "https://example.org/app?q=1#private",
            "https://example.org/app?q=2#public",
            "https://example.org/other?q=1#public",
        ] {
            nav.grant_read(url);
            assert!(nav.can_read(url));
            assert!(!nav.can_read(route));
            assert!(!nav.can_read(url));
        }
        nav.grant_read(url);
        nav.begin();
        nav.on_load(PageLoadEvent::Finished);
        assert!(!nav.can_read(url));
    }

    #[test]
    fn redirects_preserve_the_load_deadline_and_timeout_allows_retry() {
        let nav = Navigation::default();
        nav.begin();
        let started = nav.loading_since.get().unwrap();
        nav.on_load(PageLoadEvent::Started);
        assert_eq!(nav.loading_since.get(), Some(started));
        assert!(!nav.recover_if_stalled(Duration::from_secs(1), false));
        assert!(nav.recover_if_stalled(LOAD_TIMEOUT, false));
        assert!(!nav.loading());
        nav.begin();
        assert!(nav.loading());
        nav.on_load(PageLoadEvent::Finished);
        assert!(!nav.loading());
    }
}
