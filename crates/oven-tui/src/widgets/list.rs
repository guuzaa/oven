use crossterm::event::{KeyCode, KeyEvent};
use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use crate::core::theme;

pub const MAX_LIST_ROWS: usize = 6;
pub(crate) const SELECTED_MARK: &str = "▸ ";
const IDLE_MARK: &str = "  ";

/// Moves `selected` by one within `n` rows, wrapping at both ends.
pub fn cycle_selected(selected: &mut usize, n: usize, up: bool) {
    if n == 0 {
        return;
    }
    *selected = if up {
        (*selected + n - 1) % n
    } else {
        (*selected + 1) % n
    };
}

/// Handles the arrow keys every list answers; `false` for any other key, which
/// the caller keeps.
pub fn cycle_key(key: KeyEvent, selected: &mut usize, n: usize) -> bool {
    match key.code {
        KeyCode::Up => {
            cycle_selected(selected, n, true);
            true
        }
        KeyCode::Down => {
            cycle_selected(selected, n, false);
            true
        }
        _ => false,
    }
}

/// Keeps `selected` inside `len` rows, settling on the last one (or the first
/// when the list is empty).
pub fn clamp_selected(selected: &mut usize, len: usize) {
    *selected = (*selected).min(len.saturating_sub(1));
}

/// Shortens `s` with a trailing ellipsis so it never runs past `max_width`
/// columns.
pub fn truncate_str(s: &str, max_width: usize) -> String {
    if s.width() <= max_width {
        return s.to_string();
    }
    if max_width == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut width = 0;
    for glyph in Line::from(s).styled_graphemes(Style::default()) {
        let cw = glyph.symbol.width();
        if width + cw > max_width.saturating_sub(1) {
            break;
        }
        out.push_str(glyph.symbol);
        width += cw;
    }
    out.push('…');
    out
}

pub(super) fn draw_suggestions<'a>(
    f: &mut Frame<'_>,
    area: Rect,
    empty_hint: &str,
    prefix: char,
    items: impl ExactSizeIterator<Item = (&'a str, &'a str)>,
    selected: usize,
) {
    let rows = items.map(|(name, description)| (format!("{prefix}{name}"), description));
    draw_choice_list(f, area, empty_hint, rows, selected);
}

pub fn draw_choice_list<N, D, I>(
    f: &mut Frame<'_>,
    area: Rect,
    empty_hint: &str,
    items: I,
    selected: usize,
) where
    I: IntoIterator<Item = (N, D)>,
    I::IntoIter: ExactSizeIterator,
    N: Into<String>,
    D: Into<String>,
{
    if area.is_empty() {
        return;
    }
    let items = items.into_iter();
    let count = items.len();
    let height = usize::from(area.height);
    // Use the rows actually assigned by the layout, including after a resize.
    let start = selected.saturating_sub(height - 1);
    let visible: Vec<_> = items
        .skip(start)
        .take(height)
        .map(|(name, desc)| (name.into(), desc))
        .collect();
    let width = usize::from(area.width).saturating_sub(SELECTED_MARK.width());
    // A long path or model id shouldn't squeeze every other description.
    let column = visible
        .iter()
        .map(|(name, _)| name.width())
        .filter(|&len| len <= width / 2)
        .max()
        .unwrap_or_default();
    let mut lines = Vec::with_capacity(visible.len());
    for (index, (name, desc)) in visible.into_iter().enumerate() {
        let row = start + index;
        let (mark, name_style) = if row == selected {
            (SELECTED_MARK, theme::accent())
        } else {
            (IDLE_MARK, Style::default())
        };
        let mut line = Line::from(vec![
            Span::styled(mark, name_style),
            Span::styled(truncate_str(&name, width), name_style),
        ]);
        let mut free = width.saturating_sub(name.width());
        let counter = (row == selected && count > height)
            .then(|| format!(" {}/{}", row + 1, count))
            .filter(|counter| counter.len() <= free);
        if let Some(counter) = &counter {
            free -= counter.len();
        }
        if free > 2 {
            let desc = desc.into();
            let gap = 2 + column.saturating_sub(name.width());
            if !desc.is_empty() && free > gap + 1 {
                line.push_span(Span::styled(
                    format!("{:gap$}{}", "", truncate_str(&desc, free - gap)),
                    theme::dim(),
                ));
            }
        }
        if let Some(counter) = counter {
            let padding = usize::from(area.width).saturating_sub(line.width());
            line.push_span(Span::styled(format!("{counter:>padding$}"), theme::dim()));
        }
        lines.push(line);
    }
    let para = if lines.is_empty() {
        Paragraph::new(Span::styled(empty_hint, theme::dim()))
    } else {
        Paragraph::new(lines)
    };
    f.render_widget(para, area);
}

/// Rows a bounded list needs for `count` entries: at least one, at most
/// [`MAX_LIST_ROWS`].
pub fn bounded_rows(count: usize) -> u16 {
    u16::try_from(count.clamp(1, MAX_LIST_ROWS)).unwrap_or(u16::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY_HINT: &str = "nothing to choose";

    #[test]
    fn truncation_keeps_emoji_sequences_and_wide_characters_whole() {
        assert_eq!(truncate_str("中👩‍💻abc", 5), "中👩‍💻…");
        assert_eq!(truncate_str("中文", 2), "…");
        assert_eq!(truncate_str("中文", 0), "");
    }

    #[test]
    fn cycle_wraps_both_directions() {
        let mut i = 0;
        cycle_selected(&mut i, 3, false);
        assert_eq!(i, 1);
        cycle_selected(&mut i, 3, false);
        cycle_selected(&mut i, 3, false);
        assert_eq!(i, 0);
        cycle_selected(&mut i, 3, true);
        assert_eq!(i, 2);
        cycle_selected(&mut i, 0, false);
        assert_eq!(i, 2);
    }

    #[test]
    fn cycle_key_moves_only_on_arrows() {
        use crossterm::event::KeyModifiers;

        let mut i = 0;
        assert!(cycle_key(
            KeyEvent::new(KeyCode::Down, KeyModifiers::NONE),
            &mut i,
            3
        ));
        assert_eq!(i, 1);
        assert!(cycle_key(
            KeyEvent::new(KeyCode::Up, KeyModifiers::NONE),
            &mut i,
            3
        ));
        assert_eq!(i, 0);
        assert!(!cycle_key(
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            &mut i,
            3
        ));
        assert_eq!(i, 0);
    }

    #[test]
    fn clamp_selected_stays_inside_the_rows() {
        let mut i = 5;
        clamp_selected(&mut i, 3);
        assert_eq!(i, 2);
        clamp_selected(&mut i, 0);
        assert_eq!(i, 0);
    }

    #[test]
    fn empty_list_shows_the_hint() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let mut terminal = Terminal::new(TestBackend::new(24, 1)).unwrap();
        terminal
            .draw(|f| {
                draw_choice_list(f, f.area(), EMPTY_HINT, Vec::<(String, String)>::new(), 0);
            })
            .unwrap();
        let row: String = (0..24)
            .map(|x| terminal.backend().buffer()[(x, 0)].symbol().to_string())
            .collect();
        assert!(row.contains(EMPTY_HINT), "{row:?}");
    }

    #[test]
    fn selected_row_uses_marker_prefix() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;

        let backend = TestBackend::new(24, 2);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal
            .draw(|f| {
                draw_choice_list(
                    f,
                    f.area(),
                    EMPTY_HINT,
                    [("exit", "leave"), ("clear", "wipe")],
                    1,
                );
            })
            .unwrap();
        let buf = terminal.backend().buffer();
        let row0: String = (0..24).map(|x| buf[(x, 0)].symbol().to_string()).collect();
        let row1: String = (0..24).map(|x| buf[(x, 1)].symbol().to_string()).collect();
        assert!(row0.contains("  exit"), "{row0:?}");
        assert!(row1.contains("▸ clear"), "{row1:?}");
        assert!(!row0.contains("▸"), "{row0:?}");
        assert!(row0.contains("exit   leave") && row1.contains("clear  wipe"));
    }
}
