//! Fast multi-pattern text substitution. Ambiguous or dependent edits return
//! None so the caller can choose its own sequential semantics and diagnostics.
use aho_corasick::AhoCorasick;
#[derive(serde::Deserialize)]
struct Edit<'a> {
    old_string: &'a str,
    new_string: &'a str,
}

/// An edit that landed, and the line its first line starts on.
struct AppliedEdit {
    /// 1-based, counted in the content as it stands when the edit applies: the
    /// file itself for the first edit of a call, and already shifted by the
    /// edits before it for the ones after.
    line: usize,
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|&byte| byte == b'\n').count()
}

/// Match the original once and build the output in source order. Any doubt
/// about uniqueness or dependencies sends the original input to the sequential
/// implementation, which also owns all diagnostics.
fn apply_ordered(content: &str, edits: &[Edit<'_>]) -> Option<(String, Vec<AppliedEdit>)> {
    let longest = edits.iter().map(|edit| edit.old_string.len()).max()?;
    // Bound both the pattern set and the total boundary checks. A single
    // very long pattern must not turn each check into a full-file scan.
    if longest.saturating_mul(edits.len()) > content.len().min(1024 * 1024)
        || edits.iter().any(|edit| edit.old_string.is_empty())
    {
        return None;
    }
    let matcher = AhoCorasick::new(edits.iter().map(|edit| edit.old_string)).ok()?;
    let mut output = String::with_capacity(content.len());
    let mut applied = Vec::with_capacity(edits.len());
    let mut cursor = 0;
    let mut line = 1;
    let mut window = Vec::new();
    let reach = longest - 1;
    for found in matcher.find_overlapping_iter(content) {
        let index = applied.len();
        if found.pattern().as_usize() != index || found.start() < cursor {
            return None;
        }
        let edit = &edits[index];
        let gap = &content[cursor..found.start()];
        output.push_str(gap);
        line += newlines(gap);
        applied.push(AppliedEdit { line });
        cursor = found.end();

        // A replacement can introduce a second match for a later edit,
        // including across a deletion. Only the adjacent pattern-length
        // fringes can participate. Use bytes so fringes may split UTF-8.
        if index + 1 < edits.len() {
            window.clear();
            window.extend_from_slice(&output.as_bytes()[output.len().saturating_sub(reach)..]);
            let left = window.len();
            window.extend_from_slice(edit.new_string.as_bytes());
            let right = window.len();
            window.extend_from_slice(
                &content.as_bytes()[cursor..(cursor + reach).min(content.len())],
            );
            if matcher
                .find_overlapping_iter(&window)
                .any(|m| m.pattern().as_usize() > index && m.start() < right && m.end() > left)
            {
                return None;
            }
        }
        output.push_str(edit.new_string);
        line += newlines(edit.new_string);
    }
    if applied.len() != edits.len() {
        return None;
    }
    output.push_str(&content[cursor..]);
    Some((output, applied))
}

pub fn batch(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let text = args["text"].as_str().ok_or("missing text")?;
    let edits: Vec<Edit<'_>> =
        serde::Deserialize::deserialize(&args["edit"]).map_err(|e| e.to_string())?;
    Ok(match apply_ordered(text, &edits) {
        Some((text, applied)) => {
            serde_json::json!({"text":text,"lines":applied.iter().map(|a|a.line).collect::<Vec<_>>() })
        }
        None => serde_json::Value::Null,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    fn apply_sequential(
        content: &str,
        edits: &[Edit<'_>],
        path: &Path,
    ) -> Result<(String, Vec<AppliedEdit>), String> {
        let mut content = content.to_string();
        let mut applied = Vec::with_capacity(edits.len());
        for (index, edit) in edits.iter().enumerate() {
            let Some(offset) = content.find(edit.old_string) else {
                return Err(format!(
                    "edit[{index}]: old_string not found in {}",
                    path.display()
                ));
            };
            let matches = 1 + content[offset + edit.old_string.len()..]
                .matches(edit.old_string)
                .count();
            if matches != 1 {
                return Err(format!(
                    "edit[{index}]: old_string matched {matches} times in {}; \
                 add more surrounding context so it matches exactly once",
                    path.display()
                ));
            }
            let line = newlines(&content[..offset]) + 1;
            applied.push(AppliedEdit { line });
            content.replace_range(offset..offset + edit.old_string.len(), edit.new_string);
        }
        Ok((content, applied))
    }

    #[test]
    fn ordered_batch_preserves_unicode_crlf_and_shifted_line_numbers() {
        let keys: Vec<_> = (0..20).map(|i| format!("目标{i:02}")).collect();
        let edits: Vec<_> = keys
            .iter()
            .enumerate()
            .map(|(i, key)| Edit {
                old_string: key,
                new_string: ["甲\r\n乙\n", "", "合并", "🦀"][i % 4],
            })
            .collect();
        let content = keys.join("🦀\r\n中");
        let (after, applied) = apply_ordered(&content, &edits).unwrap();
        let (expected, sequential) = apply_sequential(&content, &edits, Path::new("x")).unwrap();
        assert_eq!(after, expected);
        assert_eq!(
            applied.iter().map(|a| a.line).collect::<Vec<_>>(),
            sequential.iter().map(|a| a.line).collect::<Vec<_>>()
        );
    }

    #[test]
    fn replacement_must_not_introduce_another_match_for_a_later_edit() {
        for (source, replacement) in [
            ("x ........ abc", "abc"),
            ("ax ........ abc", "bc"),
            ("xc ........ abc", "ab"),
            ("axc ........ abc", "b"),
            ("axbc ........ abc", ""),
        ] {
            let edits = [
                Edit {
                    old_string: "x",
                    new_string: replacement,
                },
                Edit {
                    old_string: "abc",
                    new_string: "done",
                },
            ];
            assert!(apply_ordered(source, &edits).is_none(), "{source}");
            let err = apply_sequential(source, &edits, Path::new("x"))
                .err()
                .unwrap();
            assert!(err.contains("edit[1]: old_string matched 2 times"));
        }
    }

    #[test]
    fn overlapping_dependent_and_out_of_order_edits_use_sequential_semantics() {
        for (source, first, replacement, second) in [
            ("aaa .... x", "aa", "z", "x"),
            ("first .... next", "next", "z", "first"),
            ("one .... two", "one", "new", "new"),
            ("abc .... abc", "abc", "z", "abc"),
            ("xyz .... abc", "", "z", "abc"),
        ] {
            let edits = [
                Edit {
                    old_string: first,
                    new_string: replacement,
                },
                Edit {
                    old_string: second,
                    new_string: "done",
                },
            ];
            assert!(apply_ordered(source, &edits).is_none(), "{source}");
        }
    }

    use std::{hint::black_box, time::Instant};
    fn fixture() -> Vec<String> {
        (0..32_768)
            .map(|i| format!("pub const ITEM_{i:05}: usize = {i};"))
            .collect()
    }

    /// cargo test -p oven-host --lib --release bench_file_edit -- --ignored --nocapture --test-threads=1
    #[test]
    #[ignore = "manual timing of in-memory edit application"]
    fn bench_file_edit() {
        let lines = fixture();
        let source = lines.join("\n");
        for count in [1, 10, 100, 500, 1000] {
            let edits: Vec<_> = (0..count)
                .map(|i| Edit {
                    old_string: &lines[(2 * i + 1) * lines.len() / (2 * count)],
                    new_string: "// removed",
                })
                .collect();
            let mut samples = Vec::new();
            for _ in 0..7 {
                let start = Instant::now();
                let (after, applied) =
                    black_box(apply_ordered(black_box(&source), &edits).unwrap());
                samples.push(start.elapsed());
                assert_eq!(after.matches("// removed").count(), count);
                assert_eq!(applied.len(), count);
                for (i, edit) in applied.iter().enumerate() {
                    assert_eq!(edit.line, (2 * i + 1) * lines.len() / (2 * count) + 1);
                }
            }
            samples.sort();
            eprintln!(
                "{} bytes, {count} edits, median {:?}",
                source.len(),
                samples[3]
            );
        }
    }
}
