use super::{Catalog, catalog, skill_paths};
use crate::desktop::{Desktop, Field, Key, keyboard};
use gpui::{Context, Entity, Keystroke, ScrollHandle, px};
use oven_app::{
    CancellationToken,
    skill_market::{Listing, MODELSCOPE, MarketError, Package, Page, Provider},
};
use std::path::PathBuf;
use std::sync::Arc;

const MAX_QUERY: usize = 256;

pub(in crate::desktop) struct Market {
    pub provider: &'static dyn Provider,
    paths: Vec<PathBuf>,
    request: CancellationToken,
    pub search: Entity<Field>,
    pub page: Option<Page>,
    pub query: String,
    pub cursor: Option<usize>,
    pub scroll: ScrollHandle,
    pub review: Option<Review>,
}

impl Drop for Market {
    fn drop(&mut self) {
        self.request.cancel();
    }
}

pub(in crate::desktop) struct Review {
    pub item: Listing,
    pub package: Arc<Package>,
    pub scroll: ScrollHandle,
    pub install_focused: bool,
}

pub(in crate::desktop) enum Action {
    Search(u32),
    Preview(usize),
    Install,
}

enum Outcome {
    Results(String, Page),
    Reviewed(Listing, Arc<Package>),
    Installed(Catalog),
}

async fn read_market(
    token: CancellationToken,
    job: impl Future<Output = Result<Outcome, Key>>,
) -> Result<Outcome, Key> {
    token
        .run_until_cancelled(job)
        .await
        .unwrap_or(Err(Key::TaskCancelled))
}

fn error_key(error: MarketError) -> Key {
    match error {
        MarketError::Network => Key::MarketNetwork,
        MarketError::Response => Key::MarketResponse,
        MarketError::Limit => Key::MarketLimit,
        MarketError::Package => Key::MarketBadPackage,
        MarketError::Exists => Key::MarketExists,
        MarketError::Write => Key::MarketWriteFailed,
    }
}

impl Desktop {
    #[cfg(all(test, debug_assertions))]
    fn skill_market(&self) -> Option<&Market> {
        self.skills.as_ref()?.market.as_ref()
    }

    pub(super) fn open_market(&mut self, cx: &mut Context<Self>) {
        match skill_paths(self.extension_root()) {
            Ok(paths) => self.browse_market(&MODELSCOPE, paths, cx),
            Err(key) => {
                if let Some(skills) = &mut self.skills {
                    skills.status = Some(key);
                    cx.notify();
                }
            }
        }
    }

    fn browse_market(
        &mut self,
        provider: &'static dyn Provider,
        paths: Vec<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(skills) = &mut self.skills else {
            return;
        };
        if skills.market.is_some() || skills.busy || skills.form.is_some() {
            return;
        }
        let search = Field::new(Key::MarketSearch, false, cx);
        let mut previous = String::new();
        cx.observe(&search, move |s, field, cx| {
            if let Some(market) = s.skills.as_mut().and_then(|e| e.market.as_mut())
                && market.search == field
                && previous != field.read(cx).text
            {
                previous.clone_from(&field.read(cx).text);
                market.cursor = None;
                cx.notify();
            }
        })
        .detach();
        skills.market = Some(Market {
            provider,
            paths,
            request: CancellationToken::new(),
            search,
            page: None,
            query: String::new(),
            cursor: None,
            scroll: ScrollHandle::new(),
            review: None,
        });
        self.refocus = true;
        self.market_action(Action::Search(1), cx);
    }

    pub(in crate::desktop) fn market_back(&mut self, cx: &mut Context<Self>) {
        let Some(skills) = &mut self.skills else {
            return;
        };
        let Some(market) = &mut skills.market else {
            return;
        };
        if skills.busy && market.review.is_some() {
            return;
        }
        if market.review.take().is_none() {
            skills.market = None;
        }
        skills.status = None;
        skills.busy = false;
        self.refocus = true;
        cx.notify();
    }

    pub(in crate::desktop) fn market_action(&mut self, action: Action, cx: &mut Context<Self>) {
        let Some(skills) = &mut self.skills else {
            return;
        };
        let Some(market) = &mut skills.market else {
            return;
        };
        if skills.busy && !matches!(action, Action::Search(_)) {
            return;
        }
        let provider = market.provider;
        let token = CancellationToken::new();
        let job = match action {
            Action::Search(page) => {
                let field = market.search.read(cx);
                if market.review.is_some() || field.composing() {
                    return;
                }
                let query = field.text.trim().to_owned();
                let page = if query == market.query {
                    page
                } else {
                    market.page = None;
                    market.cursor = None;
                    1
                };
                let language = self.lang.into();
                self.workers.read(read_market(token.clone(), async move {
                    if query.chars().count() > MAX_QUERY {
                        return Err(Key::MarketQueryLong);
                    }
                    let results = provider
                        .search(&query, page, language)
                        .await
                        .map_err(error_key)?;
                    Ok(Outcome::Results(query, results))
                }))
            }
            Action::Preview(i) => {
                let Some(item) = market.page.as_ref().and_then(|p| p.items.get(i)).cloned() else {
                    return;
                };
                if market.review.is_some() {
                    return;
                }
                self.workers.read(read_market(token.clone(), async move {
                    let package = provider.preview(&item).await.map_err(error_key)?;
                    if package.name() != item.name {
                        return Err(Key::MarketBadPackage);
                    }
                    Ok(Outcome::Reviewed(item, Arc::new(package)))
                }))
            }
            Action::Install => {
                let Some(review) = &market.review else { return };
                if skills
                    .rows
                    .iter()
                    .any(|(name, _)| name == &review.item.name)
                {
                    return;
                }
                let package = Arc::clone(&review.package);
                let paths = market.paths.clone();
                self.workers.background(async move {
                    let home = paths
                        .first()
                        .and_then(|path| path.parent())
                        .ok_or(Key::BadConfig)?
                        .to_path_buf();
                    tokio::task::spawn_blocking(move || package.install(&home))
                        .await
                        .map_err(|_| Key::MarketWriteFailed)?
                        .map_err(error_key)?;
                    catalog(paths, None).await.map(Outcome::Installed)
                })
            }
        };
        market.request.cancel();
        market.request = token.clone();
        skills.busy = true;
        skills.status = None;
        cx.notify();
        Self::on_config(job, cx, move |s, result, _| {
            if token.is_cancelled() {
                return;
            }
            let Some(skills) = &mut s.skills else {
                return;
            };
            let Some(market) = &mut skills.market else {
                return;
            };
            skills.busy = false;
            match result {
                Ok(Outcome::Results(query, page)) => {
                    market.page = Some(page);
                    market.query = query;
                    market.cursor = None;
                    market.scroll.set_offset(Default::default());
                }
                Ok(Outcome::Reviewed(item, package)) => {
                    market.review = Some(Review {
                        item,
                        package,
                        scroll: ScrollHandle::new(),
                        install_focused: false,
                    });
                    s.refocus = true;
                }
                Ok(Outcome::Installed(catalog)) => {
                    skills.rows = catalog;
                    skills.status = Some(Key::MarketInstalled);
                    skills.market = None;
                    s.refocus = true;
                }
                Err(key) => skills.status = Some(key),
            }
        });
    }

    pub(in crate::desktop) fn market_key(&mut self, key: &Keystroke, cx: &mut Context<Self>) {
        let Some(skills) = &mut self.skills else {
            return;
        };
        let Some(market) = &mut skills.market else {
            return;
        };
        if market.search.read(cx).composing() {
            return;
        }
        let key_name = key.key.as_str();
        if key_name == "escape" {
            self.market_back(cx);
        } else if skills.busy && market.review.is_none() && key_name == "enter" {
            self.market_action(Action::Search(1), cx);
        } else if skills.busy {
            return;
        } else if let Some(review) = &mut market.review {
            match key_name {
                "tab" => review.install_focused = !review.install_focused,
                "enter" if review.install_focused => self.market_action(Action::Install, cx),
                "pageup" | "pagedown" | "up" | "down" => {
                    let scroll = &review.scroll;
                    let delta = if key_name.starts_with("page") {
                        scroll.bounds().size.height
                    } else {
                        px(40.)
                    };
                    let mut offset = scroll.offset();
                    let dy = if key_name.ends_with("up") {
                        delta
                    } else {
                        -delta
                    };
                    offset.y = (offset.y + dy).clamp(-scroll.max_offset().y, px(0.));
                    scroll.set_offset(offset);
                }
                _ => return,
            }
        } else {
            let (number, pages, count) = market
                .page
                .as_ref()
                .map_or((0, 0, 0), |p| (p.number, p.pages, p.items.len()));
            match key_name {
                "tab" | "up" | "down" => {
                    market.cursor =
                        keyboard::next_index(count, market.cursor, keyboard::backwards(key));
                    if let Some(i) = market.cursor {
                        market.scroll.scroll_to_item(i);
                    }
                }
                "pageup" if number > 1 => self.market_action(Action::Search(number - 1), cx),
                "pagedown" if number < pages => self.market_action(Action::Search(number + 1), cx),
                "enter" => {
                    let action = market.cursor.map_or(Action::Search(1), Action::Preview);
                    self.market_action(action, cx)
                }
                _ => return,
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::{MarketError, Package, Page, Provider};
    use crate::desktop::gpui_tests::fixture::Ui;
    use crate::desktop::{Key, Locale};
    use crate::runtime::preferences::{Appearance, General};
    use async_trait::async_trait;
    use gpui::{TestAppContext, px, size};
    use oven_app::{SKILL_FILE, skill_market::Listing};
    use oven_errors::Language;
    use std::fs;
    use std::io::{Cursor, Write};
    use std::path::Path;
    use std::time::{Duration, Instant};
    use zip::{ZipWriter, write::SimpleFileOptions};

    const DOCUMENT: &str = "---\ndescription: Fixture\n---\nRead the example.\n";
    struct Fixture;

    #[async_trait]
    impl Provider for Fixture {
        fn name(&self) -> &'static str {
            "Fixture"
        }

        async fn search(&self, query: &str, number: u32, _: Language) -> Result<Page, MarketError> {
            if query == "error" {
                return Err(MarketError::Network);
            }
            let items = if query == "none" {
                vec![]
            } else {
                vec![Listing {
                    id: format!("@{}/review", "long-owner".repeat(8)),
                    name: "review".into(),
                    title: "Code review".into(),
                    license: Some("MIT".into()),
                    description: "Review code examples. ".repeat(30),
                    downloads: 2000,
                    url: "https://example.org/fixture/review".into(),
                }]
            };
            Ok(Page {
                items,
                number,
                pages: 2,
                total: 2,
            })
        }

        async fn preview(&self, item: &Listing) -> Result<Package, MarketError> {
            let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
            zip.start_file(SKILL_FILE, SimpleFileOptions::default())
                .unwrap();
            zip.write_all(DOCUMENT.as_bytes()).unwrap();
            zip.start_file("ref/example.md", SimpleFileOptions::default())
                .unwrap();
            zip.write_all(b"Example").unwrap();
            Package::from_zip(
                item.name.clone(),
                item.url.clone(),
                &zip.finish().unwrap().into_inner(),
            )
        }
    }

    fn settle(ui: &mut Ui) {
        let start = Instant::now();
        let workers = ui.step(|d, _, _| d.workers.clone());
        loop {
            workers.rt.block_on(tokio::task::yield_now());
            ui.cx.run_until_parked();
            if ui.step(|d, _, _| !d.skills.as_ref().unwrap().busy) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }

    fn open(ui: &mut Ui, home: &Path) {
        ui.step(|d, _, _| d.skills = Some(Box::default()));
        ui.cx.update(|w, cx| w.simulate_next_frame(cx));
        assert!(ui.cx.debug_bounds("skill-market").is_some());
        ui.step(|d, _, cx| d.browse_market(&Fixture, vec![home.join("skills")], cx));
        settle(ui);
    }

    #[gpui::test]
    fn skill_market_browse_search_review_and_explicit_install(cx: &mut TestAppContext) {
        let home = tempfile::tempdir().unwrap();
        let mut ui = Ui::new(cx);
        open(&mut ui, home.path());
        ui.step(|d, w, cx| {
            assert!(
                d.skill_market()
                    .unwrap()
                    .search
                    .read(cx)
                    .focus
                    .is_focused(w)
            )
        });
        ui.cx.simulate_keystrokes("pagedown");
        settle(&mut ui);
        ui.step(|d, _, _| assert_eq!(d.skill_market().unwrap().page.as_ref().unwrap().number, 2));
        ui.cx.simulate_input("review");
        ui.cx.simulate_keystrokes("enter");
        settle(&mut ui);
        ui.step(|d, _, _| {
            let market = d.skill_market().unwrap();
            assert_eq!(market.query, "review");
            assert_eq!(market.page.as_ref().unwrap().number, 1);
        });
        ui.cx.simulate_keystrokes("down enter");
        settle(&mut ui);
        assert!(ui.cx.debug_bounds("market-install").is_some());
        ui.cx.simulate_keystrokes("enter");
        settle(&mut ui);
        let path = home.path().join("skills/review/SKILL.md");
        assert!(!path.exists());
        ui.cx.simulate_keystrokes("tab enter");
        settle(&mut ui);
        assert_eq!(fs::read_to_string(&path).unwrap(), DOCUMENT);
        ui.step(|d, _, _| {
            let skills = d.skills.as_ref().unwrap();
            assert!(skills.market.is_none());
            assert_eq!(skills.rows, [("review".to_owned(), path)]);
            assert_eq!(skills.status, Some(Key::MarketInstalled));
        });
    }

    #[gpui::test]
    fn skill_market_empty_failure_retry_and_back(cx: &mut TestAppContext) {
        let home = tempfile::tempdir().unwrap();
        let mut ui = Ui::new(cx);
        open(&mut ui, home.path());
        for query in ["error", "none", "review"] {
            ui.cx.simulate_keystrokes("secondary-a");
            ui.cx.simulate_input(query);
            ui.cx.simulate_keystrokes("enter");
            settle(&mut ui);
            ui.step(|d, _, _| {
                let skills = d.skills.as_ref().unwrap();
                assert_eq!(
                    skills.status,
                    (query == "error").then_some(Key::MarketNetwork)
                );
                let page = d.skill_market().unwrap().page.as_ref();
                assert_eq!(page.is_none(), query == "error");
                assert_eq!(page.is_some_and(|p| p.items.is_empty()), query == "none");
            });
        }
        let row = ui.cx.debug_bounds("market-skill-0").unwrap();
        ui.cx.simulate_click(row.center(), Default::default());
        settle(&mut ui);
        assert!(ui.cx.debug_bounds("market-install").is_some());
        ui.cx.simulate_keystrokes("escape escape");
        ui.step(|d, _, _| {
            assert!(d.skill_market().is_none());
            assert!(d.skills.is_some() && !d.in_settings());
        });
        assert!(!home.path().join("skills").exists());
    }

    #[gpui::test]
    fn skill_market_replaces_pending_reads_and_rejects_duplicate_install(cx: &mut TestAppContext) {
        let home = tempfile::tempdir().unwrap();
        let mut ui = Ui::new(cx);
        open(&mut ui, home.path());
        ui.cx.simulate_input("error");
        ui.cx.simulate_keystrokes("enter");
        let request = ui.step(|d, _, _| d.skill_market().unwrap().request.clone());
        ui.cx.simulate_keystrokes("secondary-a");
        ui.cx.simulate_input("review");
        ui.cx.simulate_keystrokes("enter");
        assert!(request.is_cancelled());
        settle(&mut ui);
        ui.step(|d, _, _| {
            assert_eq!(d.skill_market().unwrap().query, "review");
            let skills = d.skills.as_mut().unwrap();
            assert_eq!(skills.status, None);
            skills
                .rows
                .push(("review".into(), home.path().join("project/SKILL.md")));
        });
        ui.cx.simulate_keystrokes("down enter");
        settle(&mut ui);
        assert!(ui.cx.debug_bounds("market-install").is_none());
        ui.cx.simulate_keystrokes("tab enter");
        settle(&mut ui);
        assert!(!home.path().join("skills").exists());
        ui.cx.simulate_keystrokes("escape");
        ui.cx.simulate_keystrokes("enter");
        let request = ui.step(|d, _, _| d.skill_market().unwrap().request.clone());
        ui.cx.simulate_keystrokes("escape");
        assert!(request.is_cancelled());
        settle(&mut ui);
        ui.step(|d, _, _| assert!(d.skill_market().is_none()));
    }

    #[gpui::test]
    fn leaving_skills_cancels_market_reads_and_restores_the_workspace(cx: &mut TestAppContext) {
        let home = tempfile::tempdir().unwrap();
        let mut ui = Ui::new(cx);
        open(&mut ui, home.path());
        ui.cx.simulate_input("review");
        ui.cx.simulate_keystrokes("enter");
        let request = ui.step(|d, _, _| d.skill_market().unwrap().request.clone());
        ui.step(|d, _, cx| d.activate(d.active.unwrap(), cx));
        assert!(request.is_cancelled());
        ui.step(|d, w, cx| {
            assert!(d.skills.is_none() && d.showing_workspace());
            assert!(
                d.active_session()
                    .unwrap()
                    .composer
                    .draft
                    .read(cx)
                    .focus
                    .is_focused(w)
            );
        });
    }

    fn check_layout(ui: &mut Ui, selectors: &[&'static str]) {
        for appearance in [Appearance::Light, Appearance::Dark] {
            for lang in Locale::ALL {
                ui.step(|d, _, cx| {
                    d.lang = lang;
                    cx.set_global(lang);
                    cx.set_global(General {
                        appearance,
                        ..General::default()
                    });
                });
                check_sizes(ui, lang, selectors);
            }
        }
    }

    fn check_sizes(ui: &mut Ui, lang: Locale, selectors: &[&'static str]) {
        for viewport in [crate::minimum_size(), size(px(1080.), px(760.))] {
            ui.cx.simulate_resize(viewport);
            ui.cx.update(|w, cx| w.simulate_next_frame(cx));
            let body = ui.cx.debug_bounds("skills-page").unwrap();
            for &selector in selectors {
                let control = ui.cx.debug_bounds(selector).expect(selector);
                assert!(
                    control.size.width > px(0.)
                        && control.size.height > px(0.)
                        && control.is_contained_within(&body),
                    "{lang:?} {selector} {control:?} {body:?}"
                );
            }
            ui.step(|d, _, cx| {
                if let Some(form) = &d.skills.as_ref().unwrap().form {
                    assert!(
                        form.iter()
                            .all(|field| field.read(cx).bounds().is_contained_within(&body))
                    );
                }
            });
        }
    }

    #[gpui::test]
    fn skill_market_controls_fit_both_sizes_and_themes(cx: &mut TestAppContext) {
        let home = tempfile::tempdir().unwrap();
        let mut ui = Ui::new(cx);
        open(&mut ui, home.path());
        check_layout(
            &mut ui,
            &[
                "market-back",
                "market-search",
                "market-submit",
                "market-skill-0",
                "market-next",
            ],
        );
        ui.cx.simulate_keystrokes("down enter");
        settle(&mut ui);
        check_layout(&mut ui, &["market-back", "market-install"]);
    }

    #[gpui::test]
    fn skills_catalog_and_editor_fit_both_sizes_and_themes(cx: &mut TestAppContext) {
        let mut ui = Ui::new(cx);
        ui.step(|d, _, _| {
            let name = "long-skill-name".repeat(10);
            let file = Path::new("workspace/.oven/skills")
                .join(&name)
                .join(SKILL_FILE);
            d.skills = Some(Box::default());
            d.skills.as_mut().unwrap().rows.push((name, file));
        });
        check_layout(
            &mut ui,
            &[
                "skills-back",
                "skill-market",
                "skill-create",
                "skill-reload",
                "skill-row-0",
                "skill-file-0",
                "skill-folder-0",
            ],
        );
        let create = ui.cx.debug_bounds("skill-create").unwrap();
        ui.cx.simulate_click(create.center(), Default::default());
        check_layout(&mut ui, &["skills-back", "skill-cancel", "skill-save"]);
        let instructions = ui.step(|d, _, cx| {
            let form = d.skills.as_ref().unwrap().form.as_ref().unwrap();
            form[2].read(cx).bounds()
        });
        assert!(instructions.size.height >= px(112.));
        ui.cx
            .simulate_click(instructions.center(), Default::default());
        ui.cx.simulate_input("Write here");
        ui.step(|d, _, cx| {
            let form = d.skills.as_ref().unwrap().form.as_ref().unwrap();
            assert_eq!(form[2].read(cx).text, "Write here");
            assert!(form[0].read(cx).text.is_empty());
        });
        ui.cx.simulate_keystrokes("escape");
        assert!(ui.cx.debug_bounds("skill-row-0").is_some());
    }
}
