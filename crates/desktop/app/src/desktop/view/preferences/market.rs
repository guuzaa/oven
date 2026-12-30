use crate::desktop::preferences::market::{Action, Market, Review};
use crate::desktop::{Desktop, Key};
use crate::ui::{self, Icon, Scrollable, bar, column};
use gpui::{
    Context, Div, FontWeight, InteractiveElement, ParentElement, Role, Stateful,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use oven_app::{SKILL_FILE, skill_market::Listing};

impl Desktop {
    pub(super) fn market_panel(&self, market: &Market, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let Some(ext) = &self.preferences.extension else {
            return column();
        };
        let mut panel = column()
            .flex_1()
            .py_3()
            .gap_3()
            .debug_selector(|| "market-panel".into())
            .child(
                bar()
                    .child(
                        t.icon_button("market-back", self.t(Key::GoBack), Icon::Back.draw(18.))
                            .debug_selector(|| "market-back".into())
                            .w(px(ui::CONTROL))
                            .on_click(cx.listener(|s, _, _, cx| s.market_back(cx))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!(
                                "{} · {}",
                                self.t(Key::SkillMarket),
                                market.provider.name()
                            )),
                    )
                    .when(ext.busy, |row| row.child(t.muted(self.t(Key::Running)))),
            )
            .when_some(ext.status, |panel, key| {
                panel.child(t.muted(self.t(key)).text_color(rgb(t.bad)).flex_shrink_0())
            });
        if let Some(review) = &market.review {
            let exists = ext
                .catalog
                .rows
                .iter()
                .any(|(name, _)| name == &review.item.name);
            return panel.child(self.market_review(review, exists, ext.busy, cx));
        }
        panel = panel.child(
            bar()
                .child(
                    t.field(&market.search, w, cx)
                        .debug_selector(|| "market-search".into())
                        .flex_1()
                        .min_w_0(),
                )
                .child(
                    t.button(
                        "market-submit",
                        self.t(
                            if ext.status == Some(Key::MarketNetwork) && market.page.is_none() {
                                Key::Retry
                            } else {
                                Key::TraceSearch
                            },
                        ),
                        true,
                    )
                    .debug_selector(|| "market-submit".into())
                    .on_click(cx.listener(|s, _, _, cx| s.market_action(Action::Search(1), cx))),
                ),
        );
        let Some(page) = &market.page else {
            return panel;
        };
        if page.items.is_empty() {
            return panel.child(t.empty_state(
                Icon::Search.draw(22.).text_color(rgb(t.muted)),
                self.t(Key::MarketEmpty),
            ));
        }
        let number = page.number;
        let rows = page
            .items
            .iter()
            .enumerate()
            .map(|(i, item)| self.market_row(i, item, market.cursor == Some(i), cx));
        panel
            .child(
                column()
                    .id("market-results")
                    .flex_1()
                    .gap_2()
                    .scrollable_with(&market.scroll)
                    .children(rows),
            )
            .child(
                bar()
                    .child(
                        t.muted(format!("{} · {}", self.t(Key::Skills), page.total))
                            .flex_1(),
                    )
                    .when(number > 1, |row| {
                        row.child(
                            t.button("market-prev", self.t(Key::PreviousPage), false)
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.market_action(Action::Search(number - 1), cx)
                                })),
                        )
                    })
                    .child(t.muted(format!("{number} / {}", page.pages)))
                    .when(number < page.pages, |row| {
                        row.child(
                            t.button("market-next", self.t(Key::NextPage), false)
                                .debug_selector(|| "market-next".into())
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    s.market_action(Action::Search(number + 1), cx)
                                })),
                        )
                    }),
            )
    }

    fn market_row(
        &self,
        i: usize,
        item: &Listing,
        focused: bool,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        column()
            .id(("market-skill", i))
            .debug_selector(move || format!("market-skill-{i}"))
            .role(Role::Button)
            .aria_label(format!("{} · {}", item.id, self.t(Key::NoticeDetails)))
            .aria_selected(focused)
            .cursor_pointer()
            .flex_shrink_0()
            .rounded(px(ui::RADIUS))
            .border_1()
            .border_color(rgb(t.line))
            .bg(rgb(t.page))
            .px_3()
            .py_2()
            .gap_1()
            .hover(move |d| d.bg(rgb(t.hover)).border_color(rgb(t.focus)))
            .when(focused, |d| t.focused_row(d))
            .child(
                bar()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::MEDIUM)
                            .child(t.marquee(item.title.clone())),
                    )
                    .child(t.muted(format!(
                        "{} · {}",
                        self.t(Key::MarketDownloads),
                        item.downloads
                    )))
                    .child(Icon::Forward.draw(15.).text_color(rgb(t.muted))),
            )
            .child(t.muted_marquee(item.id.clone()).truncate())
            .child(
                t.muted(item.description.clone())
                    .text_size(px(ui::LABEL))
                    .line_clamp(2),
            )
            .on_click(cx.listener(move |s, _, _, cx| s.market_action(Action::Preview(i), cx)))
    }

    fn market_review(&self, review: &Review, exists: bool, busy: bool, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let url = review.item.url.clone();
        let files = review.package.attachments();
        let body = column()
            .id("market-instructions")
            .flex_1()
            .gap_2()
            .scrollable_with(&review.scroll)
            .child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(review.item.title.clone()),
            )
            .when_some(review.item.license.as_ref(), |body, license| {
                body.child(t.muted(format!("{} · {license}", self.t(Key::MarketLicense))))
            })
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(ui::BODY))
                    .child(review.item.description.clone()),
            )
            .child(t.muted(SKILL_FILE))
            .child(
                div()
                    .flex_shrink_0()
                    .rounded(px(ui::RADIUS))
                    .p_3()
                    .bg(rgb(t.surface))
                    .text_size(px(ui::LABEL))
                    .child(review.package.document().to_owned()),
            )
            .when(files.len() > 0, |body| {
                body.child(t.muted(format!("{} · {}", self.t(Key::MarketFiles), files.len())))
                    .child(
                        t.muted(files.collect::<Vec<_>>().join("\n"))
                            .flex_shrink_0(),
                    )
            });
        column()
            .flex_1()
            .gap_3()
            .child(
                bar()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(t.marquee(review.item.id.clone())),
                    )
                    .child(
                        t.button("market-source", self.t(Key::NoteSource), false)
                            .on_click(move |_, _, cx| cx.open_url(&url)),
                    ),
            )
            .child(body)
            .child(t.muted(self.t(Key::MarketReview)).flex_shrink_0())
            .child(
                bar()
                    .flex_wrap()
                    .child(
                        t.muted_marquee(format!("~/.oven/skills/{}", review.item.name))
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .when(exists, |row| row.child(t.muted(self.t(Key::MarketExists))))
                    .when(!exists && !busy, |row| {
                        row.child(
                            t.button("market-install", self.t(Key::MarketInstall), true)
                                .debug_selector(|| "market-install".into())
                                .when(review.install_focused, |b| {
                                    b.border_2().border_color(rgb(t.focus))
                                })
                                .on_click(
                                    cx.listener(|s, _, _, cx| s.market_action(Action::Install, cx)),
                                ),
                        )
                    }),
            )
    }
}
