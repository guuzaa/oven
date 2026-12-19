use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, MouseEvent, MouseEventKind};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Scrollbar, ScrollbarOrientation, ScrollbarState, Wrap};
use unicode_width::UnicodeWidthStr;

use super::list::truncate_str;
use crate::core::theme;

/// A wrapped prompt with a fixed heading and a separate strip of choices.
#[derive(Default)]
pub(crate) struct ScrollableText {
    area: Rect,
    offset: u16,
    page: u16,
    limit: u16,
    playing: Option<Instant>,
}

impl ScrollableText {
    fn paragraph(text: &str) -> Paragraph<'_> {
        Paragraph::new(text).wrap(Wrap { trim: false })
    }

    pub fn rows(text: &str, width: u16) -> u16 {
        u16::try_from(Self::paragraph(text).line_count(width))
            .unwrap_or(u16::MAX)
            .max(1)
    }

    pub fn height(text: &str, width: u16, choices: u16) -> u16 {
        Self::rows(text, width).saturating_add(1 + choices)
    }

    pub fn page_key(&mut self, code: KeyCode) -> bool {
        match code {
            KeyCode::PageUp => self.move_by(false, self.page),
            KeyCode::PageDown => self.move_by(true, self.page),
            _ => return false,
        }
        true
    }

    fn move_by(&mut self, down: bool, count: u16) {
        self.playing = None;
        self.offset = if down {
            self.offset.saturating_add(count).min(self.limit)
        } else {
            self.offset.saturating_sub(count)
        };
    }

    pub fn mouse(&mut self, mouse: MouseEvent) -> bool {
        if !self.area.contains(Position::new(mouse.column, mouse.row)) {
            return false;
        }
        match mouse.kind {
            MouseEventKind::ScrollDown => self.move_by(true, 1),
            MouseEventKind::ScrollUp => self.move_by(false, 1),
            _ => return false,
        }
        true
    }

    pub fn toggle(&mut self) {
        if self.playing.take().is_none() && self.limit > 0 {
            if self.offset == self.limit {
                self.offset = 0;
            }
            self.playing = Some(Instant::now());
        }
    }

    pub fn pause(&mut self) {
        self.playing = None;
    }

    fn heading(&self, title: &str, total: u16, width: usize, allow_play: bool) -> Line<'static> {
        let short = title.rsplit_once(" · ").map(|(_, name)| name);
        let mut hint = String::new();
        if self.limit > 0 {
            let range = format!("{}–{}/{}", self.offset + 1, self.offset + self.page, total);
            hint = format!("{range} · PgUp/PgDn");
            if allow_play {
                let action = if self.playing.is_some() {
                    "pause"
                } else {
                    "play"
                };
                if hint.width() + action.len() + " · space ".width() <= width {
                    hint.push_str(&format!(" · space {action}"));
                }
            }
            if let Some(name) = short
                && name.width() + 3 + hint.width() > width
            {
                hint = format!("{range} · Pg↑↓");
            }
            if hint.width() > width
                || short.is_some_and(|name| name.width() + 3 + hint.width() > width)
            {
                hint = range;
            }
        }
        let mut heading = Line::default();
        let gap = if hint.is_empty() { 0 } else { 3 };
        let room = width.saturating_sub(hint.width() + gap);
        // Preserve the tool name when the full approval title won't fit.
        let label = if title.width() <= room {
            title.to_owned()
        } else if let Some(name) = short {
            truncate_str(name, room)
        } else if hint.is_empty() {
            truncate_str(title, width)
        } else {
            String::new()
        };
        if !label.is_empty() {
            heading.push_span(Span::styled(label, theme::approval()));
            if !hint.is_empty() {
                heading.push_span(Span::styled(" · ", theme::dim()));
            }
        }
        heading.push_span(Span::styled(hint, theme::dim()));
        heading
    }

    /// Return the rows reserved for the choices. Keep at least one text row
    /// even when the terminal is too short to show every choice.
    pub fn draw(
        &mut self,
        f: &mut Frame<'_>,
        area: Rect,
        title: &str,
        text: &str,
        choices: u16,
        allow_play: bool,
    ) -> Rect {
        self.area = area;
        let heading = u16::from(area.height >= 3);
        let count = choices.min(area.height.saturating_sub(heading + 1));
        self.page = area.height.saturating_sub(heading + count);
        let mut total = Self::rows(text, area.width);
        let scrollbar = total > self.page && self.page >= 2 && area.width >= 8;
        let text_width = area.width - u16::from(scrollbar);
        if scrollbar {
            total = Self::rows(text, text_width);
        }
        self.limit = total.saturating_sub(self.page);
        self.offset = self.offset.min(self.limit);
        if let Some(last) = self.playing
            && last.elapsed() >= Duration::from_millis(1500)
        {
            self.offset = self.offset.saturating_add(1).min(self.limit);
            self.playing = Some(Instant::now());
        }
        if self.offset == self.limit {
            self.pause();
        }
        if heading > 0 {
            let heading = self.heading(title, total, usize::from(area.width), allow_play);
            f.render_widget(heading, Rect { height: 1, ..area });
        }
        let body = Rect {
            y: area.y + heading,
            height: self.page,
            ..area
        };
        f.render_widget(
            Self::paragraph(text).scroll((self.offset, 0)),
            Rect {
                width: text_width,
                ..body
            },
        );
        if scrollbar {
            let mut state = ScrollbarState::new(usize::from(self.limit) + 1)
                .position(usize::from(self.offset))
                .viewport_content_length(usize::from(self.page));
            let bar = Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .track_style(theme::dim())
                .thumb_style(theme::accent());
            f.render_stateful_widget(bar, body, &mut state);
        }
        Rect {
            y: body.bottom(),
            height: count,
            ..area
        }
    }
}

/// One moving line. Offsets count terminal cells, but never split a grapheme.
#[derive(Default)]
pub(crate) struct Marquee {
    started: Option<Instant>,
    paused: Option<Instant>,
    manual: Option<usize>,
    limit: usize,
    area: Rect,
}

impl Marquee {
    pub fn hover(&mut self, mouse: MouseEvent) {
        if mouse.kind != MouseEventKind::Moved {
            return;
        }
        if self.area.contains(Position::new(mouse.column, mouse.row)) {
            self.paused.get_or_insert_with(Instant::now);
        } else if let Some(at) = self.paused.take()
            && let Some(started) = &mut self.started
        {
            *started += at.elapsed();
        }
    }

    fn offset(&self) -> usize {
        if let Some(offset) = self.manual {
            return offset;
        }
        let Some(start) = self.started else {
            return 0;
        };
        let elapsed = self
            .paused
            .unwrap_or_else(Instant::now)
            .saturating_duration_since(start);
        // Hold both ends for two seconds, advancing one cell every 160 ms.
        let cycle = 4000 + self.limit as u128 * 160;
        ((elapsed.as_millis() % cycle).saturating_sub(2000) / 160) as usize
    }

    pub fn step(&mut self, right: bool) {
        let current = self.offset().min(self.limit);
        self.manual = Some(if right {
            current.saturating_add(4).min(self.limit)
        } else {
            current.saturating_sub(4)
        });
    }

    pub fn window(&mut self, line: Line<'static>, area: Rect) -> Line<'static> {
        let width = usize::from(area.width);
        let limit = line.width().saturating_sub(width);
        if limit != self.limit || area.width != self.area.width {
            *self = Self {
                limit,
                started: Some(Instant::now()),
                ..Self::default()
            };
        }
        self.area = area;
        if limit == 0 || width == 0 {
            return line;
        }
        let mut skip = self.offset().min(limit);
        let mut visible = Line::default();
        let mut remaining = width;
        for g in line.styled_graphemes(ratatui::style::Style::default()) {
            let cells = g.symbol.width();
            if skip > 0 {
                skip = skip.saturating_sub(cells);
                continue;
            }
            if cells > remaining {
                break;
            }
            visible.push_span(Span::styled(g.symbol.to_owned(), g.style));
            remaining -= cells;
        }
        visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn mouse(kind: MouseEventKind, row: u16) -> MouseEvent {
        MouseEvent {
            kind,
            row,
            column: 1,
            modifiers: KeyModifiers::NONE,
        }
    }

    #[test]
    fn autoplay_stops_at_end_and_manual_scroll_pauses_it() {
        let mut text = ScrollableText::default();
        let mut term = Terminal::new(TestBackend::new(50, 5)).unwrap();
        let mut draw = |text: &mut ScrollableText| {
            term.draw(|f| {
                text.draw(f, f.area(), "title", "1\n2\n3\n4\n5", 1, true);
            })
            .unwrap();
        };
        draw(&mut text);
        text.toggle();
        assert!(text.playing.is_some());
        text.playing = Some(Instant::now() - Duration::from_secs(2));
        draw(&mut text);
        assert_eq!(text.offset, 1);
        assert!(!text.mouse(mouse(MouseEventKind::ScrollDown, 9)));
        assert!(text.mouse(mouse(MouseEventKind::ScrollUp, 2)));
        assert_eq!(text.offset, 0);
        assert!(text.playing.is_none());
        text.page_key(KeyCode::PageDown);
        assert_eq!(text.offset, 2);
        text.toggle();
        assert_eq!(text.offset, 0);
        for _ in 0..2 {
            text.playing = Some(Instant::now() - Duration::from_secs(2));
            draw(&mut text);
        }
        assert_eq!(text.offset, 2);
        assert!(text.playing.is_none());
    }

    #[test]
    fn marquee_holds_both_ends_pauses_on_hover_and_restarts() {
        let mut marquee = Marquee::default();
        let area = Rect::new(0, 1, 4, 1);
        let view = |m: &mut Marquee| m.window(Line::from("中文abcd"), area).to_string();
        assert_eq!(view(&mut marquee), "中文");
        let now = Instant::now();
        marquee.started = Some(now - Duration::from_millis(2320));
        marquee.hover(mouse(MouseEventKind::Moved, 1));
        assert!(marquee.paused.is_some());
        assert_eq!(view(&mut marquee), "文ab");
        marquee.hover(mouse(MouseEventKind::Moved, 2));
        assert!(marquee.paused.is_none());
        marquee.started = Some(now - Duration::from_secs(3));
        assert_eq!(view(&mut marquee), "abcd");
        marquee.started = Some(now - Duration::from_secs(5));
        assert_eq!(view(&mut marquee), "中文");
    }
}
