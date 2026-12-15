use super::*;

use serde_json::json;

fn tmp_dir() -> tempdir::TempDir {
    tempdir::TempDir::new("oven-test").unwrap()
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
        FileEditTool::view_input(&json!({ "path": "src/main.rs", "edit": [{ "old_string": 41 }] }))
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

use std::time::Instant;

fn fixture() -> Vec<String> {
    (0..32_768)
        .map(|i| format!("pub const ITEM_{i:05}: usize = {i};"))
        .collect()
}

#[tokio::test]
#[ignore = "manual timing including file I/O and diff generation"]
async fn bench_file_edit_tool() {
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
        edits.push(serde_json::json!({"old_string":lines[index], "new_string":"// removed"}));
        expected[index] = "// removed".into();
    }
    let args = serde_json::json!({"path":"constants.rs","edit":edits});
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
