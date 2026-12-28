use std::time::{Duration, Instant};

use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Padding, Paragraph, Wrap};
use unicode_width::UnicodeWidthStr;

use crate::core::theme;

const MAX_WIDTH: u16 = 60;
const MAX_ROWS: u16 = 8;
const BASE_TTL: Duration = Duration::from_secs(3);

pub(super) struct Toast {
    text: String,
    count: usize,
    area: Rect,
    offset: u16,
    limit: u16,
    expires: Instant,
    hovered: bool,
    lifetime: Duration,
}

impl Toast {
    pub(super) fn new(text: String) -> Self {
        Self {
            text,
            count: 1,
            area: Rect::default(),
            offset: 0,
            limit: 0,
            expires: Instant::now() + BASE_TTL,
            hovered: false,
            lifetime: BASE_TTL,
        }
    }

    pub(super) fn repeat(&mut self, text: &str) -> bool {
        if text != self.text || self.expired() {
            return false;
        }
        self.count = self.count.saturating_add(1);
        self.expires = Instant::now() + self.lifetime;
        true
    }

    pub(super) fn expired(&self) -> bool {
        !self.hovered && Instant::now() >= self.expires
    }

    pub(super) fn ticking(&self) -> bool {
        !self.hovered
    }

    fn close_button(&self) -> Position {
        Position::new(self.area.right().saturating_sub(3), self.area.y)
    }

    pub(super) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        let pos = Position::new(mouse.column, mouse.row);
        let inside = self.area.contains(pos);
        if self.hovered && !inside {
            self.hovered = false;
            self.expires = Instant::now() + BASE_TTL;
        }
        if !inside {
            return false;
        }
        match mouse.kind {
            MouseEventKind::Moved => self.hovered = true,
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                self.offset = if mouse.kind == MouseEventKind::ScrollDown {
                    self.offset.saturating_add(1).min(self.limit)
                } else {
                    self.offset.saturating_sub(1)
                };
                self.expires = Instant::now() + self.lifetime;
            }
            MouseEventKind::Down(MouseButton::Left) => {
                if self.area.height < 3 || pos == self.close_button() {
                    self.hovered = false;
                    self.expires = Instant::now();
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn draw(&mut self, f: &mut Frame<'_>, area: Rect) {
        if area.width < 8 || area.height == 0 {
            self.area = Rect::default();
            self.hovered = false;
            return;
        }
        let framed = area.height >= 3;
        let border = if framed { 2 } else { 0 };
        let padding = if framed { 2 } else { 0 };
        let max_width = MAX_WIDTH.min(area.width);
        let natural = self
            .text
            .lines()
            .map(UnicodeWidthStr::width)
            .max()
            .unwrap_or(0);
        let width = u16::try_from(natural)
            .unwrap_or(u16::MAX)
            .saturating_add(border + padding)
            .max(12)
            .min(max_width);
        let paragraph = Paragraph::new(self.text.as_str()).wrap(Wrap { trim: false });
        let total =
            u16::try_from(paragraph.line_count(width - border - padding)).unwrap_or(u16::MAX);
        let rows = total.min(MAX_ROWS).min(area.height - border);
        self.limit = total - rows;
        self.offset = self.offset.min(self.limit);
        let height = rows + border;
        let rect = Rect::new(
            area.right() - width - u16::from(width < area.width),
            area.bottom() - height - u16::from(height < area.height),
            width,
            height,
        );
        if self.area != rect {
            self.hovered = false;
            self.area = rect;
            self.lifetime = oven_app::PermissionSettings::notice_duration(&self.text)
                .unwrap_or_else(|| {
                    BASE_TTL + Duration::from_secs(u64::from(total.saturating_sub(1).min(9)))
                });
            self.expires = Instant::now() + self.lifetime;
        }
        f.render_widget(Clear, rect);
        let paragraph = paragraph.scroll((self.offset, 0));
        if !framed {
            f.render_widget(paragraph.style(theme::reply()), rect);
            return;
        }
        let mut block = Block::bordered()
            .border_type(theme::border_type())
            .border_style(theme::reply())
            .padding(Padding::horizontal(1))
            .title_top(Line::from(" × ").right_aligned());
        if self.count > 1 {
            block = block.title_top(format!(" ×{} ", self.count));
        }
        if self.limit > 0 {
            let range = format!("{}–{}/{}", self.offset + 1, self.offset + rows, total);
            let hint = if range.width() + 13 <= usize::from(width) {
                format!(" scroll · {range} ")
            } else {
                format!(" {range} ")
            };
            block = block.title_bottom(Line::from(hint).right_aligned());
        }
        f.render_widget(paragraph.block(block), rect);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossterm::event::KeyModifiers;
    use ratatui::{Terminal, backend::TestBackend, buffer::Buffer};

    fn draw(toast: &mut Toast, width: u16, height: u16) -> Buffer {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|f| toast.draw(f, f.area())).unwrap();
        terminal.backend().buffer().clone()
    }

    fn mouse(kind: MouseEventKind, position: Position) -> MouseEvent {
        MouseEvent {
            kind,
            column: position.x,
            row: position.y,
            modifiers: KeyModifiers::NONE,
        }
    }

    fn text(buf: &Buffer) -> String {
        buf.content().iter().map(|cell| cell.symbol()).collect()
    }

    #[test]
    fn hover_suspends_expiry_and_leaving_restores_it() {
        let mut toast = Toast::new("Copied!".into());
        draw(&mut toast, 40, 8);
        assert_eq!(toast.lifetime, BASE_TTL);
        assert!(toast.mouse(mouse(MouseEventKind::Moved, toast.close_button())));
        toast.expires = Instant::now();
        assert!(!toast.expired());
        assert!(!toast.ticking());
        assert!(!toast.mouse(mouse(MouseEventKind::Moved, Position::new(0, 0))));
        assert!(toast.ticking());
        assert!(!toast.expired());
        toast.expires = Instant::now();
        assert!(toast.expired());
    }

    #[test]
    fn the_visible_close_button_dismisses_the_toast() {
        let mut toast = Toast::new("Copied!".into());
        let buf = draw(&mut toast, 40, 8);
        let pos = toast.close_button();
        assert_eq!(buf[(pos.x, pos.y)].symbol(), "×");
        assert!(toast.mouse(mouse(MouseEventKind::Down(MouseButton::Left), pos)));
        assert!(toast.expired());
    }

    #[test]
    fn wheel_reaches_the_tail_and_stays_inside_the_toast() {
        let mut toast = Toast::new(format!(
            "first\n{}last",
            "a long notification line\n".repeat(15)
        ));
        let top = text(&draw(&mut toast, 40, 16));
        assert!(top.contains("1–8/17"), "{top}");
        assert!(top.contains("first") && !top.contains("last"));
        assert_eq!(toast.lifetime, Duration::from_secs(12));
        assert!(!toast.mouse(mouse(MouseEventKind::ScrollDown, Position::new(0, 0))));
        assert_eq!(toast.offset, 0);
        for _ in 0..20 {
            assert!(toast.mouse(mouse(MouseEventKind::ScrollDown, toast.close_button())));
        }
        let bottom = text(&draw(&mut toast, 40, 16));
        assert!(
            bottom.contains("last") && bottom.contains("10–17/17"),
            "{bottom}"
        );
        toast.mouse(mouse(MouseEventKind::ScrollUp, toast.close_button()));
        assert_eq!(toast.offset, 8);
    }

    #[test]
    fn multiline_notifications_keep_blank_lines_and_wide_glyphs() {
        let mut toast = Toast::new("中文提示\n\nlast".into());
        let buf = draw(&mut toast, 32, 10);
        assert_eq!(toast.area.width, 12);
        assert_eq!(toast.area.height, 5);
        assert_eq!(buf[(toast.area.x + 8, toast.area.y + 1)].symbol(), "示");
        assert!(text(&buf).contains("last"));
        assert!(text(&draw(&mut toast, 16, 1)).contains("中"));
        assert_eq!(toast.area.height, 1);
    }
}
