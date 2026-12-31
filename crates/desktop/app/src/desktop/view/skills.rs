mod market;

use crate::desktop::skills::{SKILL_FIELDS, SkillControl, Skills};
use crate::desktop::{Desktop, Field, Key};
use crate::ui::{self, Icon, Scrollable, bar, column, heading};
use gpui::{
    Context, Div, Entity, FontWeight, InteractiveElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};

impl Desktop {
    pub(super) fn skills_page(&self, skills: &Skills, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let (back, title) = if let Some(market) = &skills.market {
            (
                "market-back",
                format!("{} · {}", self.t(Key::SkillMarket), market.provider.name()),
            )
        } else {
            (
                "skills-back",
                self.t(if skills.form.is_some() {
                    Key::AddSkill
                } else {
                    Key::Skills
                })
                .to_owned(),
            )
        };
        let header = self
            .panel_header(w)
            .child(
                t.icon_button(back, self.t(Key::GoBack), Icon::Back.draw(18.))
                    .debug_selector(move || back.into())
                    .w(px(ui::CONTROL))
                    .flex_shrink_0()
                    .on_click(cx.listener(|s, _, _, cx| s.skills_back(cx))),
            )
            .child(self.header_space().child(heading(title).truncate()))
            .when(skills.busy, |bar| bar.child(t.muted(self.t(Key::Running))));
        let mut body = column()
            .w_full()
            .max_w(px(ui::READING_WIDTH))
            .flex_1()
            .gap_3()
            .pt_2()
            .debug_selector(|| "skills-body".into());
        if let Some(market) = &skills.market {
            body = body.child(self.market_panel(skills, market, w, cx));
        } else {
            if let Some(status) = skills.status {
                body = body.child(
                    t.muted(self.t(status))
                        .when(status != Key::MarketInstalled, |d| d.text_color(rgb(t.bad))),
                );
            }
            if let Some(form) = &skills.form {
                if !skills.busy {
                    body = body.child(self.skill_form(form, w, cx));
                }
            } else if !skills.busy {
                body = body.child(self.installed_skills(skills, w, cx));
            }
        }
        self.panel_surface()
            .debug_selector(|| "skills-page".into())
            .child(header)
            .child(column().flex_1().items_center().px_5().child(body))
    }

    fn installed_skills(&self, skills: &Skills, w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let controls = SkillControl::ALL.into_iter().map(|control| {
            let id = match control {
                SkillControl::Market => "skill-market",
                SkillControl::Create => "skill-create",
                SkillControl::Reload => "skill-reload",
            };
            let button = match control {
                SkillControl::Market => t
                    .button(id, self.t(Key::OpenSkillMarket), false)
                    .bg(rgb(t.surface))
                    .gap_1()
                    .child(Icon::Forward.draw(14.).text_color(rgb(t.muted))),
                SkillControl::Create => t
                    .button(id, self.t(Key::AddSkill), false)
                    .bg(rgb(t.surface)),
                SkillControl::Reload => t
                    .icon_button(id, self.t(Key::Reload), Icon::Refresh.draw(16.))
                    .w(px(ui::CONTROL)),
            };
            button
                .debug_selector(move || id.into())
                .border_1()
                .border_color(gpui::transparent_black())
                .when(
                    w.last_input_was_keyboard() && skills.cursor == Some(control),
                    |b| b.border_color(rgb(t.focus)),
                )
                .on_click(cx.listener(move |s, _, _, cx| s.activate_skill_control(control, cx)))
        });
        let toolbar = bar()
            .flex_wrap()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!(
                        "{} · {}",
                        self.t(Key::InstalledSkills),
                        skills.rows.len()
                    )),
            )
            .children(controls);
        let content = column()
            .flex_1()
            .gap_3()
            .child(toolbar)
            .child(t.muted(self.t(Key::SkillHint)).text_size(px(ui::LABEL)));
        if skills.rows.is_empty() {
            return content.child(t.empty_state(
                Icon::Skill.draw(26.).text_color(rgb(t.muted)),
                self.t(Key::NoInstalledSkills),
            ));
        }
        let rows = skills.rows.iter().enumerate().map(|(i, (name, path))| {
            let file = path.clone();
            let reveal = path.clone();
            bar()
                .id(("skill-row", i))
                .debug_selector(move || format!("skill-row-{i}"))
                .flex_shrink_0()
                .py_3()
                .gap_3()
                .border_b_1()
                .border_color(rgb(t.line))
                .child(Icon::Skill.draw(18.).text_color(rgb(t.muted)))
                .child(
                    column()
                        .flex_1()
                        .min_w_0()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .truncate()
                                .child(t.marquee(name.clone())),
                        )
                        .child(
                            t.muted_marquee(oven_host::display_path(path))
                                .text_size(px(ui::LABEL))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis_start(),
                        ),
                )
                .child(
                    t.button(("skill-file", i), self.t(Key::Edit), false)
                        .debug_selector(move || format!("skill-file-{i}"))
                        .on_click(move |_, _, cx| cx.open_with_system(&file)),
                )
                .child(
                    t.icon_button(
                        ("skill-folder", i),
                        self.t(Key::Reveal),
                        Icon::Folder.draw(16.),
                    )
                    .debug_selector(move || format!("skill-folder-{i}"))
                    .w(px(ui::CONTROL))
                    .on_click(move |_, _, cx| cx.reveal_path(&reveal)),
                )
        });
        content.child(
            column()
                .id("skill-list")
                .flex_1()
                .scrollable()
                .children(rows),
        )
    }

    fn skill_form(&self, form: &[Entity<Field>; 3], w: &Window, cx: &Context<Self>) -> Div {
        let t = self.theme;
        let fields = form
            .iter()
            .zip(SKILL_FIELDS)
            .map(|(field, key)| ui::labeled_field(t.muted(self.t(key)), t.field(field, w, cx)));
        column()
            .flex_1()
            .gap_3()
            .pb_4()
            .child(
                column()
                    .id("skill-form")
                    .flex_1()
                    .scrollable()
                    .child(column().gap_3().flex_shrink_0().children(fields)),
            )
            .child(
                bar()
                    .justify_end()
                    .child(
                        t.button("skill-cancel", self.t(Key::CancelDelete), false)
                            .debug_selector(|| "skill-cancel".into())
                            .on_click(cx.listener(|s, _, _, cx| s.skills_back(cx))),
                    )
                    .child(
                        t.button("skill-save", self.t(Key::NoteSave), true)
                            .debug_selector(|| "skill-save".into())
                            .on_click(cx.listener(|s, _, _, cx| s.save_skill(cx))),
                    ),
            )
    }
}
