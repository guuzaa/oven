use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use aho_corasick::AhoCorasick;
use async_trait::async_trait;
use serde_json::{Value, json};

use super::{labeled, require_str, resolve_within};
use oven_agent::{Tool, ToolCaps, ToolOutcome, TurnContext};
use oven_proto::AgentError;
use oven_proto::{ToolPermission, ToolView};

pub struct FileEditTool {
    root: PathBuf,
}

struct Edit<'a> {
    old_string: &'a str,
    new_string: &'a str,
}

impl FileEditTool {
    pub const NAME: &'static str = "file_edit";
    pub const VERB: &'static str = "Edited";

    /// The path alone still reads as an edit; the diff only appears once every
    /// string parses, so a broken call shows the error where the diff would be.
    pub fn view_input(input: &Value) -> ToolView {
        let mut view = labeled(Self::VERB, input, "path");
        if let Ok(edits) = Self::parse_edits(input) {
            view.detail = Some(render_diff(edits.iter().map(|edit| (edit, None))));
        }
        view
    }

    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn parse_edits(args: &Value) -> Result<Vec<Edit<'_>>, AgentError> {
        let items = args
            .get("edit")
            .and_then(Value::as_array)
            .ok_or_else(|| AgentError::from(format!("{}: 'edit' must be an array", Self::NAME)))?;
        if items.is_empty() {
            return Err(AgentError::from(format!(
                "{}: 'edit' must hold at least one edit",
                Self::NAME
            )));
        }
        items
            .iter()
            .enumerate()
            .map(|(index, item)| Self::parse_edit(item, index))
            .collect()
    }

    fn parse_edit(item: &Value, index: usize) -> Result<Edit<'_>, AgentError> {
        let string = |key: &str| {
            item.get(key).and_then(Value::as_str).ok_or_else(|| {
                AgentError::from(format!(
                    "{}: edit[{index}] is missing '{key}' string argument",
                    Self::NAME
                ))
            })
        };
        Ok(Edit {
            old_string: string("old_string")?,
            new_string: string("new_string")?,
        })
    }
}

/// An edit that landed, and the line its first line starts on.
struct AppliedEdit<'a> {
    edit: &'a Edit<'a>,
    /// 1-based, counted in the content as it stands when the edit applies: the
    /// file itself for the first edit of a call, and already shifted by the
    /// edits before it for the ones after.
    line: usize,
}

fn apply_edits<'a>(
    content: &str,
    edits: &'a [Edit<'_>],
    path: &Path,
) -> Result<(String, Vec<AppliedEdit<'a>>), AgentError> {
    // Amortize matcher construction only for substantial batches.
    if edits.len() >= 8
        && content.len() >= 64 * 1024
        && let Some(result) = apply_ordered(content, edits)
    {
        return Ok(result);
    }
    apply_sequential(content, edits, path)
}

fn newlines(text: &str) -> usize {
    text.bytes().filter(|&byte| byte == b'\n').count()
}

/// Match the original once and build the output in source order. Any doubt
/// about uniqueness or dependencies sends the original input to the sequential
/// implementation, which also owns all diagnostics.
fn apply_ordered<'a>(
    content: &str,
    edits: &'a [Edit<'_>],
) -> Option<(String, Vec<AppliedEdit<'a>>)> {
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
        applied.push(AppliedEdit { edit, line });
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

fn apply_sequential<'a>(
    content: &str,
    edits: &'a [Edit<'_>],
    path: &Path,
) -> Result<(String, Vec<AppliedEdit<'a>>), AgentError> {
    let mut content = content.to_string();
    let mut applied = Vec::with_capacity(edits.len());
    for (index, edit) in edits.iter().enumerate() {
        let Some(offset) = content.find(edit.old_string) else {
            return Err(AgentError::from(format!(
                "edit[{index}]: old_string not found in {}",
                path.display()
            )));
        };
        let matches = 1 + content[offset + edit.old_string.len()..]
            .matches(edit.old_string)
            .count();
        if matches != 1 {
            return Err(AgentError::from(format!(
                "edit[{index}]: old_string matched {matches} times in {}; \
                 add more surrounding context so it matches exactly once",
                path.display()
            )));
        }
        let line = newlines(&content[..offset]) + 1;
        applied.push(AppliedEdit { edit, line });
        content.replace_range(offset..offset + edit.old_string.len(), edit.new_string);
    }
    Ok((content, applied))
}

/// Proposed and landed edits share the same sign-first format. Only a
/// landed edit has a line number. Write directly into one buffer.
fn render_diff<'a>(edits: impl Iterator<Item = (&'a Edit<'a>, Option<usize>)>) -> String {
    let mut out = String::new();
    for (index, (edit, first_line)) in edits.enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let start = out.len();
        for (sign, text) in [('-', edit.old_string), ('+', edit.new_string)] {
            for (offset, line) in text.lines().enumerate() {
                if out.len() != start {
                    out.push('\n');
                }
                out.push(sign);
                out.push(' ');
                if let Some(first) = first_line {
                    let _ = write!(out, "{}:", first + offset);
                }
                out.push_str(line);
            }
        }
    }
    out
}

#[async_trait]
impl Tool for FileEditTool {
    fn name(&self) -> &str {
        Self::NAME
    }
    fn view(&self, input: &Value) -> ToolView {
        Self::view_input(input)
    }
    fn caps(&self) -> ToolCaps {
        ToolCaps {
            permission: ToolPermission::Write,
            exclusive: true,
            ..Default::default()
        }
    }
    fn description(&self) -> &'static str {
        "Edit a file by replacing text. `edit` is an array of {old_string, \
         new_string} objects applied in order; a single-element array is one \
         edit. Each old_string must match exactly once, so include enough \
         surrounding context to make it unique."
    }
    fn schema(&self) -> Arc<Value> {
        Arc::new(json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "File path relative to the workspace root." },
                "edit": {
                    "type": "array",
                    "description": "Edits to apply to the file, in order.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "old_string": { "type": "string", "description": "The exact text to replace; it must match exactly once." },
                            "new_string": { "type": "string", "description": "The replacement text." }
                        },
                        "required": ["old_string", "new_string"]
                    }
                }
            },
            "required": ["path", "edit"]
        }))
    }
    async fn run(&self, args: &Value, _cx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        let path_str = require_str(args, "path", Self::NAME)?;
        let edits = Self::parse_edits(args)?;

        let path = resolve_within(&self.root, path_str)?;
        if !path.is_file() {
            return Err(AgentError::from(format!("not a file: {}", path.display())));
        }
        let content = tokio::fs::read_to_string(&path)
            .await
            .map_err(|e| AgentError::from(format!("read {}: {}", path.display(), e)))?;

        let (new_content, applied) = apply_edits(&content, &edits, &path)?;
        oven_host::write(&path, &new_content)
            .await
            .map_err(|e| AgentError::from(format!("write {}: {}", path.display(), e)))?;
        let detail = render_diff(applied.iter().map(|a| (a.edit, Some(a.line))));
        Ok(ToolOutcome {
            output: format!(
                "edited {}: {} edit(s), {} bytes -> {} bytes",
                path.display(),
                edits.len(),
                content.len(),
                new_content.len()
            ),
            detail: Some(detail),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::tools::test_context;
    use serde_json::json;

    fn tmp_dir() -> tempdir::TempDir {
        tempdir::TempDir::new("oven-test").unwrap()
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
            assert!(err.message.contains("edit[1]: old_string matched 2 times"));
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

    #[tokio::test]
    async fn large_dependent_batch_fails_without_writing() {
        let tmp = tmp_dir();
        let path = tmp.path().join("a.txt");
        let source = format!(
            "{} aXbc abc one two three four five six",
            "z".repeat(70_000)
        );
        std::fs::write(&path, &source).unwrap();
        let edits: Vec<_> = ["X", "abc", "one", "two", "three", "four", "five", "six"]
            .iter()
            .map(|key| json!({"old_string":key,"new_string":""}))
            .collect();
        let error = FileEditTool::new(tmp.path())
            .run(&json!({"path":"a.txt","edit":edits}), &test_context())
            .await
            .unwrap_err();
        assert!(
            error
                .message
                .contains("edit[1]: old_string matched 2 times")
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), source);
    }

    #[test]
    fn view_shows_edit_as_diff() {
        let view = FileEditTool::view_input(&json!({
            "path": "src/main.rs",
            "edit": [{ "old_string": "let answer = 41;", "new_string": "let answer = 42;" }]
        }));
        assert!(view.collapse);
        assert_eq!(view.summary, format!("{} src/main.rs", FileEditTool::VERB));
        assert_eq!(
            view.detail.as_deref(),
            Some("- let answer = 41;\n+ let answer = 42;")
        );
    }

    #[test]
    fn view_falls_back_to_the_verb() {
        let path_only = FileEditTool::view_input(&json!({ "path": "src/main.rs" }));
        assert_eq!(
            path_only.summary,
            format!("{} src/main.rs", FileEditTool::VERB)
        );
        assert_eq!(path_only.detail, None);

        let no_args = FileEditTool::view_input(&json!({}));
        assert_eq!(no_args.summary, FileEditTool::VERB);
        assert_eq!(no_args.detail, None);
        assert_eq!(
            FileEditTool::view_input(
                &json!({ "path": "src/main.rs", "edit": [{ "old_string": 41 }] })
            )
            .detail,
            None
        );
    }

    #[tokio::test]
    async fn the_landed_diff_names_the_line_the_edit_landed_on() {
        let tmp = tmp_dir();
        std::fs::write(tmp.path().join("a.txt"), "one\ntwo\nthree\n").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let outcome = edit
            .run(
                &json!({"path": "a.txt", "edit": [{ "old_string": "two", "new_string": "2" }]}),
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(outcome.detail.as_deref(), Some("- 2:two\n+ 2:2"));
    }

    #[tokio::test]
    async fn the_landed_diff_numbers_every_line_it_moves() {
        let tmp = tmp_dir();
        let head = (1..=8)
            .map(|number| format!("line {number}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(tmp.path().join("a.txt"), format!("{head}\nb\nc\nd\n")).unwrap();
        let edit = FileEditTool::new(tmp.path());
        let outcome = edit
            .run(
                &json!({
                    "path": "a.txt",
                    "edit": [{ "old_string": "b\nc", "new_string": "B\nC\nD" }]
                }),
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(
            outcome.detail.as_deref(),
            Some("- 9:b\n- 10:c\n+ 9:B\n+ 10:C\n+ 11:D")
        );
    }

    #[tokio::test]
    async fn every_edit_of_a_call_reports_where_it_landed() {
        let tmp = tmp_dir();
        std::fs::write(tmp.path().join("a.txt"), "x\ny\n").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let outcome = edit
            .run(
                &json!({
                    "path": "a.txt",
                    "edit": [
                        { "old_string": "x", "new_string": "X" },
                        { "old_string": "y", "new_string": "Y" },
                    ]
                }),
                &test_context(),
            )
            .await
            .unwrap();
        assert_eq!(
            outcome.detail.as_deref(),
            Some("- 1:x\n+ 1:X\n- 2:y\n+ 2:Y")
        );
    }

    #[tokio::test]
    async fn an_edit_that_matched_nowhere_reports_the_error_only() {
        let tmp = tmp_dir();
        std::fs::write(tmp.path().join("a.txt"), "hello\n").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let err = edit
            .run(
                &json!({"path": "a.txt", "edit": [{ "old_string": "zzz", "new_string": "x" }]}),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(err.message.contains("not found"), "{}", err.message);
    }

    #[tokio::test]
    async fn replaces_single_occurrence() {
        let tmp = tmp_dir();
        let path = tmp.path().join("a.txt");
        std::fs::write(&path, "one two three").unwrap();
        let edit = FileEditTool::new(tmp.path());
        edit.run(
            &json!({"path": "a.txt", "edit": [{ "old_string": "two", "new_string": "2" }]}),
            &test_context(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one 2 three");
    }

    #[tokio::test]
    async fn rejects_ambiguous_match() {
        let tmp = tmp_dir();
        std::fs::write(tmp.path().join("a.txt"), "a a").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let err = edit
            .run(
                &json!({"path": "a.txt", "edit": [{ "old_string": "a", "new_string": "b" }]}),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(err.message.contains("matched 2 times"), "{}", err.message);
    }

    #[tokio::test]
    async fn each_repeated_site_needs_its_own_edit() {
        let tmp = tmp_dir();
        let path = tmp.path().join("a.txt");
        std::fs::write(&path, "a a").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let err = edit
            .run(
                &json!({
                    "path": "a.txt",
                    "edit": [
                        { "old_string": "a", "new_string": "b" },
                        { "old_string": "a", "new_string": "c" },
                    ]
                }),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(err.message.contains("edit[0]"), "{}", err.message);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "a a");
    }

    #[tokio::test]
    async fn missing_old_string_errors() {
        let tmp = tmp_dir();
        std::fs::write(tmp.path().join("a.txt"), "hello").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let err = edit
            .run(
                &json!({"path": "a.txt", "edit": [{ "old_string": "zzz", "new_string": "x" }]}),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(err.message.contains("not found"), "{}", err.message);
    }

    #[tokio::test]
    async fn rejects_path_escape() {
        let tmp = tmp_dir();
        std::fs::write(tmp.path().join("a.txt"), "hello").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let err = edit
            .run(
                &json!({"path": "../a.txt", "edit": [{ "old_string": "a", "new_string": "b" }]}),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(err.message.contains("escapes root"), "{}", err.message);
    }

    #[test]
    fn view_stacks_diffs_of_every_edit() {
        let view = FileEditTool::view_input(&json!({
            "path": "src/main.rs",
            "edit": [
                { "old_string": "one", "new_string": "1" },
                { "old_string": "two", "new_string": "2" },
            ]
        }));
        assert_eq!(view.detail.as_deref(), Some("- one\n+ 1\n- two\n+ 2"));
    }

    #[tokio::test]
    async fn edit_array_applies_every_edit_in_order() {
        let tmp = tmp_dir();
        let path = tmp.path().join("a.txt");
        std::fs::write(&path, "alpha beta gamma").unwrap();
        let edit = FileEditTool::new(tmp.path());
        edit.run(
            &json!({
                "path": "a.txt",
                "edit": [
                    { "old_string": "alpha", "new_string": "one" },
                    { "old_string": "beta", "new_string": "two" },
                    { "old_string": "gamma", "new_string": "three" },
                ]
            }),
            &test_context(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "one two three");
    }

    #[tokio::test]
    async fn edit_array_sees_earlier_edits() {
        let tmp = tmp_dir();
        let path = tmp.path().join("a.txt");
        std::fs::write(&path, "a b").unwrap();
        let edit = FileEditTool::new(tmp.path());
        edit.run(
            &json!({
                "path": "a.txt",
                "edit": [
                    { "old_string": "a", "new_string": "b" },
                    { "old_string": "b b", "new_string": "c" },
                ]
            }),
            &test_context(),
        )
        .await
        .unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "c");
    }

    #[tokio::test]
    async fn edit_array_writes_nothing_when_one_edit_fails() {
        let tmp = tmp_dir();
        let path = tmp.path().join("a.txt");
        std::fs::write(&path, "alpha").unwrap();
        let edit = FileEditTool::new(tmp.path());
        let err = edit
            .run(
                &json!({
                    "path": "a.txt",
                    "edit": [
                        { "old_string": "alpha", "new_string": "beta" },
                        { "old_string": "zzz", "new_string": "x" },
                    ]
                }),
                &test_context(),
            )
            .await
            .unwrap_err();
        assert!(
            err.message.contains("edit[1]: old_string not found"),
            "{}",
            err.message
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "alpha");
    }

    #[tokio::test]
    async fn edit_array_rejects_empty_and_malformed_entries() {
        let tmp = tmp_dir();
        std::fs::write(tmp.path().join("a.txt"), "alpha").unwrap();
        let edit = FileEditTool::new(tmp.path());
        for args in [
            json!({"path": "a.txt", "edit": []}),
            json!({"path": "a.txt", "edit": "alpha"}),
            json!({"path": "a.txt", "edit": [{"old_string": "alpha"}]}),
        ] {
            let err = edit.run(&args, &test_context()).await.unwrap_err();
            assert!(
                err.message.contains("edit"),
                "unexpected message for {args}: {}",
                err.message
            );
        }
    }
}

#[cfg(test)]
mod benchmarks {
    use super::*;
    use std::hint::black_box;
    use std::time::Instant;

    fn fixture() -> Vec<String> {
        (0..32_768)
            .map(|i| format!("pub const ITEM_{i:05}: usize = {i};"))
            .collect()
    }

    /// cargo test -p oven-app --lib --release bench_file_edit -- --ignored --nocapture --test-threads=1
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
                let (after, applied) = black_box(
                    apply_edits(black_box(&source), &edits, Path::new("constants.rs")).unwrap(),
                );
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

    #[tokio::test]
    #[ignore = "manual timing including file I/O and diff generation"]
    async fn bench_file_edit_tool() {
        use crate::capabilities::tools::test_context;
        let dir = tempdir::TempDir::new("oven-edit-bench").unwrap();
        let path = dir.path().join("constants.rs");
        let tool = FileEditTool::new(dir.path());
        let cx = test_context();
        let lines = fixture();
        let source = lines.join("\n");
        let mut expected = lines.clone();
        let count = 1000;
        let mut edits = Vec::new();
        for i in 0..count {
            let index = (2 * i + 1) * lines.len() / (2 * count);
            edits.push(json!({"old_string":lines[index], "new_string":"// removed"}));
            expected[index] = "// removed".into();
        }
        let args = json!({"path":"constants.rs","edit":edits});
        let expected = expected.join("\n");
        let mut samples = Vec::new();
        for _ in 0..7 {
            std::fs::write(&path, &source).unwrap();
            let start = Instant::now();
            let outcome = tool.run(&args, &cx).await.unwrap();
            samples.push(start.elapsed());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), expected);
            assert_eq!(outcome.detail.unwrap().lines().count(), 2 * count);
        }
        samples.sort();
        eprintln!("tool.run, {count} edits, median {:?}", samples[3]);
    }
}
