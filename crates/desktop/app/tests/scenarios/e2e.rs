use super::{Scenario, common, isolated};
use crate::{model::BlockKind, ui::input::Field};
use anyhow::{Result, ensure};
use fixture::{Model, Script};
use gpui::{TestAppContext, px};
use std::fs;

#[path = "../../../../../tests/e2e/fixture.rs"]
mod fixture;

macro_rules! scenario {
    ($name:ident, $script:expr, $steps:expr) => {
        #[gpui::test]
        fn $name(cx: &mut TestAppContext) {
            isolated(
                cx,
                module_path!(),
                async |test| prepare(test, $script).await,
                |run| drive(run, $steps),
            );
        }
    };
}

include!("../../../../../tests/e2e/cases.rs");

async fn prepare(test: &str, script: Script) -> Result<()> {
    let home = common::test_home(".first-chat-test")?;
    let project = home.path().join("project");
    fs::create_dir(&project)?;
    fs::write(project.join("README.md"), "# Project")?;
    let model = Model::start(home.path(), script).await?;
    let mut cmd = common::window(test, home.path(), &project)?;
    common::launch(&mut cmd, home.path(), false).await?;
    model.verify(home.path())
}

struct Composer<'a> {
    run: &'a mut Scenario,
    replies: usize,
}

fn drive(run: &mut Scenario, steps: impl FnOnce(&mut Composer) -> Result<()>) -> Result<()> {
    run.app
        .update(|_, cx| crate::desktop::commands::install(cx));
    run.step("focus the composer", |desktop, w, cx| {
        let session = desktop.sessions.get(&desktop.active?)?;
        let draft = session.composer.draft.read(cx);
        (session.idle() && draft.focus.is_focused(w) && draft.bounds().size.width > px(0.))
            .then_some(())
    })?;
    steps(&mut Composer { run, replies: 0 })
}

impl Composer<'_> {
    fn press(&mut self, keys: &str) {
        self.run.app.simulate_keystrokes(keys);
    }

    fn input(&mut self, text: &str) -> Result<()> {
        self.run.app.simulate_input(text);
        self.expect_before_caret(text)
    }

    fn newline(&mut self) -> Result<()> {
        self.press("shift-enter");
        self.expect_before_caret("\n")
    }

    fn inspect<T>(&mut self, check: impl Fn(&Field) -> Result<T>) -> Result<T> {
        self.run.step("inspect draft", |desktop, _, cx| {
            let session = desktop.sessions.get(&desktop.active?)?;
            Some(check(session.composer.draft.read(cx)))
        })?
    }

    fn expect_before_caret(&mut self, text: &str) -> Result<()> {
        self.inspect(|draft| {
            ensure!(
                draft
                    .caret()
                    .is_some_and(|i| draft.text[..i].ends_with(text)),
                "expected {text:?} before caret, got {:?} at {:?}",
                draft.text,
                draft.selection()
            );
            Ok(())
        })
    }

    fn expect_selection(&mut self, expected: &str) -> Result<()> {
        self.inspect(|draft| {
            let selected = &draft.text[draft.selection()];
            ensure!(
                selected == expected,
                "expected selection {expected:?}, got {selected:?}"
            );
            Ok(())
        })
    }

    fn expect_draft(&mut self, expected: &str) -> Result<()> {
        self.inspect(|draft| {
            ensure!(
                draft.text == expected,
                "expected draft {expected:?}, got {:?}",
                draft.text
            );
            Ok(())
        })
    }

    fn send(&mut self) -> Result<()> {
        self.press("enter");
        self.expect_draft("")
    }

    fn send_expect_busy(&mut self) -> Result<()> {
        // A fast 503 can restore the draft before the next frame.
        self.press("enter");
        self.run.step("service busy", |desktop, _, _| {
            let session = desktop.sessions.get(&desktop.active?)?;
            let error = session.error()?;
            assert_eq!(
                error.render(desktop.lang),
                desktop.lang.get(crate::i18n::Key::ServiceBusy)
            );
            session.idle().then_some(())
        })
    }

    fn retry(&mut self, text: &str) -> Result<()> {
        self.expect_draft(text)?;
        self.send()
    }

    fn expect_compacted(&mut self, summary: &str) -> Result<()> {
        self.run.step("automatic compaction", |desktop, _, _| {
            let session = desktop.sessions.get(&desktop.active?)?;
            if !session.idle() {
                return None;
            }
            let archive = session.frame.levels.session.archive.as_ref()?;
            assert_eq!(archive.segments, 1);
            // The transcript may already include the preceding read-only page.
            let row = session.frame.history.blocks.last()?;
            assert!(
                row.summary && row.body.contains(summary),
                "expected summary, got {:?}",
                row.body
            );
            Some(())
        })?;
        self.replies = 0;
        Ok(())
    }

    fn expect_reply(&mut self, expected: &str) -> Result<()> {
        self.replies += 1;
        self.run
            .step(&format!("wait for reply {expected:?}"), |desktop, _, _| {
                let session = desktop.sessions.get(&desktop.active?)?;
                assert!(
                    session.error().is_none(),
                    "reply failed: {:?}",
                    session.error()
                );
                let rows = &session.frame.history.blocks;
                if !session.idle() || rows.len() < 2 * self.replies {
                    return None;
                }
                let last = rows.last()?;
                assert_eq!(last.kind, BlockKind::Assistant);
                assert_eq!(last.body, expected);
                session
                    .list
                    .bounds_for_item(session.list.item_count().checked_sub(1)?)?;
                Some(())
            })
    }
}

#[cfg(debug_assertions)]
const PARAGRAPH: &str = "# 一级标题\n>引用内容\n\n正常文本";

#[cfg(debug_assertions)]
scenario!(
    markdown_expanded,
    &[Chat(PARAGRAPH, "Paragraph received")],
    |ui| {
        ui.click("expand-composer")?;
        ui.input("# 一级标题")?;
        ui.press("enter");
        ui.input(">引用内容")?;
        ui.press("enter");
        ui.expect_draft("# 一级标题\n>引用内容\n>")?;
        ui.press("enter");
        ui.expect_draft("# 一级标题\n>引用内容\n")?;
        ui.newline()?;
        ui.input("正常文本")?;
        ui.expect_draft(PARAGRAPH)?;
        let h1 = ui.bounds("draft-0-Heading(H1)")?;
        let quote = ui.bounds("draft-1-Quote")?;
        let body = ui.bounds("draft-2-Paragraph")?;
        ensure!(
            h1.bottom() <= quote.top() && quote.bottom() <= body.top(),
            "overlapping Markdown blocks"
        );
        ensure!(
            h1.size.height > quote.size.height,
            "heading lost its larger type"
        );
        ui.click("send")?;
        ui.expect_draft("")?;
        ui.expect_reply("Paragraph received")
    }
);

#[cfg(debug_assertions)]
impl Composer<'_> {
    fn bounds(&mut self, selector: &'static str) -> Result<gpui::Bounds<gpui::Pixels>> {
        self.run
            .app
            .debug_bounds(selector)
            .ok_or_else(|| anyhow::anyhow!("missing {selector}"))
    }

    fn click(&mut self, selector: &'static str) -> Result<()> {
        let bounds = self.bounds(selector)?;
        self.run
            .app
            .simulate_click(bounds.center(), Default::default());
        Ok(())
    }

    fn expect_popup_after_resize(&mut self, selector: &'static str) -> Result<()> {
        use crate::{desktop::commands::ThemeChoice, runtime::preferences::Appearance};

        for appearance in [Appearance::Light, Appearance::Dark] {
            self.run.app.dispatch_action(ThemeChoice(appearance));
            for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
                self.run.app.simulate_resize(size);
                self.expect_popup(selector, false)?;
            }
        }
        Ok(())
    }

    fn expect_popup(&mut self, selector: &'static str, above: bool) -> Result<()> {
        let (field, caret) = self.run.step("layout visible caret", |desktop, _, cx| {
            let draft = desktop
                .sessions
                .get(&desktop.active?)?
                .composer
                .draft
                .read(cx);
            let field = draft.bounds();
            let caret = draft.caret_bounds()?;
            (field.size.height > px(200.) && field.contains(&caret.center()))
                .then_some((field, caret))
        })?;
        let menu = self.bounds(selector)?;
        let gap = if above {
            caret.top() - menu.bottom()
        } else {
            menu.top() - caret.bottom()
        };
        ensure!(
            (px(0.)..=px(10.)).contains(&gap)
                && menu.is_contained_within(&field)
                && menu.size.height > px(20.)
                && menu.left() <= caret.left() + px(1.)
                && menu.right() >= caret.left() - px(1.),
            "{selector} misplaced: {menu:?}, caret {caret:?}, field {field:?}"
        );
        Ok(())
    }
}

const BOLD: &str = "一二**三四**五六";

scenario!(bold_suffix, &[Chat(BOLD, "Formatting received")], |ui| {
    ui.input("一二三四")?;
    ui.press("shift-left shift-left");
    ui.expect_selection("三四")?;
    ui.press("secondary-b");
    ui.expect_draft("一二**三四**")?;
    ui.expect_selection("三四")?;

    ui.press("right");
    ui.input("五六")?;
    ui.expect_draft("一二**三四五六**")?;
    ui.press("shift-left shift-left");
    ui.expect_selection("五六")?;
    ui.press("secondary-b");
    ui.expect_draft(BOLD)?;
    ui.expect_selection("五六")?;

    ui.press("secondary-z");
    ui.expect_draft("一二**三四五六**")?;
    ui.press("secondary-shift-z");
    ui.expect_draft(BOLD)?;
    ui.send()?;
    ui.expect_reply("Formatting received")
});

const SPLIT: &str = "**甲乙**丙丁**戊己**";
const JOINED: &str = "**甲乙丙丁戊己**";

scenario!(bold_middle, &[Chat(JOINED, "Selection received")], |ui| {
    ui.input("甲乙丙丁戊己")?;
    ui.press("shift-home secondary-b");
    ui.expect_draft(JOINED)?;
    ui.press("right left left shift-left shift-left");
    ui.expect_selection("丙丁")?;
    ui.press("secondary-b");
    ui.expect_draft(SPLIT)?;
    ui.expect_selection("丙丁")?;
    ui.press("secondary-b");
    ui.expect_draft(JOINED)?;
    ui.expect_selection("丙丁")?;

    ui.press("home shift-right shift-right secondary-b");
    ui.expect_draft("甲乙**丙丁戊己**")?;
    ui.expect_selection("甲乙")?;
    ui.press("secondary-b");
    ui.expect_draft(JOINED)?;
    ui.press("end shift-left shift-left secondary-b");
    ui.expect_draft("**甲乙丙丁**戊己")?;
    ui.expect_selection("戊己")?;
    ui.press("secondary-b");
    ui.expect_draft(JOINED)?;
    ui.send()?;
    ui.expect_reply("Selection received")
});

#[cfg(debug_assertions)]
scenario!(suggestions, &[Chat("Finished", "Confirmed")], |ui| {
    ui.input("/")?;
    ensure!(
        ui.bounds("command-list")?.bottom() <= ui.bounds("composer")?.top(),
        "compact command menu must stay above the card"
    );
    ui.press("escape backspace");
    ui.click("expand-composer")?;
    ui.input("/")?;
    ui.expect_popup_after_resize("command-list")?;
    ui.input("wa")?;
    ui.click("command-0")?;
    ui.expect_draft("/watch ")?;
    ui.press("secondary-a backspace");

    ui.input("# 标题")?;
    ui.newline()?;
    ui.input("参考 @READ")?;
    ui.expect_popup_after_resize("mention-list")?;
    ui.press("escape end");
    for _ in 0..36 {
        ui.press("shift-enter");
    }
    ui.input("@READ")?;
    ui.run.step("README suggestion", |desktop, _, _| {
        let mentions = &desktop.sessions.get(&desktop.active?)?.composer.mentions;
        (mentions.matches.first()?.as_str() == "README.md").then_some(())
    })?;
    ui.expect_popup("mention-list", true)?;
    ui.press("tab");
    ui.inspect(|draft| {
        ensure!(draft.items.len() == 1, "missing file chip");
        Ok(())
    })?;
    ui.press("secondary-a backspace");
    ui.input("Finished")?;
    ui.press("secondary-enter");
    ui.expect_reply("Confirmed")
});

#[cfg(debug_assertions)]
const LONG_ANSWER: &str = "## Checklist\n\n- Plan\n- Prepare\n- Build\n- Test\n- Verify\n- Review\n- Sign\n- Upload\n- Deploy\n- Monitor\n- Audit\n- Document\n- Notify\n- Report\n- Archive\n- Close";

#[cfg(debug_assertions)]
scenario!(
    outline_preview,
    &[
        Chat("Show steps", LONG_ANSWER),
        Chat("Continue", "Checklist complete")
    ],
    |ui| {
        ui.input("Show steps")?;
        ui.send()?;
        ui.expect_reply(LONG_ANSWER)?;
        ui.input("Continue")?;
        let anchor = ui.run.step("reading position", |desktop, _, _| {
            Some(
                desktop
                    .sessions
                    .get(&desktop.active?)?
                    .list
                    .logical_scroll_top(),
            )
        })?;
        for _ in 0..12 {
            for visible in [true, false] {
                let position = if visible {
                    ui.bounds("turn-marker-0")?.center()
                } else {
                    gpui::point(px(0.), px(0.))
                };
                ui.run
                    .app
                    .simulate_mouse_move(position, None, Default::default());
                ui.run
                    .app
                    .executor()
                    .advance_clock(std::time::Duration::from_secs(1));
                ui.run
                    .step("check transcript around outline hover", |desktop, _, _| {
                        let session = desktop.sessions.get(&desktop.active?)?;
                        assert_eq!(session.list.logical_scroll_top(), anchor);
                        assert_eq!(session.list.item_count(), session.activity.len());
                        assert_eq!(session.frame.history.blocks[1].body, LONG_ANSWER);
                        Some(())
                    })?;
                ensure!(
                    ui.run.app.debug_bounds("turn-preview-body").is_some() == visible,
                    "wrong answer preview state"
                );
                ui.expect_draft("Continue")?;
            }
        }
        ui.send()?;
        ui.expect_reply("Checklist complete")
    }
);

#[cfg(debug_assertions)]
#[gpui::test]
fn side_chat_and_quotes_survive_restart(cx: &mut TestAppContext) {
    const ANSWER: &str = "same **same**\n\n中文";
    isolated(
        cx,
        module_path!(),
        async |test| {
            let home = common::test_home(".first-chat-test")?;
            let project = home.path().join("project");
            fs::create_dir(&project)?;
            for i in 0..6 {
                fs::write(project.join(format!("sample-{i}.md")), "sample")?;
            }
            let _model = Model::start(
                home.path(),
                &[
                    Chat("main", ANSWER),
                    Chat("@\"sample-0.md\" why?\n> same", "detail"),
                    Chat("> same\nmore", "ok"),
                ],
            )
            .await?;
            let mut cmd = common::window(test, home.path(), &project)?;
            common::launch(&mut cmd, home.path(), false).await?;
            let db = home.path().join(".oven");
            let parents = oven_store::chat::parents(&db)?;
            ensure!(parents.len() == 1, "missing parent {parents:?}");
            let (child, parent) = parents.iter().next().unwrap();
            let links = oven_store::chat::links(&db, parent)?;
            ensure!(links.len() == 2, "missing quote {links:?}");
            ensure!(
                links
                    .iter()
                    .any(|l| l.target == *child && l.anchor.start == 5)
            );
            ensure!(
                links
                    .iter()
                    .any(|l| l.target == *parent && l.anchor.start == 0)
            );
            common::launch(&mut cmd, home.path(), true).await
        },
        |run| {
            drive(run, |ui| {
                if super::restarted() {
                    ui.run.step("load saved tree", |d, _, cx| {
                        let key = d.sidebar.parents.values().next()?.clone();
                        let root = d.active_session()?.root.clone();
                        d.open(root, Some(key), cx);
                        Some(())
                    })?;
                    ui.run.step("restore both marks", |d, _, _| {
                        let c = d.active_session()?;
                        if !c.chat.ready() || c.chat.links.len() != 2 {
                            return None;
                        }
                        assert_eq!(d.sidebar.parents.len(), 1);
                        assert_eq!(c.reading.markers((1, 0, 0), "same same"), vec![0..4]);
                        assert_eq!(c.reading.side_markers((1, 0, 0), "same same"), vec![5..9]);
                        assert_eq!(c.reading.markers((2, 0, 0), "> same\nmore"), vec![0..6]);
                        Some(())
                    })?;
                    ui.open_yellow()?;
                    ui.run.step("reopen saved side chat", |d, _, _| {
                        let c = &d.sessions[&d.side_id().expect("saved popup")];
                        assert_eq!(c.chat.origin.as_ref()?.start, 5);
                        assert_eq!(c.frame.history.blocks.len(), 2);
                        assert!(d.active_session()?.chat.origin.is_none());
                        Some(())
                    })?;
                    ui.run
                        .app
                        .simulate_click(gpui::point(px(12.), px(450.)), Default::default());
                    ui.run
                        .step("dismiss popup and restore sidebar rows", |d, _, cx| {
                            assert!(d.side_id().is_none());
                            d.groups(cx)
                                .iter()
                                .any(|group| group.sessions.len() >= 2)
                                .then_some(())
                        })?;
                    let row = ["side-chat-row-0", "side-chat-row-1"]
                        .into_iter()
                        .find_map(|id| ui.run.app.debug_bounds(id))
                        .ok_or_else(|| anyhow::anyhow!("missing child row"))?;
                    ui.run.app.simulate_click(row.center(), Default::default());
                    ui.run.step("open saved child", |d, _, _| {
                        let c = d.active_session()?;
                        assert_eq!(c.chat.origin.as_ref()?.start, 5);
                        assert_eq!(c.frame.history.blocks.len(), 2);
                        Some(())
                    })?;
                    ui.select_word(4.)?;
                    ensure!(ui.run.app.debug_bounds("selection-side-chat").is_none());
                    ui.bounds("selection-quote")?;
                    return Ok(());
                }
                ui.input("main")?;
                ui.send()?;
                ui.expect_reply(ANSWER)?;
                ui.ask_in_popup()?;
                ui.replies = 0;
                ui.expect_reply("detail")?;
                ui.run
                    .step("only the selected excerpt is sent", |d, _, _| {
                        let c = d.active_session()?;
                        assert_eq!(
                            c.frame.history.blocks[0].body.trim(),
                            "@\"sample-0.md\" why?\n> same"
                        );
                        Some(())
                    })?;
                ui.click("parent-chat")?;
                ui.run.step("return to source", |d, _, _| {
                    let c = d.active_session()?;
                    (c.chat.origin.is_none() && c.idle() && !c.read_only()).then_some(())
                })?;
                ui.select_word(4.)?;
                ui.click("selection-quote")?;
                ui.input("more")?;
                ui.send()?;
                ui.expect_reply("ok")
            })
        },
    )
}

#[cfg(debug_assertions)]
impl Composer<'_> {
    fn open_yellow(&mut self) -> Result<()> {
        let pos = self.bounds("text-1-0-0")?.origin + gpui::point(px(48.), px(9.));
        self.run.app.simulate_click(pos, Default::default());
        Ok(())
    }

    fn check_side_source(&mut self, selector: &'static str) -> Result<()> {
        let composer = self.bounds(selector)?;
        let source = self.bounds("side-chat-source")?;
        ensure!(
            composer.contains(&source.center())
                && source.top() >= composer.top()
                && source.bottom() <= composer.bottom(),
            "source outside composer {source:?} {composer:?}"
        );
        ensure!(source.contains(&self.bounds("side-excerpt")?.center()));
        self.click("side-excerpt")?;
        self.bounds("text-preview")?;
        self.press("escape");
        ensure!(self.run.app.debug_bounds("text-preview").is_none());
        self.bounds(selector)?;
        Ok(())
    }

    fn check_side_mentions(&mut self) -> Result<()> {
        self.run
            .app
            .simulate_input("one\ntwo\nthree\nfour\nfive\n@sample");
        self.run.step("popup file matches", |d, _, _| {
            let m = &d.sessions[&d.side_id()?].composer.mentions;
            (m.matches.len() == 6).then_some(())
        })?;
        self.press("up");
        self.run
            .step("scroll to last popup suggestion", |d, _, _| {
                assert_eq!(d.sessions[&d.side_id()?].composer.mentions.selected, 5);
                Some(())
            })?;
        let popup = self.bounds("side-popup")?;
        let list = self.bounds("mention-list")?;
        let composer = self.bounds("side-composer")?;
        ensure!(
            list.top() >= popup.top()
                && list.bottom() <= popup.bottom()
                && (list.top() >= composer.bottom() || list.bottom() <= composer.top()),
            "misplaced suggestions {list:?} in {popup:?} with {composer:?}"
        );
        let last = self.bounds("mention-5")?;
        ensure!(
            list.contains(&last.center()),
            "last suggestion clipped {last:?} {list:?}"
        );
        self.press("escape");
        ensure!(self.run.app.debug_bounds("mention-list").is_none());
        self.bounds("side-popup")?;
        self.press("secondary-a backspace");
        for action in ["down tab", "enter", "click"] {
            self.run.app.simulate_input("@sample");
            let expected = self.run.step("select popup file", |d, _, _| {
                let m = &d.sessions[&d.side_id()?].composer.mentions;
                m.matches.get(usize::from(action == "down tab")).cloned()
            })?;
            if action == "click" {
                self.click("mention-0")?;
            } else {
                self.press(action);
            }
            self.run.step("attachment belongs to popup", |d, _, cx| {
                let c = &d.sessions[&d.side_id().expect("popup")];
                let draft = c.composer.draft.read(cx);
                assert_eq!(draft.items.len(), 1, "{action}");
                let crate::ui::input::inline::Item::File { path, .. } = &draft.items[0].item else {
                    panic!("expected a file after {action}");
                };
                assert_eq!(path, &c.root.join(&expected));
                let main = d.active_session()?.composer.draft.read(cx);
                assert!(main.text.is_empty() && main.items.is_empty());
                Some(())
            })?;
            self.bounds("attachment-file-0")?;
            self.press("secondary-a backspace");
        }
        Ok(())
    }

    fn ask_in_popup(&mut self) -> Result<()> {
        use crate::{desktop::commands::ThemeChoice, runtime::preferences::Appearance};
        let before = self.bounds("text-1-0-0")?;
        self.select_word(48.)?;
        self.click("selection-side-chat")?;
        let child = self.run.step("open independent draft", |d, _, _| {
            let id = d.side_id().expect("side popup");
            let c = &d.sessions[&id];
            assert_eq!(c.chat.origin.as_ref()?.start, 5);
            assert!(c.frame.history.blocks.is_empty());
            let parent = d.active_session()?;
            assert!(parent.chat.origin.is_none());
            assert_eq!(
                parent.reading.side_markers((1, 0, 0), "same same"),
                vec![5..9]
            );
            Some(id)
        })?;
        ensure!(self.bounds("text-1-0-0")? == before);
        for appearance in [Appearance::Light, Appearance::Dark] {
            self.run.app.dispatch_action(ThemeChoice(appearance));
            for size in [crate::minimum_size(), gpui::size(px(1080.), px(760.))] {
                self.run.app.simulate_resize(size);
                let field = self.run.step("layout side chat", |d, _, cx| {
                    Some(d.sessions[&child].composer.draft.read(cx).bounds())
                })?;
                let popup = self.bounds("side-popup")?;
                ensure!(
                    popup.left() >= px(0.)
                        && popup.right() <= size.width
                        && popup.top() >= px(0.)
                        && popup.bottom() <= size.height,
                    "popup outside {size:?} {popup:?}"
                );
                ensure!(
                    popup.size.width == px(420.) && popup.contains(&field.center()),
                    "misplaced field {field:?} {popup:?}"
                );
                self.check_side_source("side-composer")?;
                ensure!(self.bounds("side-chat-source")?.bottom() <= field.top());
                self.check_side_mentions()?;
                for id in ["side-composer", "side-expand", "side-close", "side-send"] {
                    ensure!(
                        popup.contains(&self.bounds(id)?.center()),
                        "misplaced {id} in {popup:?}"
                    );
                }
            }
        }
        self.run.app.simulate_input("@sample-0");
        self.run.step("file for first side question", |d, _, _| {
            let m = &d.sessions[&d.side_id()?].composer.mentions;
            (m.matches.first()? == "sample-0.md").then_some(())
        })?;
        self.press("tab");
        self.run.app.simulate_input("why?");
        self.press("escape");
        self.run.step("dismiss draft", |d, _, cx| {
            assert!(d.side_id().is_none());
            assert_eq!(d.sessions[&child].composer.draft.read(cx).items.len(), 1);
            Some(())
        })?;
        self.open_yellow()?;
        self.run.step("restore draft", |d, w, cx| {
            assert_eq!(d.side_id(), Some(child));
            let draft = d.sessions[&child].composer.draft.read(cx);
            assert_eq!(draft.text, "\u{fffc} why?");
            assert_eq!(draft.items.len(), 1);
            assert!(draft.focus.is_focused(w));
            Some(())
        })?;
        self.press("enter");
        self.press("escape");
        self.run.step("finish while hidden", |d, _, _| {
            assert!(d.side_id().is_none());
            let c = &d.sessions[&child];
            assert!(c.error().is_none(), "{:?}", c.error());
            if !c.idle() || c.frame.history.blocks.len() < 2 {
                return None;
            }
            assert_eq!(c.frame.history.blocks[1].body, "detail");
            assert_eq!(d.active_session()?.frame.history.blocks.len(), 2);
            Some(())
        })?;
        self.open_yellow()?;
        self.run.step("reopen reply", |d, _, _| {
            assert_eq!(d.side_id(), Some(child));
            let c = &d.sessions[&child];
            c.list.bounds_for_item(1)?;
            Some(())
        })?;
        self.check_side_mentions()?;
        self.select_word(4.)?;
        ensure!(self.run.app.debug_bounds("selection-side-chat").is_none());
        self.click("selection-quote")?;
        self.run.step("quote only in child", |d, _, cx| {
            assert_eq!(d.side_id(), Some(child));
            assert_eq!(d.sessions[&child].composer.draft.read(cx).items.len(), 1);
            assert!(d.active_session()?.composer.draft.read(cx).items.is_empty());
            Some(())
        })?;
        self.click("side-expand")?;
        self.run.step("expand same session", |d, _, cx| {
            assert_eq!(d.active, Some(child));
            assert!(d.side_id().is_none());
            assert_eq!(d.sessions[&child].composer.draft.read(cx).items.len(), 1);
            Some(())
        })?;
        self.check_side_source("composer")?;
        ensure!(
            self.bounds("side-chat-source")?
                .contains(&self.bounds("parent-chat")?.center())
        );
        Ok(())
    }

    fn select_word(&mut self, x: f32) -> Result<()> {
        self.select_word_in("text-1-0-0", x)
    }

    fn select_word_in(&mut self, selector: &'static str, x: f32) -> Result<()> {
        let position = self.bounds(selector)?.origin + gpui::point(px(x), px(9.));
        self.run.app.simulate_event(gpui::MouseDownEvent {
            position,
            button: gpui::MouseButton::Left,
            click_count: 2,
            ..Default::default()
        });
        self.run
            .app
            .simulate_mouse_up(position, gpui::MouseButton::Left, Default::default());
        Ok(())
    }
}

#[cfg(debug_assertions)]
scenario!(
    auto_compaction_preserves_the_quote_that_triggered_it,
    &[
        Chat("Step 1", "Done 1"),
        Chat("Step 2", "Done 2"),
        Chat("Step 3", "Done 3"),
        Chat("Step 4", "Done 4"),
        Chat("Step 5", "Done 5"),
        Chat("Step 6", "Done 6"),
        Chat("Step 7", "same"),
        AtLimit("> same\nmore", "Done 8"),
        Summarize(SUMMARY),
    ],
    |ui| {
        for step in 1..=7 {
            ui.input(&format!("Step {step}"))?;
            ui.send()?;
            if step < 7 {
                ui.expect_reply(&format!("Done {step}"))?;
            } else {
                ui.expect_reply("same")?;
            }
        }
        ui.select_word_in("text-13-0-0", 4.)?;
        ui.click("selection-quote")?;
        ui.input("more")?;
        ui.send()?;
        ui.expect_compacted(SUMMARY)?;
        let link = ui.run.step("verify link after compaction", |d, _, _| {
            d.active_session()?.chat.links.first().cloned()
        })?;
        let home = oven_app::dirs::config_home().unwrap();
        ensure!(oven_store::chat::links(&home, &link.target)?.contains(&link));
        Ok(())
    }
);
