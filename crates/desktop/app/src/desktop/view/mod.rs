mod hover;
mod hover_toggle;
use hover_toggle::{HoverMenu, HoverToggle, ToggleIcon, branch_arrow, menu_arrow};
mod composer;
pub(super) use composer::mode_info;
mod preview;
pub(super) use preview::TextPreview;
mod glass;
mod header;
pub(super) mod layout;
mod loading;
mod markdown;
mod message_actions;
mod notifications;
pub(super) use notifications::inline_error;
mod onboarding;
mod preferences;
mod regions;
pub(super) mod session_view;
pub(super) use regions::Regions;
mod schedules;
mod side_chat;
mod sidebar;
mod skills;
mod subagents;
pub(in crate::desktop) mod transcript;
mod usage;
mod workbench;

use super::commands::bindings;
use super::*;
use crate::model::{Block, BlockKind};
use crate::ui::{self, Icon, Scrollable, Theme, bar, column, heading};
use oven_app::AgentMode;
use oven_app::keybindings::Shortcut;

pub(super) const TRANSCRIPT_GAP: f32 = 16.;

fn panel_body_height(w: &Window) -> Pixels {
    let height = w.viewport_size().height;
    #[cfg(windows)]
    let height = height - px(app_menu::TITLE_HEIGHT);
    height - px(ui::HEADER)
}

fn tree_guide(
    t: Theme,
    selected: bool,
    last: bool,
    height: Option<Length>,
    end_selector: &'static str,
) -> Div {
    let line = rgb(t.ink).opacity(0.12);
    let branch = if selected {
        rgb(t.ink).opacity(0.42)
    } else {
        line
    };
    column()
        .absolute()
        .top_0()
        .bottom_0()
        .w(px(10.))
        .children(height.map(|height| {
            div()
                .h(height)
                .flex_shrink_0()
                .border_l_1()
                .border_b_1()
                .border_color(branch)
                .when(last, |b| {
                    b.rounded_bl(px(4.))
                        .debug_selector(move || end_selector.into())
                })
        }))
        .children((!last).then(|| div().flex_1().border_l_1().border_color(line)))
}

fn local_datetime(ms: u64) -> Option<chrono::DateTime<chrono::Local>> {
    // Legacy history entries use zero when the timestamp is unknown.
    if ms == 0 {
        return None;
    }
    let date = chrono::DateTime::from_timestamp_millis(ms.try_into().ok()?)?;
    Some(date.with_timezone(&chrono::Local))
}

fn local_timestamp(ms: u64, format: &str) -> Option<String> {
    Some(local_datetime(ms)?.format(format).to_string())
}

#[derive(Clone, Copy, PartialEq)]
struct TranscriptTarget {
    session: LocalSessionId,
    panel: Panel,
}

#[derive(Clone, PartialEq)]
struct TranscriptContext {
    target: TranscriptTarget,
    lang: Locale,
    theme: Theme,
}
impl Desktop {
    fn transcript_context(&self, session: LocalSessionId, panel: Panel) -> TranscriptContext {
        TranscriptContext {
            target: TranscriptTarget { session, panel },
            lang: self.lang,
            theme: self.theme,
        }
    }

    fn answer_spinner(&self) -> Stateful<Div> {
        bar()
            .id("answer-spinner")
            .aria_label(self.t(Key::Running))
            .child(loading::spinner(self.theme, 14.))
    }
}

struct TranscriptView {
    style: TranscriptContext,
    owner: WeakEntity<Desktop>,
}

impl TranscriptView {
    fn defer(
        &self,
        cx: &mut App,
        load: impl FnOnce(&mut Desktop, LocalSessionId, &mut Context<Desktop>) + 'static,
    ) {
        let owner = self.owner.clone();
        let target = self.style.target;
        cx.defer(move |cx| {
            let _ = owner.update(cx, |app, cx| {
                if target.current(app).is_some() {
                    load(app, target.session, cx);
                }
            });
        });
    }

    fn click<F>(&self, action: F) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F>
    where
        F: Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
    {
        let view = self.owner.clone();
        move |_, w, cx| {
            let _ = view.update(cx, |app, cx| action(app, w, cx));
        }
    }

    fn attachment_click<F>(&self, action: F) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F>
    where
        F: Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
    {
        let click = self.click(action);
        move |event, w, cx| {
            click(event, w, cx);
            cx.stop_propagation();
        }
    }

    fn session_click<F>(&self, action: F) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F>
    where
        F: Fn(&mut Session, &mut Window, &mut Context<Desktop>) + 'static,
    {
        let target = self.style.target;
        self.click(move |app, w, cx| {
            if let Some(session) = target.current(app) {
                action(session, w, cx);
            }
        })
    }
}

impl TranscriptContext {
    fn bind(self, owner: WeakEntity<Desktop>) -> TranscriptView {
        TranscriptView { style: self, owner }
    }
}

impl TranscriptTarget {
    fn current(self, desktop: &mut Desktop) -> Option<&mut Session> {
        if desktop.active != Some(self.session) && desktop.side_id() != Some(self.session) {
            return None;
        }
        desktop
            .sessions
            .get_mut(&self.session)
            .filter(|c| c.shows(self.panel))
    }
}
impl Desktop {
    fn t(&self, key: Key) -> &'static str {
        self.lang.get(key)
    }

    fn button(&self, id: impl Into<ElementId>, label: Key, primary: bool) -> Stateful<Div> {
        self.theme.button(id, self.t(label), primary)
    }

    fn dialog_header(&self, icon: Icon, title: Key, subtitle: Option<Key>) -> Div {
        bar()
            .px_4()
            .h(px(ui::HEADER))
            .border_b_1()
            .border_color(rgb(self.theme.line))
            .child(icon.draw(18.))
            .child(
                div()
                    .when(subtitle.is_none(), |title| title.flex_1())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(16.))
                    .child(self.t(title)),
            )
            .children(subtitle.map(|key| self.theme.muted(self.t(key)).flex_1()))
    }

    fn icon_button(
        &self,
        id: impl Into<ElementId>,
        label: Key,
        icon: impl IntoElement,
    ) -> Stateful<Div> {
        self.theme.icon_button(id, self.t(label), icon)
    }

    fn action(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        primary: bool,
        cx: &Context<Self>,
        action: impl Fn(&mut Session, &mut App) + 'static,
    ) -> Stateful<Div> {
        self.bind_action(self.theme.button(id, label, primary), cx, action)
    }

    fn bind_action(
        &self,
        button: Stateful<Div>,
        cx: &Context<Self>,
        action: impl Fn(&mut Session, &mut App) + 'static,
    ) -> Stateful<Div> {
        let i = self.active.unwrap();
        button.on_click(cx.listener(move |s, _, w, cx| {
            if s.active != Some(i) {
                return;
            }
            let focused_dock = s.sessions[&i].dock.focus.contains_focused(w, cx);
            s.session_action(i, cx, &action);
            if focused_dock && s.sessions[&i].dock.open && s.sessions[&i].panel() == Panel::Session
            {
                s.refocus = false;
            }
            cx.notify();
        }))
    }

    fn panel_button(
        &self,
        id: &'static str,
        title: impl Into<SharedString>,
        panel: Panel,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let i = self.active.unwrap();
        self.theme
            .button(id, title, false)
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.active != Some(i) {
                    return;
                }
                s.open_panel(panel, cx);
            }))
    }

    fn utility_buttons(&self, cx: &Context<Self>) -> Div {
        let t = self.sidebar_theme();
        let settings = bindings::current(cx).primary(Shortcut::Settings);
        let usage = bindings::current(cx).primary(Shortcut::Usage);
        t.utilities(
            self.lang,
            Some((&settings, &usage)),
            self.in_settings(),
            |settings, usage| {
                (
                    settings.on_click(cx.listener(|s, _, _, cx| s.show_settings(cx))),
                    usage.on_click(cx.listener(|s, _, _, cx| s.show_usage(cx))),
                )
            },
        )
        .when_some(
            self.preferences.update.download_percent(),
            |buttons, percent| {
                let label = self.t(Key::DownloadingUpdate);
                let indicator = ui::named(bar(), "download-update")
                    .role(Role::ProgressIndicator)
                    .aria_label(label)
                    .size(px(ui::CONTROL))
                    .justify_center()
                    .tooltip(ui::hint(t, label));
                buttons.child(loading::download_progress(indicator, t, percent))
            },
        )
        .children(self.preferences.update.ready_version().map(|version| {
            t.icon_button(
                "install-update",
                format!("{} · v{version}", self.t(Key::RestartUpdate)),
                Icon::CircleArrowUp.tinted(19., t.muted),
            )
            .relative()
            .w(px(ui::CONTROL))
            .rounded_full()
            .child(
                div()
                    .debug_selector(|| "update-dot".into())
                    .absolute()
                    .top(px(5.))
                    .right(px(5.))
                    .size(px(6.))
                    .rounded_full()
                    .bg(rgb(t.update_dot())),
            )
            .on_click(cx.listener(|s, _, w, cx| s.activate_update(w, cx)))
        }))
    }

    fn control_tint(&self) -> Rgba {
        let page = rgb(self.theme.page);
        #[cfg(target_os = "macos")]
        {
            let system = objc2_app_kit::NSWorkspace::sharedWorkspace();
            if system.accessibilityDisplayShouldReduceTransparency()
                || system.accessibilityDisplayShouldIncreaseContrast()
            {
                return page;
            }
        }
        page.opacity(0.52)
    }

    fn header_layer(
        &self,
        content: impl IntoElement,
        overlay: Option<std::rc::Rc<glass::Glass>>,
    ) -> Div {
        div()
            .h(px(ui::HEADER))
            .w_full()
            .flex_shrink_0()
            .when_some(overlay, |b, glass| {
                b.absolute()
                    .top_0()
                    .left_0()
                    .block_mouse_except_scroll()
                    .bg(self.control_tint())
                    .on_children_prepainted(move |children, _, _| {
                        glass.header.set(children.first().copied());
                    })
            })
            .child(content)
    }

    fn panel_surface(&self) -> Div {
        let t = self.theme;
        column()
            .flex_1()
            .relative()
            .rounded_tl(px(ui::PANEL_RADIUS))
            .rounded_bl(px(ui::PANEL_RADIUS))
            .bg(rgb(t.page))
            .overflow_hidden()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_tl(px(ui::PANEL_RADIUS))
                    .rounded_bl(px(ui::PANEL_RADIUS))
                    .border_t_1()
                    .border_l_1()
                    .border_b_1()
                    .border_color(rgb(t.line).opacity(0.7)),
            )
    }

    fn end_selection(&mut self, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Left
            && self.active.is_some()
            && self.reading_mut().end_drag(e.position)
        {
            cx.notify();
        }
    }

    fn workspace_panels(&self, root: Div, w: &Window, cx: &Context<Self>) -> Div {
        let root = root.capture_key_down(cx.listener(Self::menu_key));
        if let Some(skills) = &self.skills {
            return root.child(self.skills_page(skills, w, cx));
        }
        let mut main = self.main_panel(w, self.active_session(), cx);
        let dock = self.dock_view(w, cx);
        if self.dock_overlay(w) {
            main = main
                .relative()
                .child(div().absolute().inset_0().occlude().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|s, _, w, cx| {
                        s.toggle_dock(w, cx);
                        cx.stop_propagation();
                    }),
                ));
        }
        root.capture_key_down(cx.listener(Self::mention_key))
            .capture_any_mouse_up(cx.listener(Self::end_selection))
            .child(main)
            .children(dock)
    }

    fn main_panel(&self, w: &Window, active: Option<&Session>, cx: &Context<Self>) -> Div {
        let mut main = self.panel_surface();
        if let Some(session) = active {
            let overlay =
                session.background_panel() == Panel::Session && !session.show_empty_session();
            let header = self.header_layer(
                self.regions.header.element(self, w, cx, div().size_full()),
                overlay.then(|| session.reading.glass.clone()),
            );
            let content = self.session_content(w, session, cx);
            main = if overlay {
                main.child(content).child(header)
            } else {
                main.child(header).child(content)
            };
        } else if !self.navigation.loading() {
            main = main.child(self.workspace_chooser(None, cx));
        }
        main.children(
            ((self.navigation.loading() && self.navigation.popup.is_none()) || self.branching)
                .then(|| self.loading_session(w, cx)),
        )
    }

    fn session_content(&self, w: &Window, session: &Session, cx: &Context<Self>) -> Div {
        let content = match session.background_panel() {
            Panel::Providers => self.providers(w, session, cx),
            Panel::Setup => self.setup(w, session, cx),
            Panel::Trace => column().flex_1().child(self.trace_panel(
                session,
                w.viewport_size().width - self.visible_sidebar(w),
                w,
                cx,
            )),
            Panel::Patch => self.patch_panel(session, cx),
            Panel::Files => column()
                .flex_1()
                .child(
                    bar()
                        .px_6()
                        .py_3()
                        .child(heading(self.t(Key::Changes)))
                        .child(div().flex_1())
                        .child(self.diff_layout(session, cx))
                        .child(self.patch_button(self.t(Key::GitDiff), cx)),
                )
                .child(self.messages(session, cx)),
            Panel::Session => {
                let composer = self.composer(w, session, cx);
                let body = if session.show_empty_session() {
                    self.empty_session(session, w, cx).into_any_element()
                } else {
                    self.messages(session, cx)
                };
                column().flex_1().child(body).child(composer)
            }
        };
        let review = matches!(session.background_panel(), Panel::Files | Panel::Trace);
        let content = content.children(
            (review
                && w.viewport_size().height >= px(700.)
                && session.idle()
                && session.pending().is_none())
            .then(|| self.composer(w, session, cx)),
        );
        if review || session.background_panel() == Panel::Session {
            return self.session_body(w, session, content, cx);
        }
        column()
            .flex_1()
            .items_center()
            .child(content.w_full().max_w(px(900.)))
    }
}

impl Desktop {
    #[cfg(windows)]
    fn title_controls(&self, w: &Window, visible: Pixels, cx: &Context<Self>) -> Div {
        let row = bar().relative().gap_0();
        let (row, menu_left) = if self.in_settings() {
            (row.pl_2(), px(8.))
        } else {
            (row.child(self.sidebar_button(w, visible, cx)), px(40.))
        };
        row.children(self.menu_buttons(menu_left, cx)).when(
            !self.title_controls_available(),
            |controls| {
                controls
                    .opacity(0.55)
                    .child(div().absolute().inset_0().occlude())
            },
        )
    }

    fn window_surface(&self, cx: &Context<Self>) -> Div {
        let t = self.theme;
        div()
            .size_full()
            .flex()
            .bg(rgb(t.surface))
            .text_color(rgb(t.ink))
            .text_size(px(14.))
            .font_weight(FontWeight::NORMAL)
            .line_height(px(21.))
            .when_some(
                cx.global::<runtime::preferences::General>()
                    .font_family
                    .clone(),
                |root, family| root.font_family(family),
            )
            .track_focus(&self.focus)
            .on_drag_move::<ExternalPaths>(|drag, w, cx| {
                // GPUI converts platform file drags to mouse moves after deciding
                // input modality. After a keystroke, drop hit testing stays disabled
                // until the first pointer move is reported as such.
                if !w.last_input_was_keyboard() {
                    return;
                }
                let event = drag.event.clone();
                w.defer(cx, move |w, cx| {
                    if w.last_input_was_keyboard() && cx.has_active_drag() {
                        w.dispatch_event(event.to_platform_input(), cx);
                    }
                });
            })
            .capture_key_down(cx.listener(Self::project_key))
            .capture_key_down(cx.listener(Self::image_key))
            .on_key_down(cx.listener(Self::key))
    }
}

impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(test)]
        let probe = self
            .render_check
            .as_mut()
            .and_then(|check| check.paint_probe(self.active.map(|id| &self.sessions[&id])));
        if w.is_window_active() {
            self.mark_active_read(cx);
        }
        self.theme = crate::ui::current_theme(w, cx);
        let t = self.theme;
        self.sync_pictures(cx);
        self.sync_report();
        if self.navigation.popup.is_some()
            && (!self.showing_workspace()
                || self
                    .active_session()
                    .is_none_or(|s| s.panel() != Panel::Session))
        {
            self.dismiss_side(None);
        }
        self.sync_side_drafts();
        for id in self.active.into_iter().chain(self.side_id()) {
            self.refresh_marks(id, cx);
            self.sessions.get_mut(&id).unwrap().sync_quotes(cx);
        }
        self.advance_panels(w, cx);
        if self.skills.is_none() {
            self.sync_workbench_focus(w, cx);
        }
        self.sync_trace(cx);
        self.restore_focus(w, cx);
        self.sync_notice_timer(cx);
        self.sync_search_target(cx);
        let visible = self.visible_sidebar(w);
        let settings = self.in_settings();
        let root = self.window_surface(cx);
        let review = self.project_review.as_deref();
        let root = if review.is_some_and(|r| !r.over_session()) {
            for session in self.sessions.values() {
                session.dock.browser.hide();
            }
            root
        } else if self.navigation.starting && self.guide.is_none() && !settings {
            root.child(self.startup_surface(cx))
        } else if let Some(guide) = &self.guide {
            root.child(self.onboarding(w, guide, cx))
        } else {
            let root = root
                .capture_key_down(cx.listener(Self::app_menu_key))
                .children((visible > px(0.)).then(|| self.sidebar_frame(w, visible, cx)));
            if settings || self.skills.is_some() {
                for session in self.sessions.values() {
                    session.dock.browser.hide();
                }
            }
            let root = if settings {
                root.debug_selector(|| "settings-page".into())
                    .child(self.settings_panel(w, cx))
            } else {
                self.workspace_panels(root, w, cx)
            };
            let root = root.children(
                (!cfg!(windows) && !settings && self.active.is_some())
                    .then(|| self.sidebar_button(w, visible, cx)),
            );
            if settings {
                root.children(self.settings_dialog(w, cx))
            } else {
                root.when(self.skills.is_none(), |root| {
                    root.children(self.resize_layer(cx))
                })
                .children(self.sidebar_drag_layer(visible, cx))
                .when(self.skills.is_none(), |root| {
                    root.children(self.dock_drag_layer(w, cx))
                })
                .children(self.sidebar.filtering.then(|| self.search_overlay(cx)))
                .when(self.skills.is_none(), |root| {
                    root.children(self.side_popup(w, cx))
                        .children(self.selection_popup(w, cx))
                })
                .children(self.popup(cx))
                .children(self.rename_editor(w, cx))
                .children(
                    self.schedules
                        .as_ref()
                        .map(|panel| self.schedule_overlay(panel, w, cx)),
                )
                .children(
                    self.usage
                        .as_ref()
                        .map(|panel| self.usage_overlay(panel, w, cx)),
                )
            }
        };
        let root = root.children(review.map(|r| self.project_dialog(r, w, cx)));
        #[cfg(target_os = "macos")]
        let root = root.children(
            self.active_session()
                .filter(|s| self.showing_workspace() && s.panel() == Panel::Session)
                .and_then(|s| s.reading.warm_glyphs(s, t)),
        );
        #[cfg(test)]
        let root = root
            .children(probe)
            .children(scenarios::observation::probe(cx));
        let root = root.when(!self.settings_dialog_open(), |root| {
            root.children(self.toast(cx))
        });
        let root = self.menu_bar(root, w, cx).children(self.app_popup(w, cx));
        let root = root.children(self.text_preview.clone().map(|q| self.text_overlay(q, cx)));
        let root = root.when_some(self.preview.as_ref(), |root, image| {
            let viewport = w.viewport_size();
            #[cfg(windows)]
            let viewport = size(viewport.width, viewport.height - px(app_menu::TITLE_HEIGHT));
            root.child(self.image_preview(image, viewport, cx))
        });
        let root = root.children(
            self.confirmation
                .as_ref()
                .map(|(key, _)| self.confirmation_toast(*key)),
        );
        #[cfg(windows)]
        let root = {
            let title = bar()
                .h(px(super::app_menu::TITLE_HEIGHT))
                .gap_0()
                .bg(rgb(t.surface))
                .text_color(rgb(t.muted))
                .text_size(px(ui::LABEL))
                .line_height(px(18.))
                .child(self.title_controls(w, visible, cx))
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .window_control_area(WindowControlArea::Drag),
                )
                .children(
                    (!w.is_fullscreen()).then(|| self.caption_buttons(w).text_color(rgb(t.ink))),
                );
            column()
                .size_full()
                .child(title)
                .child(root.relative().flex_1().min_h_0())
        };
        root
    }
}
