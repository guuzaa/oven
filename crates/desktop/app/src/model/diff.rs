//! Index a complete patch or one tool attempt before paging the visible rows.
mod alignment;
pub(super) use alignment::unified_edit;
use similar::{ChangeTag, TextDiff};
use std::{cell::OnceCell, ops::Range, path::Path};
use unicode_segmentation::UnicodeSegmentation;

pub const PAGE_LINES: usize = 48;
const MAX_COMPARE_BYTES: usize = 4096;
const MAX_TOKENS: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Hunk(u32),
    Note,
    Context,
    Remove,
    Add,
}

#[derive(Debug)]
pub struct Line {
    pub kind: Kind,
    pub old: u32,
    pub new: u32,
    pair: Option<usize>,
    pub body: Range<usize>,
    language: usize,
}

impl Line {
    fn classify(&mut self, text: &str, edit: bool, in_hunk: bool, old: &mut u32, new: &mut u32) {
        self.kind = match text.as_bytes().first() {
            Some(b'-') => Kind::Remove,
            Some(b'+') => Kind::Add,
            Some(b' ') if in_hunk || edit => Kind::Context,
            _ => return,
        };
        // Tool summaries have a separator after the sign. Git preserves indentation.
        self.body.start += if edit && text.as_bytes().get(1) == Some(&b' ') {
            2
        } else {
            1
        };
        if self.kind != Kind::Add {
            self.old = *old;
            *old = old.saturating_add(1);
        }
        if self.kind != Kind::Remove {
            self.new = *new;
            *new = new.saturating_add(1);
        }
    }
}

#[derive(Debug)]
struct Pair {
    old: usize,
    new: usize,
    ranges: OnceCell<[Vec<Range<usize>>; 2]>,
}

#[derive(Debug)]
pub struct Diff {
    pub raw: String,
    lines: Vec<Line>,
    pairs: Vec<Pair>,
    split: Vec<usize>,
    languages: Vec<String>,
    pub digits: usize,
}

fn extension(path: &str) -> String {
    Path::new(path.trim_end_matches(['\t', '"']))
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or_default()
        .to_lowercase()
}

fn hunk(line: &str) -> Option<(u32, u32)> {
    let (ranges, _) = line.strip_prefix("@@ -")?.split_once(" @@")?;
    let (old, new) = ranges.split_once(" +")?;
    let start = |range: &str| {
        let mut parts = range.split(',');
        let first: u32 = parts.next()?.parse().ok()?;
        // An empty range names the line just before the insertion point.
        Some(first.saturating_add(u32::from(parts.next() == Some("0"))))
    };
    Some((start(old)?, start(new)?))
}

impl Diff {
    pub fn git(raw: String) -> Self {
        Self::parse(raw, None)
    }

    pub fn workspace(raw: String, path: &str) -> Self {
        let mut diff = Self::git(raw);
        diff.languages[0] = extension(path);
        diff
    }

    pub fn edit(raw: String, path: &str) -> Self {
        Self::parse(raw, Some(path))
    }

    fn parse(raw: String, path: Option<&str>) -> Self {
        let mut languages = vec![extension(path.unwrap_or_default())];
        let mut lines = Vec::new();
        let (mut old, mut new) = (1u32, 1u32);
        let mut largest = 1;
        let mut in_hunk = false;
        let mut offset = 0;
        for source in raw.split_inclusive('\n') {
            let start = offset;
            offset += source.len();
            let text = source.trim_end_matches(['\r', '\n']);
            let mut line = Line {
                kind: Kind::Note,
                old: 0,
                new: 0,
                pair: None,
                body: start..start + text.len(),
                language: languages.len() - 1,
            };
            if path.is_none() && text.starts_with("diff --git ") {
                in_hunk = false;
                (old, new) = (1, 1);
                line.kind = Kind::File;
                let names = &text["diff --git ".len()..];
                let label = names
                    .strip_prefix("a/")
                    .and_then(|names| {
                        let (a, b) = names.split_once(" b/")?;
                        (a == b).then_some(b)
                    })
                    .unwrap_or(names);
                line.body.start = line.body.end - label.len();
                languages.push(extension(label));
            } else if path.is_none()
                && let Some((a, b)) = hunk(text)
            {
                line.kind = Kind::Hunk(a.saturating_sub(old));
                (old, new) = (a, b);
                in_hunk = true;
            } else if path.is_none() && !in_hunk && languages.len() > 1 {
                if text.starts_with("index ")
                    || text.starts_with("--- ")
                    || text.starts_with("+++ ")
                {
                    continue;
                }
            } else {
                line.classify(text, path.is_some(), in_hunk, &mut old, &mut new);
                largest = largest.max(line.old).max(line.new);
            }
            lines.push(line);
        }

        let mut diff = Self {
            raw,
            lines,
            pairs: Vec::new(),
            split: Vec::new(),
            languages,
            digits: largest.ilog10() as usize + 1,
        };
        diff.align();
        diff
    }

    fn align(&mut self) {
        let mut i = 0;
        while i < self.lines.len() {
            if self.lines[i].kind != Kind::Remove {
                self.split.push(i);
                i += 1;
                continue;
            }
            let start = i;
            while i < self.lines.len() && self.lines[i].kind == Kind::Remove {
                i += 1;
            }
            let end = i;
            if let Some(note) = self.lines.get(i)
                && note.kind == Kind::Note
                && self.text(note).starts_with("\\ ")
            {
                i += 1;
            }
            let added = i;
            while i < self.lines.len() && self.lines[i].kind == Kind::Add {
                i += 1;
            }
            if i == added {
                self.split.extend(start..i);
                continue;
            }
            let texts = |range: Range<usize>| {
                self.lines[range]
                    .iter()
                    .map(|l| self.text(l))
                    .collect::<Vec<_>>()
            };
            let matches = alignment::pairs(&texts(start..end), &texts(added..i));
            let (mut left, mut right) = (start, added);
            for (a, b) in matches {
                let (old, new) = (start + a, added + b);
                self.split.extend(left..old);
                self.split.extend(right..new);
                self.split.push(old);
                self.lines[old].pair = Some(self.pairs.len());
                self.lines[new].pair = Some(self.pairs.len());
                self.pairs.push(Pair {
                    old,
                    new,
                    ranges: OnceCell::new(),
                });
                (left, right) = (old + 1, new + 1);
            }
            self.split.extend(left..added);
            self.split.extend(right..i);
        }
    }

    fn len(&self, split: bool) -> usize {
        if split {
            self.split.len()
        } else {
            self.lines.len()
        }
    }

    pub fn pages(&self, split: bool) -> usize {
        self.len(split).div_ceil(PAGE_LINES)
    }

    pub fn corresponding_page(&self, page: usize, to_split: bool) -> usize {
        let row = page * PAGE_LINES;
        if to_split {
            let old = self
                .lines
                .get(row)
                .and_then(|l| l.pair)
                .map_or(row, |p| self.pairs[p].old);
            self.split
                .iter()
                .position(|&i| i == old)
                .unwrap_or_default()
                / PAGE_LINES
        } else {
            self.split.get(row).copied().unwrap_or_default() / PAGE_LINES
        }
    }

    pub fn page(&self, page: usize, split: bool) -> impl Iterator<Item = &Line> {
        let start = page * PAGE_LINES;
        (start..self.len(split).min(start + PAGE_LINES))
            .map(move |i| &self.lines[if split { self.split[i] } else { i }])
    }

    pub fn text(&self, line: &Line) -> &str {
        &self.raw[line.body.clone()]
    }

    pub fn language(&self, line: &Line) -> &str {
        &self.languages[line.language]
    }

    pub fn emphasis(&self, line: &Line) -> &[Range<usize>] {
        let Some(index) = line.pair else { return &[] };
        let pair = &self.pairs[index];
        let ranges = pair.ranges.get_or_init(|| {
            changed_ranges(
                self.text(&self.lines[pair.old]),
                self.text(&self.lines[pair.new]),
            )
        });
        &ranges[usize::from(line.kind == Kind::Add)]
    }

    pub fn sides<'a>(&'a self, line: &'a Line) -> [Option<&'a Line>; 2] {
        match line.kind {
            Kind::Remove => [
                Some(line),
                line.pair.map(|p| &self.lines[self.pairs[p].new]),
            ],
            Kind::Add => [None, Some(line)],
            Kind::Context => [Some(line), Some(line)],
            _ => [Some(line), None],
        }
    }
}

// Bound the cost for generated/minified lines. Byte ranges must still respect
// grapheme boundaries for combining marks and emoji.
fn changed_ranges(before: &str, after: &str) -> [Vec<Range<usize>>; 2] {
    let mut ranges: [Vec<Range<usize>>; 2] = Default::default();
    if before.len() + after.len() > MAX_COMPARE_BYTES {
        return ranges;
    }
    let old = before
        .split_word_bounds()
        .take(MAX_TOKENS + 1)
        .collect::<Vec<_>>();
    let new = after
        .split_word_bounds()
        .take(MAX_TOKENS + 1)
        .collect::<Vec<_>>();
    if old.len() + new.len() > MAX_TOKENS {
        return ranges;
    }
    let diff = TextDiff::from_slices(&old, &new);
    let mut pos = [0; 2];
    let mut shared = 0;
    let mut content = 0;
    for change in diff.iter_all_changes() {
        let len = change.value().len();
        let letters = change
            .value()
            .chars()
            .filter(|c| c.is_alphanumeric())
            .count();
        content += letters;
        let side = match change.tag() {
            ChangeTag::Equal => {
                shared += letters;
                for offset in &mut pos {
                    *offset += len;
                }
                continue;
            }
            ChangeTag::Delete => 0,
            ChangeTag::Insert => 1,
        };
        let start = pos[side];
        pos[side] += len;
        if let Some(last) = ranges[side].last_mut()
            && [before, after][side][last.end..start].trim().is_empty()
        {
            last.end = pos[side];
        } else {
            ranges[side].push(start..start + len);
        }
    }
    // Avoid painting a patchwork of tokens when only spaces or punctuation
    // coincide. The full-line background already identifies these replacements.
    if shared == 0 || shared * 4 < content {
        return Default::default();
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::{Diff, Kind, PAGE_LINES, changed_ranges};

    #[test]
    fn hunk_numbers_gaps_and_file_headers_are_not_edits() {
        let patch = "diff --git a/示例 文件.rs b/示例 文件.rs\nindex 123..456 100644\n--- a/示例 文件.rs\n+++ b/示例 文件.rs\n@@ -8,3 +8,4 @@ fn main()\n keep\n--- old\n+++ new\n+extra\n tail\n@@ -38 +39 @@\n-delete\ndiff --git a/p.png b/p.png\nBinary files a/p.png and b/p.png differ\n";
        let diff = Diff::git(patch.into());
        assert_eq!(diff.raw, patch);
        let rows = diff.page(0, true).collect::<Vec<_>>();
        assert_eq!(diff.text(rows[0]), "示例 文件.rs");
        assert_eq!(rows[1].kind, Kind::Hunk(7));
        assert_eq!(diff.language(rows[2]), "rs");
        assert_eq!((rows[2].old, rows[2].new), (8, 8));
        let pair = diff.sides(rows[3]);
        assert_eq!(
            pair.map(|cell| diff.text(cell.unwrap())),
            ["-- old", "++ new"]
        );
        assert!(diff.sides(rows[4])[0].is_none());
        assert_eq!((rows[5].old, rows[5].new), (10, 11));
        assert_eq!(rows[6].kind, Kind::Hunk(27));
        assert!(diff.sides(rows[7])[1].is_none());
        assert_eq!(rows[8].kind, Kind::File);
        assert_eq!(rows[9].kind, Kind::Note);
    }

    #[test]
    fn edits_keep_indentation_and_pair_across_pages() {
        let old = "-   old\n".repeat(PAGE_LINES + 1);
        let new = "+   new\n".repeat(PAGE_LINES + 2);
        let diff = Diff::edit(old + &new, "a.rs");
        assert_eq!((diff.pages(false), diff.pages(true)), (3, 2));
        let mut rows = diff.page(1, true);
        let pair = diff.sides(rows.next().unwrap());
        assert_eq!(
            pair.map(|cell| diff.text(cell.unwrap())),
            ["  old", "  new"]
        );
        assert_eq!(pair[1].unwrap().new as usize, PAGE_LINES + 1);
        assert_eq!(rows.next().unwrap().kind, Kind::Add);
        assert!(rows.next().is_none());
    }

    #[test]
    fn missing_newline_does_not_split_a_replacement() {
        let diff = Diff::git("@@ -1 +1 @@\n-old\n\\ No newline at end of file\n+new\n".into());
        let row = diff.page(0, true).nth(1).unwrap();
        let [old, new] = diff.sides(row);
        assert_eq!(diff.text(old.unwrap()), "old");
        assert_eq!(diff.text(new.unwrap()), "new");
        assert!(diff.emphasis(row).is_empty());
    }

    #[test]
    fn word_highlights_are_utf8_ranges_and_skip_unchanged_words() {
        let before = "let 版本 = 41; // 🦀";
        let after = "let 版本 = 42; // 🦀";
        let [old, new] = changed_ranges(before, after);
        assert_eq!(&before[old[0].clone()], "41");
        assert_eq!(&after[new[0].clone()], "42");
        assert_eq!((old.len(), new.len()), (1, 1));
        let [old, new] = changed_ranges("你好👨‍👩‍👦", "你好🦀");
        assert_eq!(&"你好👨‍👩‍👦"[old[0].clone()], "👨‍👩‍👦");
        assert_eq!(&"你好🦀"[new[0].clone()], "🦀");
    }
}
