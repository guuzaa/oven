use super::Baseline;
use crate::session::{Session, changes};
use oven_llm::{ContentBlock, Message};
use oven_proto::{ChangeKind, Record, TurnChanges};
use std::{fs, path::Path, process::Command, sync::Arc};
use tempfile::TempDir;
use tokio::sync::{Semaphore, SemaphorePermit};

// Each capture starts several Git processes. Bound parallel fixtures so
// they exercise the production deadline without saturating the process pool.
async fn repository() -> (SemaphorePermit<'static>, TempDir) {
    static SLOTS: Semaphore = Semaphore::const_new(if cfg!(windows) { 1 } else { 3 });
    let slot = SLOTS.acquire().await.unwrap();
    (slot, tempfile::tempdir().unwrap())
}

fn git(root: &Path, args: &[&str]) -> Vec<u8> {
    let out = Command::new("git")
        .current_dir(root)
        .args([
            "-c",
            "user.name=test",
            "-c",
            "user.email=fixture@example.org",
            "-c",
            "commit.gpgSign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn save(root: &Path) {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-qm", "fixture"]);
}

async fn finish(root: &Path, before: Baseline) -> TurnChanges {
    let changes = before.complete(root, None, std::iter::empty()).await;
    assert_eq!(changes.incomplete, None);
    changes
}

#[tokio::test]
async fn batch_evidence_only_covers_published_paths() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    for path in ["a", "b"] {
        fs::write(root.join(path), "old\n").unwrap();
    }
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    for path in ["a", "b"] {
        fs::write(root.join(path), "new\n").unwrap();
    }
    let messages=[
        Message::assistant(vec![ContentBlock::tool_use("id",oven_proto::APPLY_EDITS,serde_json::json!({"proposal":"edit_1"}))]),
        Message::tool_result("id",serde_json::json!({"changes":[{"paths":["a"],"old_string":"old","new_string":"new"}],"failed":[{"path":"b"}]}).to_string(),false)
    ];
    let files = before
        .complete(root, None, messages.iter())
        .await
        .inline
        .unwrap();
    assert_eq!(files.len(), 2);
    for file in files.iter() {
        assert_eq!(file.preview.is_some(), file.path == "a");
        assert_eq!(file.undo_fingerprint.is_some(), file.path == "a");
    }
}

#[tokio::test]
async fn net_edits_ignore_existing_changes_and_index_only_operations() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    for name in [
        "both",
        "untouched",
        "gone",
        "old name",
        "restored",
        "committed",
        "script",
    ] {
        fs::write(root.join(name), "base\n").unwrap();
    }
    save(root);
    fs::write(root.join("both"), "staged\n").unwrap();
    git(root, &["add", "both"]);
    fs::write(root.join("both"), "staged\nlocal\n").unwrap();
    fs::write(root.join("untouched"), "user\n").unwrap();
    fs::write(root.join("untracked"), "mine\n").unwrap();
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("committed"), "new\n").unwrap();
    save(root);
    fs::write(root.join("both"), "staged\n2\n").unwrap();
    fs::write(root.join("untracked"), "mine\nmore\n").unwrap();
    fs::write(root.join("script"), "one\ntwo\n").unwrap();
    fs::write(root.join("restored"), "intermediate").unwrap();
    fs::write(root.join("restored"), "base\n").unwrap();
    fs::remove_file(root.join("gone")).unwrap();
    fs::rename(root.join("old name"), root.join("新 文件")).unwrap();
    fs::write(root.join("empty"), "").unwrap();
    fs::write(root.join("bin"), [1, 0, 2]).unwrap();
    let index = fs::read(root.join(".git/index")).unwrap();
    let head = git(root, &["rev-parse", "HEAD"]);
    let changes = finish(root, before).await;
    assert_eq!(head, git(root, &["rev-parse", "HEAD"]));
    assert_eq!(index, fs::read(root.join(".git/index")).unwrap());
    let files = changes.inline.unwrap();
    assert_eq!(
        files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        [
            "bin",
            "both",
            "committed",
            "empty",
            "gone",
            "old name",
            "script",
            "untracked",
            "新 文件"
        ]
    );
    assert_eq!(files[1].lines, Some((1, 1)));
    assert_eq!(files[4].kind, ChangeKind::Deleted);
    assert_eq!(files[6].lines, Some((2, 1)));
    assert_eq!(files[7].lines, Some((1, 0)));
    assert_eq!(changes.uncounted, 1);
    assert!(files.iter().all(|f| f.preview.is_none()));
    let before = Baseline::start(root, None).await.unwrap();
    save(root);
    assert_eq!(finish(root, before).await.files, 0);
}

#[tokio::test]
async fn first_commit_scoped_to_subdirectory_and_ignored_paths_excluded() {
    let (_slot, repo) = repository().await;
    let root = repo.path().join("子目录");
    fs::create_dir(&root).unwrap();
    assert!(Baseline::start(&root, None).await.is_none());
    git(repo.path(), &["init", "-q"]);
    fs::write(root.join(".gitignore"), "hidden\n").unwrap();
    let before = Baseline::start(&root, None).await.unwrap();
    fs::write(repo.path().join("outside"), "excluded").unwrap();
    fs::write(root.join("hidden"), "excluded").unwrap();
    fs::write(root.join("a b"), "included").unwrap();
    save(repo.path());
    let result = finish(&root, before).await;
    assert_eq!(result.files, 1);
    assert_eq!(result.inline.unwrap()[0].path, "a b");
    let before = Baseline::start(&root, None).await.unwrap();
    fs::write(root.join("a b"), "new").unwrap();
    let result = finish(&root, before).await;
    assert_eq!(result.removed, 1);
}

#[tokio::test]
async fn previews_require_successful_tool_evidence_and_survive_replay() {
    let (_slot, dir) = repository().await;
    let root = dir.path().join("root");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    fs::write(root.join("a"), "secret\nold\n").unwrap();
    let session = Session::open(dir.path(), "history").await.unwrap();
    let before = Baseline::start(&root, None).await.unwrap();
    fs::write(root.join("a"), "secret\nnew\n").unwrap();
    let messages = [
        Message::assistant(vec![ContentBlock::tool_use(
            "id",
            "file_edit",
            serde_json::json!({"path":"./a","edit":[{"old_string":"old","new_string":"new"}]}),
        )]),
        Message::tool_result("id", "ok", false),
    ];
    let changes = before
        .complete(&root, Some(session.path().into()), messages.iter())
        .await;
    assert!(changes.inline.is_none());
    assert_eq!(changes.files, 1);
    let mut history = oven_agent::History::new();
    history.set_messages_with_records(vec![
        Record::Message {
            timestamp: 1,
            model: None,
            message: Message::user_text("test"),
        },
        Record::Message {
            timestamp: 2,
            model: None,
            message: Message::assistant_text("done"),
        },
        Record::TurnChanges(Arc::new(changes)),
    ]);
    session.append_records(&history.records()).await.unwrap();
    history.set_messages_with_records(session.load_records().await.unwrap());
    assert_eq!(history.records_from(1).len(), 2);
    fs::write(root.join("a"), "later").unwrap();
    let summary = &history.turn_changes()[&1];
    let files = changes::load(dir.path(), "history", summary).unwrap();
    assert_eq!(
        files[0].preview.as_deref(),
        Some("@@ -2 +2 @@\n-old\n+new\n")
    );
    let proof = changes::undo_fingerprint("secret\nnew\n", "secret\nold\n");
    assert_eq!(files[0].undo_fingerprint, Some(proof));
    let source = changes::Source::session(dir.path(), "history").unwrap();
    assert_eq!(
        source.manifest(summary).unwrap()[0].undo_fingerprint,
        Some(proof)
    );
    assert!(changes::load(dir.path(), "other", summary).is_none());
    let branch = session
        .branch(&root, 1, Some("done".into()))
        .await
        .unwrap()
        .unwrap();
    let asset = session
        .path()
        .with_extension("assets")
        .join("changes")
        .join(&summary.id);
    fs::remove_file(&asset).unwrap();
    assert!(changes::load(dir.path(), "history", summary).is_none());
    assert_eq!(
        changes::load(dir.path(), &branch, summary).unwrap()[0].path,
        "a"
    );
    fs::write(&asset, b"invalid").unwrap();
    assert!(changes::load(dir.path(), "history", summary).is_none());
    let before = Baseline::start(&root, None).await.unwrap();
    fs::write(root.join("a"), "new\n").unwrap();
    let changes = before.complete(&root, None, messages.iter()).await;
    assert!(changes.inline.unwrap()[0].preview.is_none());
}

#[cfg(unix)]
#[tokio::test]
async fn symlinks_never_expose_their_target() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    let before = Baseline::start(root, None).await.unwrap();
    std::os::unix::fs::symlink("/etc/hosts", root.join("link")).unwrap();
    let result = before.complete(root, None, std::iter::empty()).await;
    assert_eq!(result.files, 0);
    assert!(result.incomplete.is_some());
}

#[cfg(unix)]
async fn check_replaced_directory(link_before_turn: bool) {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.ignorecase", "true"]);
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/file"), "tracked\n").unwrap();
    fs::write(root.join("other"), "old\n").unwrap();
    save(root);
    fs::write(root.join(".gitignore"), "lib/\n").unwrap();
    save(root);
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("file"), "private\n").unwrap();
    let replace = || {
        fs::remove_file(root.join("lib/file")).unwrap();
        fs::remove_dir(root.join("lib")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.join("lib")).unwrap();
    };
    if link_before_turn {
        replace();
    }
    let before = Baseline::start(root, None).await.unwrap();
    if !link_before_turn {
        replace();
    }
    fs::write(root.join("other"), "new\n").unwrap();
    let result = before.complete(root, None, std::iter::empty()).await;
    assert!(matches!(
        result.incomplete,
        Some(oven_proto::Incomplete::Unreadable | oven_proto::Incomplete::Unsupported)
    ));
    let files = result.inline.unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].path, "other");
    assert_eq!(files[0].lines, Some((1, 1)));
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_tracked_directory_does_not_disable_baseline() {
    check_replaced_directory(true).await;
}

#[cfg(unix)]
#[tokio::test]
async fn symlinked_tracked_directory_does_not_drop_other_changes() {
    check_replaced_directory(false).await;
}

#[tokio::test]
async fn compare_clean_git_text_in_checkout_line_endings() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitattributes"), "note text eol=crlf\n").unwrap();
    fs::write(root.join("note"), "unchanged\r\nold\r\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("note"), "unchanged\r\nnew\r\n").unwrap();
    let changes = finish(root, before).await;
    assert_eq!((changes.added, changes.removed), (1, 1));
}

#[tokio::test]
async fn newly_visible_ignored_files_are_not_claimed_as_additions() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "local\n").unwrap();
    fs::write(root.join("local"), "already here").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join(".gitignore"), "").unwrap();
    let changes = before.complete(root, None, std::iter::empty()).await;
    assert_eq!(changes.files, 1);
    assert_eq!(changes.inline.unwrap()[0].path, ".gitignore");
    assert_eq!(
        changes.incomplete,
        Some(oven_proto::Incomplete::Unsupported)
    );
}

#[tokio::test]
#[ignore = "creates a temporary repository and measures turn boundaries"]
async fn bench_turn_changes() {
    use std::time::Instant;
    let (_slot, dir) = repository().await;
    let root = dir.path().join("repo");
    fs::create_dir(&root).unwrap();
    git(&root, &["init", "-q"]);
    for i in 0..1000 {
        fs::write(root.join(i.to_string()), "baseline\n").unwrap();
    }
    save(&root);
    for (dirty, ignored) in [(0, 0), (0, 5001), (1000, 0)] {
        if ignored > 0 {
            fs::write(root.join(".git/info/exclude"), "*.log\n").unwrap();
            for i in 0..ignored {
                fs::write(root.join(format!("{i}.log")), "").unwrap();
            }
        }
        if dirty > 0 {
            for i in 0..dirty {
                fs::write(root.join(i.to_string()), "local\n").unwrap();
            }
        }
        let mut start = vec![];
        let mut end = vec![];
        for _ in 0..11 {
            let now = Instant::now();
            let before = Baseline::start(&root, None).await.unwrap();
            let elapsed = now.elapsed();
            fs::write(root.join("0"), "after\n").unwrap();
            let now = Instant::now();
            let result = before
                .complete(
                    &root,
                    Some(dir.path().join("session.jsonl")),
                    std::iter::empty(),
                )
                .await;
            let finish = now.elapsed();
            assert_eq!(result.files, 1);
            start.push(elapsed);
            end.push(finish);
            fs::write(
                root.join("0"),
                if dirty == 0 { "baseline\n" } else { "local\n" },
            )
            .unwrap();
        }
        start.sort();
        end.sort();
        eprintln!(
            "dirty={dirty} ignored={ignored} median baseline={:?} finish={:?}",
            start[5], end[5]
        );
        for i in 0..ignored {
            fs::remove_file(root.join(format!("{i}.log"))).unwrap();
        }
    }
}

#[tokio::test]
async fn ignore_changes_only_hide_paths_already_ignored_at_start() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join(".gitignore"), "target/\nlocal\n").unwrap();
    fs::write(root.join("lib.rs"), "first\n").unwrap();
    assert_eq!(finish(root, before).await.files, 2);
    save(root);

    fs::create_dir(root.join("target")).unwrap();
    fs::write(root.join("target/hidden"), "existing\n").unwrap();
    fs::write(root.join("local"), "existing\n").unwrap();
    let before = Baseline::start(root, None).await.unwrap();
    git(root, &["add", "-f", "local", "target/hidden"]);
    let changes = before.complete(root, None, std::iter::empty()).await;
    assert_eq!(changes.files, 0);
    assert_eq!(
        changes.incomplete,
        Some(oven_proto::Incomplete::Unsupported)
    );

    fs::create_dir(root.join("doc")).unwrap();
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("doc/.gitignore"), "*.pdf\n").unwrap();
    fs::write(root.join("main.rs"), "second\n").unwrap();
    assert_eq!(finish(root, before).await.files, 2);
}

#[tokio::test]
async fn sparse_checkout_uses_the_effective_setting() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("a"), "first\n").unwrap();
    save(root);
    git(root, &["sparse-checkout", "init", "--cone"]);
    assert!(Baseline::start(root, None).await.is_none());
    git(root, &["sparse-checkout", "disable"]);
    fs::write(root.join(".git/info/sparse-checkout"), "/*\n").unwrap();
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("a"), "second\n").unwrap();
    assert_eq!(finish(root, before).await.files, 1);
}

#[tokio::test]
async fn clean_text_may_still_have_lf_before_the_first_checkout() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.autocrlf", "false"]);
    git(root, &["config", "core.filemode", "true"]);
    fs::write(root.join(".gitattributes"), "a text eol=crlf\nb -text\n").unwrap();
    fs::write(root.join("a"), "one\ntwo\nthree\n").unwrap();
    fs::write(root.join("b"), "raw\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("a"), "one\nTWO\nthree\n").unwrap();
    fs::write(root.join("b"), "raw\r\n").unwrap();
    let files = finish(root, before).await.inline.unwrap();
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|f| f.lines == Some((1, 1))));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(root.join("a"), "one\ntwo\nthree\n").unwrap();
        let before = Baseline::start(root, None).await.unwrap();
        fs::set_permissions(root.join("a"), fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(finish(root, before).await.files, 0);
    }
}

#[tokio::test]
async fn changing_attributes_does_not_reinterpret_the_starting_tree() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitattributes"), "a text eol=crlf\n").unwrap();
    fs::write(root.join("a"), "one\r\ntwo\r\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join(".gitattributes"), "a -text\n").unwrap();
    fs::write(root.join("a"), "one\r\nTWO\r\n").unwrap();
    save(root);
    let files = finish(root, before).await.inline.unwrap();
    assert_eq!(files[1].path, "a");
    assert_eq!(files[1].lines, Some((1, 1)));
}

#[tokio::test]
async fn clean_text_uses_autocrlf_from_the_start_of_the_turn() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.autocrlf", "True"]);
    fs::write(root.join("note"), "unchanged\nold\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    git(root, &["config", "core.autocrlf", "false"]);
    fs::write(root.join("note"), "unchanged\r\nnew\r\n").unwrap();
    let changes = finish(root, before).await;
    assert_eq!((changes.added, changes.removed), (1, 1));
}

#[tokio::test]
async fn uncommitted_attributes_apply_even_if_removed_mid_turn() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.autocrlf", "false"]);
    git(root, &["config", "core.filemode", "true"]);
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    let note = project.join("note");
    fs::write(&note, "one\ntwo\nthree\n").unwrap();
    save(root);
    fs::write(root.join(".gitattributes"), "project/note text eol=crlf\n").unwrap();
    fs::remove_file(&note).unwrap();
    git(root, &["checkout", "--", "project/note"]);
    assert_eq!(fs::read(&note).unwrap(), b"one\r\ntwo\r\nthree\r\n");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let before = Baseline::start(&project, None).await.unwrap();
        fs::set_permissions(&note, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(finish(&project, before).await.files, 0);
        fs::set_permissions(&note, fs::Permissions::from_mode(0o644)).unwrap();
    }
    let before = Baseline::start(&project, None).await.unwrap();
    fs::remove_file(root.join(".gitattributes")).unwrap();
    fs::write(&note, "one\r\nTWO\r\nthree\r\n").unwrap();
    let result = finish(&project, before).await;
    assert_eq!((result.files, result.added, result.removed), (1, 1, 1));
}

#[tokio::test]
async fn index_flags_cannot_hide_edits_or_reveal_preexisting_changes() {
    for (set, clear) in [
        ("--assume-unchanged", "--no-assume-unchanged"),
        ("--skip-worktree", "--no-skip-worktree"),
    ] {
        let (_slot, dir) = repository().await;
        let root = dir.path();
        git(root, &["init", "-q"]);
        fs::write(root.join("note"), "one\ntwo\n").unwrap();
        save(root);
        git(root, &["update-index", set, "note"]);
        let before = Baseline::start(root, None).await.unwrap();
        fs::write(root.join("note"), "one\nnew\n").unwrap();
        let changes = finish(root, before).await;
        assert_eq!(
            (changes.files, changes.added, changes.removed),
            (1, 1, 1),
            "{set}"
        );
        let before = Baseline::start(root, None).await.unwrap();
        git(root, &["update-index", clear, "note"]);
        assert_eq!(finish(root, before).await.files, 0);
        git(root, &["checkout", "--", "note"]);
        let before = Baseline::start(root, None).await.unwrap();
        git(root, &["update-index", set, "note"]);
        fs::write(root.join("note"), "changed again\n").unwrap();
        assert_eq!(finish(root, before).await.files, 1);
    }
}

#[tokio::test]
async fn case_only_renames_count_both_paths_even_after_commit() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/name"), "one\ntwo\n").unwrap();
    save(root);
    for (from, to, commit) in [("lib/name", "lib/NAME", false), ("lib", "Lib", true)] {
        let before = Baseline::start(root, None).await.unwrap();
        git(root, &["mv", from, "temp"]);
        git(root, &["mv", "temp", to]);
        if commit {
            save(root);
        }
        let changes = finish(root, before).await;
        assert_eq!((changes.files, changes.added, changes.removed), (2, 2, 2));
        let files = changes.inline.unwrap();
        assert_eq!(files[0].kind, ChangeKind::Added);
        assert_eq!(files[1].kind, ChangeKind::Deleted);
        let before = Baseline::start(root, None).await.unwrap();
        assert_eq!(finish(root, before).await.files, 0);
        if !commit {
            save(root);
        }
    }
}

#[tokio::test]
async fn file_directory_swaps_count_regular_files_on_both_sides() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    let item = root.join("item");
    fs::write(&item, "one\ntwo\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::remove_file(&item).unwrap();
    fs::create_dir(&item).unwrap();
    fs::write(item.join("child"), "new\n").unwrap();
    let changes = finish(root, before).await;
    assert_eq!((changes.files, changes.added, changes.removed), (2, 1, 2));
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::remove_file(item.join("child")).unwrap();
    fs::remove_dir(&item).unwrap();
    fs::write(&item, "one\ntwo\n").unwrap();
    save(root);
    let changes = finish(root, before).await;
    assert_eq!((changes.files, changes.added, changes.removed), (2, 2, 1));
}

#[tokio::test]
async fn ignored_names_do_not_use_the_candidate_budget() {
    let (_slot, dir) = repository().await;
    let root = dir.path();
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    fs::write(root.join("note"), "old\n").unwrap();
    save(root);
    for i in 0..=super::MAX_PATHS {
        fs::write(root.join(format!("{i:05}.log")), "").unwrap();
    }
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("note"), "new\n").unwrap();
    fs::write(root.join("added"), "first\n").unwrap();
    let result = finish(root, before).await;
    assert_eq!((result.files, result.added, result.removed), (2, 2, 1));
    let before = Baseline::start(root, None).await.unwrap();
    git(root, &["add", "-f", "05000.log"]);
    let result = before.complete(root, None, std::iter::empty()).await;
    assert_eq!(result.files, 0);
    assert!(result.incomplete.is_some());
}

#[tokio::test]
async fn undo_requires_the_entire_original_file_and_preserves_checkout_bytes() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitattributes"), "*.txt text eol=crlf\n").unwrap();
    let original = "let x = 1;\r\nlet y = 3;\r\n";
    let modified = "let x = 2;\r\nlet y = 4;\r\n";
    fs::write(root.join("ok.txt"), original).unwrap();
    fs::write(root.join("mixed.txt"), "a=1\r\nb=2\r\nc=0\r\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("ok.txt"), modified).unwrap();
    // A script restored a and changed c. Reversing the only surviving "2"
    // would silently rewrite b even though it was never touched.
    fs::write(root.join("mixed.txt"), "a=1\r\nb=2\r\nc=3\r\n").unwrap();
    let mut messages = vec![];
    for (id, path, old, new) in [
        ("a", "mixed.txt", "1", "2"),
        ("b", "ok.txt", "1", "2"),
        ("c", "./ok.txt", "3", "4"),
    ] {
        messages.push(Message::assistant(vec![ContentBlock::tool_use(
            id,
            "file_edit",
            serde_json::json!({"path":path,"edit":[{"old_string":old,"new_string":new}]}),
        )]));
        messages.push(Message::tool_result(id, "ok", false));
    }
    let result = before.complete(root, None, messages.iter()).await;
    assert_eq!(result.incomplete, None);
    let files = result.inline.unwrap();
    assert_eq!(files[0].path, "mixed.txt");
    assert_eq!(files[0].lines, Some((1, 1)));
    assert!(files[0].undo_fingerprint.is_none());
    assert_eq!(files[1].path, "ok.txt");
    assert!(files[1].preview.is_none());
    assert_eq!(
        files[1].undo_fingerprint,
        Some(changes::undo_fingerprint(modified, original))
    );
}

#[tokio::test]
async fn ignored_workspace_root_cannot_turn_existing_files_into_additions() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "project/\n").unwrap();
    save(root);
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    fs::write(project.join("old"), "already here\n").unwrap();
    let before = Baseline::start(&project, None).await.unwrap();
    git(root, &["add", "-f", "project/old"]);
    let result = before.complete(&project, None, std::iter::empty()).await;
    assert_eq!(result.files, 0);
    assert_eq!(result.incomplete, Some(oven_proto::Incomplete::Unsupported));
}

#[tokio::test]
async fn unstaged_case_only_renames_detect_actual_names_at_both_ends() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.ignorecase", "true"]);
    fs::create_dir(root.join("lib")).unwrap();
    fs::write(root.join("lib/name"), "one\ntwo\n").unwrap();
    fs::write(root.join(".gitignore"), "*.LOG\n").unwrap();
    save(root);
    for (from, to, old, new) in [
        ("lib/name", "lib/NAME", "lib/name", "lib/NAME"),
        ("lib", "Lib", "lib/NAME", "Lib/NAME"),
        ("Lib", "lib", "Lib/NAME", "lib/NAME"),
        ("lib/NAME", "lib/name", "lib/NAME", "lib/name"),
    ] {
        let before = Baseline::start(root, None).await.unwrap();
        fs::rename(root.join(from), root.join(to)).unwrap();
        fs::write(root.join("ignored.log"), "invisible").unwrap();
        let changes = finish(root, before).await;
        assert_eq!((changes.files, changes.added, changes.removed), (2, 2, 2));
        let files = changes.inline.unwrap();
        assert!(
            files
                .iter()
                .any(|f| f.path == old && f.kind == ChangeKind::Deleted)
        );
        assert!(
            files
                .iter()
                .any(|f| f.path == new && f.kind == ChangeKind::Added)
        );
        let before = Baseline::start(root, None).await.unwrap();
        assert_eq!(finish(root, before).await.files, 0);
    }
}

#[tokio::test]
async fn tracked_case_rename_survives_ignore_rules_and_index_only_updates() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.ignorecase", "true"]);
    fs::write(root.join("a.txt"), "one\n").unwrap();
    save(root);
    fs::write(root.join(".gitignore"), "*.txt\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::rename(root.join("a.txt"), root.join("A.txt")).unwrap();
    fs::write(root.join("untracked.txt"), "ignored\n").unwrap();
    let changes = finish(root, before).await;
    let files = changes.inline.as_deref().unwrap_or_default();
    assert_eq!(files.len(), 2);
    assert_eq!(
        (&*files[0].path, files[0].kind),
        ("A.txt", ChangeKind::Added)
    );
    assert_eq!(
        (&*files[1].path, files[1].kind),
        ("a.txt", ChangeKind::Deleted)
    );

    let before = Baseline::start(root, None).await.unwrap();
    // Use an intermediate name to update the index on case-insensitive disks.
    if root.join("a.txt").exists() {
        git(root, &["mv", "a.txt", "tmp"]);
        git(root, &["mv", "tmp", "A.txt"]);
    } else {
        git(root, &["add", "-u"]);
        git(root, &["add", "-f", "A.txt"]);
    }
    assert_eq!(finish(root, before).await.files, 0);
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn case_renames_compare_directory_entries_using_git_precomposition() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.precomposeunicode", "true"]);
    fs::write(root.join("e\u{301}a"), "one\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::rename(root.join("e\u{301}a"), root.join("e\u{301}A")).unwrap();
    let changes = finish(root, before).await;
    let files = changes.inline.unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!((&*files[0].path, files[0].kind), ("éA", ChangeKind::Added));
    assert_eq!(
        (&*files[1].path, files[1].kind),
        ("éa", ChangeKind::Deleted)
    );
    let before = Baseline::start(root, None).await.unwrap();
    assert_eq!(finish(root, before).await.files, 0);
}

#[tokio::test]
async fn negated_ignore_rule_cannot_hide_the_new_spelling_of_a_tracked_file() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.ignorecase", "true"]);
    fs::write(root.join(".gitignore"), "*.txt\n!a.txt\n").unwrap();
    fs::write(root.join("a.txt"), "one\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::rename(root.join("a.txt"), root.join("A.txt")).unwrap();
    fs::write(root.join("ignored.txt"), "untracked\n").unwrap();
    let files = finish(root, before).await.inline.unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(
        (files[0].path.as_str(), files[0].kind),
        ("A.txt", ChangeKind::Added)
    );
    assert_eq!(
        (files[1].path.as_str(), files[1].kind),
        ("a.txt", ChangeKind::Deleted)
    );
    let before = Baseline::start(root, None).await.unwrap();
    assert_eq!(finish(root, before).await.files, 0);
}

#[tokio::test]
async fn unicode_case_renames_use_case_folding_and_keep_exact_spellings() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.ignorecase", "true"]);
    let pairs = [("AΣ", "Aσ"), ("Σ", "ς"), ("ſ", "S"), ("É", "é")];
    for (from, _) in pairs {
        fs::write(root.join(from), "one\n").unwrap();
    }
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    for (from, to) in pairs {
        fs::rename(root.join(from), root.join(to)).unwrap();
    }
    let files = finish(root, before).await.inline.unwrap();
    assert_eq!(files.len(), 2 * pairs.len());
    for (from, to) in pairs {
        assert!(
            files
                .iter()
                .any(|f| f.path == from && f.kind == ChangeKind::Deleted)
        );
        assert!(
            files
                .iter()
                .any(|f| f.path == to && f.kind == ChangeKind::Added)
        );
    }
    let before = Baseline::start(root, None).await.unwrap();
    assert_eq!(finish(root, before).await.files, 0);
}

#[tokio::test]
async fn tracked_case_rename_inside_an_ignored_directory_excludes_untracked_siblings() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.ignorecase", "true"]);
    fs::create_dir_all(root.join("lib/sub")).unwrap();
    fs::write(root.join("lib/sub/tracked"), "one\n").unwrap();
    save(root);
    fs::write(root.join(".gitignore"), "[Ll]ib/\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::rename(root.join("lib"), root.join("Lib")).unwrap();
    fs::rename(root.join("Lib/sub/tracked"), root.join("Lib/sub/TRACKED")).unwrap();
    fs::write(root.join("Lib/sub/ignored"), "untracked\n").unwrap();
    let files = finish(root, before).await.inline.unwrap();
    assert_eq!(files.len(), 2);
    assert_eq!(files[0].path, "Lib/sub/TRACKED");
    assert_eq!(files[1].path, "lib/sub/tracked");
}

#[tokio::test]
async fn case_only_directory_rename_with_thousands_of_ignored_siblings() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    fs::write(root.join(".gitignore"), "*.log\n").unwrap();
    let lib = root.join("lib");
    fs::create_dir(&lib).unwrap();
    for i in 0..420 {
        fs::write(lib.join(format!("fs{i}")), "one\n").unwrap();
    }
    save(root);
    for i in 0..=super::MAX_PATHS {
        fs::write(lib.join(format!("{i:05}.log")), "").unwrap();
    }
    let before = Baseline::start(root, None).await.unwrap();
    git(root, &["mv", "lib", "tmp"]);
    git(root, &["mv", "tmp", "Lib"]);
    let start = std::time::Instant::now();
    let result = finish(root, before).await;
    eprintln!("case-only directory rename took {:?}", start.elapsed());
    assert_eq!(
        (result.files, result.added, result.removed),
        (840, 420, 420)
    );
}

#[tokio::test]
async fn undo_rechecks_auto_conversion_on_the_draft_itself() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.autocrlf", "false"]);
    fs::write(root.join(".gitattributes"), "* text=auto\nforced text\n").unwrap();
    for name in ["auto", "forced"] {
        fs::write(root.join(name), "x\ry\nz\n").unwrap();
    }
    fs::write(root.join("reverse"), "xy\nz\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    let mut messages = Vec::new();
    let current = "xy\r\nz\r\n";
    let draft = "x\ry\r\nz\r\n";
    for (path, old, new, content) in [
        ("auto", "x\ry", "xy", current),
        ("forced", "x\ry", "xy", current),
        // The checkout is binary here, but the reverse edit restores text.
        ("reverse", "xy", "x\ry", draft),
    ] {
        messages.push(Message::assistant(vec![ContentBlock::tool_use(
            path,
            "file_edit",
            serde_json::json!({"path":path,"edit":[{"old_string":old,"new_string":new}]}),
        )]));
        messages.push(Message::tool_result(path, "ok", false));
        fs::write(root.join(path), content).unwrap();
    }
    let result = before.complete(root, None, messages.iter()).await;
    assert_eq!(result.incomplete, None);
    let files = result.inline.unwrap();
    assert_eq!(files.len(), 3);
    for path in ["auto", "forced"] {
        fs::write(root.join(path), draft).unwrap();
    }
    fs::write(root.join("reverse"), current).unwrap();
    assert_eq!(git(root, &["diff", "--name-only"]), b"auto\n");
    assert_eq!(files[0].undo_fingerprint, None);
    assert_eq!(
        files[1].undo_fingerprint,
        Some(changes::undo_fingerprint(current, draft))
    );
    assert_eq!(
        files[2].undo_fingerprint,
        Some(changes::undo_fingerprint(draft, current))
    );
}

#[tokio::test]
async fn lone_cr_stays_in_one_line_for_counts_and_preview_evidence() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.autocrlf", "false"]);
    fs::write(root.join(".gitattributes"), "note text=auto\n").unwrap();
    fs::write(root.join("note"), "x\ry\nz\n").unwrap();
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("note"), "xy\r\nz\r\n").unwrap();
    let messages = [
        Message::assistant(vec![ContentBlock::tool_use(
            "e",
            "file_edit",
            serde_json::json!({"path":"note","edit":[{"old_string":"x\ry","new_string":"xy"}]}),
        )]),
        Message::tool_result("e", "ok", false),
    ];
    let result = before.complete(root, None, messages.iter()).await;
    assert_eq!(git(root, &["diff", "--numstat"]), b"1\t1\tnote\n");
    assert_eq!((result.files, result.added, result.removed), (1, 1, 1));
    let files = result.inline.unwrap();
    let preview = files[0].preview.as_deref().unwrap();
    assert!(preview.contains("-x\ry\n+xy\n"), "{preview:?}");
    assert!(!preview.contains('z'));
}

#[tokio::test]
async fn final_lone_cr_does_not_join_two_preview_records() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    fs::write(root.join("note"), "old\r").unwrap();
    let before = Baseline::start(root, None).await.unwrap();
    fs::write(root.join("note"), "new").unwrap();
    let messages = [
        Message::assistant(vec![ContentBlock::tool_use(
            "e",
            "file_edit",
            serde_json::json!({"path":"note","edit":[{"old_string":"old\r","new_string":"new"}]}),
        )]),
        Message::tool_result("e", "ok", false),
    ];
    let result = before.complete(root, None, messages.iter()).await;
    assert_eq!((result.files, result.added, result.removed), (1, 1, 1));
    let files = result.inline.unwrap();
    assert_eq!(
        files[0].preview.as_deref(),
        Some(
            "@@ -1 +1 @@\n-old\r\n\\ No newline at end of file\n+new\n\\ No newline at end of file\n"
        )
    );
}

#[tokio::test]
async fn automatic_eol_conversion_respects_binary_content_unlike_forced_text() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.autocrlf", "input"]);
    fs::write(
        root.join(".gitattributes"),
        "a text=auto\nb text\nc crlf=auto\n",
    )
    .unwrap();
    for name in ["a", "b", "c", "d"] {
        fs::write(root.join(name), b"one\rtwo\nthree\n").unwrap();
    }
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    for name in ["a", "b", "c", "d"] {
        fs::write(root.join(name), b"one\rtwo\r\nthree\r\n").unwrap();
    }
    assert_eq!(
        git(root, &["diff", "--numstat"]),
        b"2\t2\ta\n2\t2\tc\n2\t2\td\n"
    );
    let changes = finish(root, before).await;
    assert_eq!((changes.files, changes.added, changes.removed), (3, 6, 6));
    let files = changes.inline.unwrap();
    assert_eq!(
        files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["a", "c", "d"]
    );
}

#[tokio::test]
async fn automatic_conversion_checks_the_entire_file_across_crlf_boundaries() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.autocrlf", "false"]);
    fs::write(root.join(".gitattributes"), "* text=auto\n").unwrap();
    let prefix = "x".repeat(32767);
    let cases = [
        ("split", ""),
        ("late-cr", "\r"),
        ("late-nul", "\0"),
        ("control", "\x01"),
    ];
    for (name, suffix) in cases {
        let body = if name == "control" { "short" } else { &prefix };
        fs::write(root.join(name), format!("{body}\n{suffix}")).unwrap();
    }
    save(root);
    let before = Baseline::start(root, None).await.unwrap();
    for (name, suffix) in cases {
        let body = if name == "control" { "short" } else { &prefix };
        fs::write(root.join(name), format!("{body}\r\n{suffix}")).unwrap();
    }
    let files = finish(root, before).await.inline.unwrap();
    assert_eq!(
        files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["control", "late-cr", "late-nul"]
    );
}

#[tokio::test]
async fn legacy_crlf_attributes_respect_text_precedence_and_raw_bytes() {
    let (_slot, repo) = repository().await;
    let root = repo.path();
    git(root, &["init", "-q"]);
    git(root, &["config", "core.filemode", "true"]);
    git(root, &["config", "core.autocrlf", "false"]);
    fs::write(
        root.join(".gitattributes"),
        "a crlf\nb crlf=input\nc -crlf\nd crlf -text\ne text -crlf\n",
    )
    .unwrap();
    let paths = ["a", "b", "c", "d", "e"];
    for name in paths {
        fs::write(root.join(name), "one\r\ntwo\r\n").unwrap();
    }
    save(root);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let before = Baseline::start(root, None).await.unwrap();
        for name in paths {
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(finish(root, before).await.files, 0);
        for name in paths {
            fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o644)).unwrap();
        }
    }
    let before = Baseline::start(root, None).await.unwrap();
    for name in paths {
        fs::write(root.join(name), "one\r\nNEW\r\n").unwrap();
    }
    let changes = finish(root, before).await;
    assert_eq!((changes.files, changes.added, changes.removed), (5, 5, 5));
}
