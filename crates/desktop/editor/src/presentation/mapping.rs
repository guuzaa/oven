use super::Style;
use std::ops::Range;

#[derive(Debug)]
pub(super) enum Mark {
    Open(usize),
    Close(usize),
    Bullet,
    Task(bool),
    Quote,
    Rule,
    Object(&'static str),
    Symbol(&'static str),
}

impl Mark {
    pub(super) fn symbol(&self) -> &'static str {
        match self {
            Self::Open(_) | Self::Close(_) => "",
            Self::Symbol(s) | Self::Object(s) => s,
            Self::Bullet => "•",
            Self::Task(false) => "☐",
            Self::Task(true) => "☑",
            Self::Quote => "│",
            Self::Rule => "────────",
        }
    }

    pub(super) fn style(&self) -> Option<Style> {
        match self {
            Self::Open(_) | Self::Close(_) | Self::Symbol(_) | Self::Object(_) => None,
            Self::Task(checked) => Some(Style::Task(*checked)),
            _ => Some(Style::Marker),
        }
    }
}

#[derive(Debug)]
pub(super) struct Fold {
    pub(super) range: Range<usize>,
    pub(super) visible: usize,
    pub(super) kind: Mark,
}

/// Delimiters occupy no space. A list or quote marker is one editable unit,
/// even when the projected glyph and its source have different byte lengths.
#[derive(Default, Debug)]
pub struct Mapping(pub(super) Vec<Fold>);

impl Mapping {
    pub fn visible(&self, offset: usize) -> usize {
        let n = self.0.partition_point(|f| f.range.start < offset);
        let Some(f) = self.0[..n].last() else {
            return offset;
        };
        if offset < f.range.end {
            f.visible
        } else {
            f.visible + f.kind.symbol().len() + (offset - f.range.end)
        }
    }

    pub fn source(&self, offset: usize) -> usize {
        let n = self.0.partition_point(|f| f.visible <= offset);
        let Some(f) = self.0[..n].last() else {
            return offset;
        };
        let end = f.visible + f.kind.symbol().len();
        if offset < end {
            if matches!(f.kind, Mark::Object(_)) && offset - f.visible >= end - offset {
                return f.range.end;
            }
            return f.range.start;
        }
        if f.visible == offset && matches!(f.kind, Mark::Close(_)) {
            let first = self.0.partition_point(|f| f.visible < offset);
            return self.0[first].range.start;
        }
        f.range.end + (offset - end)
    }

    fn at(&self, visible: usize) -> impl Iterator<Item = &Fold> {
        let first = self.0.partition_point(|f| f.visible < visible);
        self.0[first..]
            .iter()
            .take_while(move |f| f.visible == visible)
    }

    pub fn marker(&self, source: usize, forward: bool) -> Option<Range<usize>> {
        self.marker_at(source, forward).map(|f| f.range.clone())
    }

    pub fn prefix(&self, source: usize, forward: bool) -> Option<Range<usize>> {
        self.marker_at(source, forward)
            .filter(|f| matches!(f.kind, Mark::Bullet | Mark::Task(_) | Mark::Quote))
            .map(|f| f.range.clone())
    }

    fn marker_at(&self, source: usize, forward: bool) -> Option<&Fold> {
        let n = self
            .0
            .partition_point(|f| f.range.start < source || (forward && f.range.start == source));
        let f = self.0[..n].last()?;
        if f.kind.symbol().is_empty() || source > f.range.end || (forward && source == f.range.end)
        {
            return None;
        }
        Some(f)
    }

    /// Return the byte of the space or x inside the source checkbox.
    pub fn task_at(&self, visible: usize) -> Option<usize> {
        self.at(visible).find_map(|f| match f.kind {
            Mark::Task(_) => Some(f.range.end - 2),
            _ => None,
        })
    }

    pub fn boundary(&self, source: usize) -> Range<usize> {
        let mut range = source..source;
        for f in self.at(self.visible(source)) {
            if f.kind.symbol().is_empty() {
                range.start = range.start.min(f.range.start);
                range.end = range.end.max(f.range.end);
            }
        }
        range
    }

    /// Split between adjacent runs, outside any hidden delimiters.
    pub fn line_break(&self, source: usize) -> usize {
        let mut at = source;
        for f in self.at(self.visible(source)) {
            match f.kind {
                Mark::Open(end) if end == f.range.end => return end,
                Mark::Open(_) => return f.range.start,
                Mark::Close(_) => at = f.range.end,
                _ => break,
            }
        }
        at
    }

    pub fn deletion(&self, mut range: Range<usize>) -> Range<usize> {
        let start = self.visible(range.start);
        let end = self.visible(range.end);
        if start >= end {
            return range;
        }
        for f in self.at(start) {
            if let Mark::Open(opposite) = f.kind
                && self.visible(opposite) <= end
            {
                range.start = range.start.min(f.range.start);
            }
        }
        for f in self.at(end) {
            if let Mark::Close(opposite) = f.kind
                && self.visible(opposite) >= start
            {
                range.end = range.end.max(f.range.end);
            }
        }
        range
    }
}
