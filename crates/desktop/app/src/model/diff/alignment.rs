use similar::{Algorithm, TextDiff};
use std::borrow::Cow;
use unicode_segmentation::UnicodeSegmentation;

const MAX_CELLS: usize = 4096;
const MAX_WORDS: usize = 64;
const MAX_LINE_WEIGHT: usize = 128;
const MIN_SIMILARITY: usize = 50;

// File-edit previews include all the context the tool needed to locate the
// replacement. Recover the common lines before counting or paging the edit.
pub(in crate::model) fn unified_edit(text: &str) -> Cow<'_, str> {
    if !text.contains("\n+ ") || !(text.starts_with("- ") || text.contains("\n- ")) {
        return Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    let mut lines = text.lines().peekable();
    while let Some(&line) = lines.peek() {
        if !line.starts_with("- ") {
            output.push_str(line);
            output.push('\n');
            lines.next();
            continue;
        }
        let mut take = |prefix: &str| {
            std::iter::from_fn(|| lines.next_if(|s| s.starts_with(prefix)).map(|s| &s[2..]))
                .collect::<Vec<_>>()
        };
        let old = take("- ");
        let new = take("+ ");
        let mut emit = |sign: char, body: &str| {
            output.push(sign);
            output.push(' ');
            output.push_str(body);
            output.push('\n');
        };
        let (mut left, mut right) = (0, 0);
        for (i, j) in common_lines(&old, &new)
            .into_iter()
            .chain([(old.len(), new.len())])
        {
            for s in &old[left..i] {
                emit('-', s);
            }
            for s in &new[right..j] {
                emit('+', s);
            }
            if let Some(line) = old.get(i) {
                emit(' ', line);
            }
            (left, right) = (i + 1, j + 1);
        }
    }
    output.pop();
    Cow::Owned(output)
}

// Matching a function signature should outweigh several blank lines or
// closing braces. Bound the quadratic search and use Histogram for large edits.
fn common_lines(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    if old.len().saturating_mul(new.len()) > MAX_CELLS {
        return TextDiff::configure()
            .algorithm(Algorithm::Histogram)
            .diff_slices(old, new)
            .iter_all_changes()
            .filter_map(|c| Some((c.old_index()?, c.new_index()?)))
            .collect();
    }
    align(old.len(), new.len(), |i, j| {
        if old[i] == new[j] {
            1 + old[i].trim().len().min(MAX_LINE_WEIGHT)
        } else {
            0
        }
    })
}

fn words(text: &str) -> Vec<&str> {
    let mut words = text.unicode_words().take(MAX_WORDS).collect::<Vec<_>>();
    words.sort_unstable();
    words
}

fn similarity(mut a: &[&str], mut b: &[&str]) -> usize {
    let total = a.len() + b.len();
    if total == 0 {
        return 0;
    }
    let mut common = 0;
    while let (Some(x), Some(y)) = (a.first(), b.first()) {
        if x == y {
            common += 1;
        }
        if x <= y {
            a = &a[1..];
        }
        if y <= x {
            b = &b[1..];
        }
    }
    200 * common / total
}

// Find an order-preserving alignment. An inserted line should occupy an empty
// slot, not displace a much closer match further down the same replacement.
pub(super) fn pairs(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let (m, n) = (old.len(), new.len());
    if m.saturating_mul(n) > MAX_CELLS || (m == 1 && n == 1) {
        return (0..m).zip(0..n).collect();
    }
    let left = old.iter().map(|s| words(s)).collect::<Vec<_>>();
    let right = new.iter().map(|s| words(s)).collect::<Vec<_>>();
    let matches = align(m, n, |i, j| {
        let weight = similarity(&left[i], &right[j]);
        if weight >= MIN_SIMILARITY { weight } else { 0 }
    });
    if matches.is_empty() {
        (0..m).zip(0..n).collect()
    } else {
        matches
    }
}

fn align(m: usize, n: usize, weight: impl Fn(usize, usize) -> usize) -> Vec<(usize, usize)> {
    if m == 0 || n == 0 {
        return Vec::new();
    }
    let mut score = vec![0; (m + 1) * (n + 1)];
    let mut matched = vec![false; score.len()];
    let stride = n + 1;
    for i in 0..m {
        for j in 0..n {
            let k = (i + 1) * stride + j + 1;
            let skip = score[k - 1].max(score[k - stride]);
            let weight = weight(i, j);
            let pair = score[k - stride - 1] + weight;
            matched[k] = pair > skip;
            score[k] = if matched[k] { pair } else { skip };
        }
    }
    let (mut i, mut j) = (m, n);
    let mut result = Vec::new();
    while i > 0 && j > 0 {
        let k = i * stride + j;
        if matched[k] {
            i -= 1;
            j -= 1;
            result.push((i, j));
        } else if score[k - stride] >= score[k - 1] {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    result.reverse();
    result
}

#[cfg(test)]
mod tests {
    use super::{pairs, unified_edit};
    use crate::model::{
        FileChange,
        diff::{Diff, Kind},
    };

    #[test]
    fn imports_and_function_survive_a_new_helper() {
        let old = [
            "from enum import StrEnum",
            "from pathlib import Path",
            "",
            "from pydantic import BaseModel, ConfigDict, Field",
            "",
            "",
            "def translation_dir(workdir: Path, chapter_index: int) -> Path:",
            "    \"\"\"Translation cache dir for one chapter,",
            "",
            "    ASR-era caches keep the historical",
            "    translation/ layout; other text",
            "    sources (epub, ...) get their own",
            "    \"\"\"",
            "    root = 'translation'",
            "    return workdir / root",
            "",
            "",
            "class StageName(StrEnum):",
        ];
        let new = [
            old[1],
            "",
            old[3],
            "",
            "",
            "def stage_root(workdir: Path, stage: str) -> Path:",
            "    \"\"\"Cache root for one stage.",
            "",
            "    ASR-era caches keep the historical layout;",
            "    other text sources get their own sibling root",
            "    \"\"\"",
            "    root = stage",
            "    return workdir / root",
            "",
            "",
            old[6],
            "    \"\"\"Translation cache dir for one chapter.\"\"\"",
            "    return stage_root(workdir, 'translation')",
        ];
        let raw = old
            .iter()
            .map(|s| format!("- {s}"))
            .chain(new.iter().map(|s| format!("+ {s}")))
            .collect::<Vec<_>>()
            .join("\n");
        let mut file = FileChange::default();
        file.append(&raw, false);
        let result = file.diff();
        let unchanged = result.lines().filter(|s| s.starts_with("  ")).count();
        assert_eq!(
            (file.removed, file.added),
            (old.len() - unchanged, new.len() - unchanged)
        );
        for line in [old[1], old[3], old[6]] {
            assert!(result.lines().any(|s| s == format!("  {line}")), "{result}");
        }
        assert!(result.starts_with("- from enum import StrEnum\n  from pathlib import Path"));
        let diff = Diff::edit(result, "models.py");
        let rows = diff.page(0, true).collect::<Vec<_>>();
        assert_eq!(rows[1].kind, Kind::Context);
        assert_eq!((rows[1].old, rows[1].new), (2, 1));
        let inserted = rows.iter().find(|l| diff.text(l) == new[5]).unwrap();
        assert!(diff.sides(inserted)[0].is_none());
        for (side, expected) in [old.as_slice(), new.as_slice()].into_iter().enumerate() {
            let visible = rows
                .iter()
                .filter_map(|line| diff.sides(line)[side])
                .map(|cell| diff.text(cell))
                .collect::<Vec<_>>();
            assert_eq!(visible, expected);
        }
    }

    #[test]
    fn long_replacements_and_separate_edits_keep_their_context() {
        let raw = format!(
            "{}- before\n{}+ after\n- b\n+ c",
            "- context\n".repeat(100),
            "+ context\n".repeat(100)
        );
        assert_eq!(
            unified_edit(&raw),
            format!("{}- before\n+ after\n- b\n+ c", "  context\n".repeat(100))
        );
    }

    #[test]
    fn align_changed_calls_after_an_insertion() {
        assert_eq!(
            pairs(
                &["let row = old();", "return row.len();"],
                &["trace!();", "let row = new();", "return row.size();"]
            ),
            [(0, 1), (1, 2)]
        );
    }
}
