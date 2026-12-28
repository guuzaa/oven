//! Restricted operations never resolve a path and then reopen it by absolute name.
use crate::{Operation, Workspace, workspace::field};
use oven_sandbox::files::{Expected, Root, digest, file_id};
use serde_json::{Value, json};
use std::{
    io::{BufReader, Read},
    path::Path,
    time::Duration,
};
use tokio_util::sync::CancellationToken;

fn error(e: std::io::Error) -> String {
    format!("workspace: {e}")
}

// Backend diagnostics can include host paths and platform internals. Return
// only actionable outcomes, including any partial file publication.
fn command_error(reason: String) -> String {
    let message = reason.strip_prefix("MXC: ").unwrap_or(&reason);
    let message = message.strip_prefix("MXC ").unwrap_or(message);
    if message == "cancelled"
        || [
            "command timed out after ",
            "workspace exceeds ",
            "output includes protected ",
            "publication conflict: ",
            "unsafe or existing destination: ",
            "published ",
            "preview does not publish ",
        ]
        .iter()
        .any(|prefix| message.starts_with(prefix))
    {
        return message.to_owned();
    }
    "Workspace command failed. Check for partial changes before retrying.".into()
}

impl Workspace {
    pub(crate) async fn guarded(
        &self,
        op: Operation,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let root = self.boundary.clone()?;
        if op == Operation::Run {
            let ms = args["timeout_ms"]
                .as_u64()
                .filter(|v| (1..=86_400_000).contains(v))
                .ok_or("invalid timeout_secs")?;
            let result = oven_sandbox::run(
                root,
                field(args, "command")?.to_owned(),
                Duration::from_millis(ms),
                cancel,
            )
            .await
            .map_err(command_error)?;
            let mut stderr = crate::decode_command_output(&result.stderr);
            if result.truncated {
                stderr.push_str("\n[command output truncated]");
            }
            return Ok(
                json!({"code":result.code,"stdout":crate::decode_command_output(&result.stdout),"stderr":stderr,"truncated":result.truncated}),
            );
        }
        let args = args.clone();
        let token = cancel.child_token();
        let _on_drop = token.clone().drop_guard();
        let budget = self.scan_budget.clone();
        tokio::task::spawn_blocking(move || {
            if token.is_cancelled() {
                return Err("cancelled".into());
            }
            if matches!(op, Operation::Glob | Operation::Grep) {
                return crate::search::guarded(&root, op, &args, budget.as_deref(), &token);
            }
            file(&root, op, &args, &token)
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

fn file(
    root: &Root,
    op: Operation,
    args: &Value,
    cancel: &CancellationToken,
) -> Result<Value, String> {
    let rel = field(args, "path")?.trim();
    if rel.is_empty() {
        return Err("missing path".into());
    }
    let path = Path::new(rel);
    let display = crate::display_path(root.path().join(path));
    match op {
        Operation::Stat => {
            let m = root.metadata(path).map_err(error)?;
            Ok(json!({"bytes":m.len(),"is_file":m.is_file(),"is_dir":m.is_dir()}))
        }
        Operation::List => {
            let listing = root.list(path, false, cancel).map_err(error)?;
            let limit = args["limit"].as_u64().unwrap_or(100) as usize;
            let typed = args["with_types"] == true;
            let truncated = listing.entries.len() > limit;
            let mut items = Vec::new();
            for item in listing.entries.into_iter().take(limit) {
                let name = item.relative.file_name().unwrap().to_string_lossy();
                let entry = if typed {
                    let relative = item.relative.strip_prefix(".").unwrap_or(&item.relative);
                    json!({
                        "name": name,
                        "path": crate::display_path(relative),
                        "is_file": !item.directory,
                        "is_dir": item.directory,
                        "is_symlink": false,
                    })
                } else {
                    json!(name)
                };
                items.push(entry);
            }
            items.sort_by(|a, b| {
                if typed {
                    a["name"].as_str().cmp(&b["name"].as_str())
                } else {
                    a.as_str().cmp(&b.as_str())
                }
            });
            if typed {
                Ok(json!({"entries":items,"truncated":truncated,"omitted":listing.omitted}))
            } else {
                Ok(json!(items))
            }
        }
        Operation::Read => crate::read_range::read_range(
            BufReader::new(
                root.open(path)
                    .map_err(|e| format!("{rel}: {}", error(e)))?,
            ),
            rel,
            args,
            cancel,
        ),
        Operation::Snapshot => {
            let input = root.open(path).map_err(error)?;
            let id = file_id(&input).map_err(error)?;
            let max = args["max_bytes"]
                .as_u64()
                .unwrap_or(64 * 1024 * 1024)
                .min(64 * 1024 * 1024);
            if args["max_bytes"].is_number()
                && input.metadata().map_err(error)?.permissions().readonly()
            {
                return Err("read-only file".into());
            }
            let mut text = String::new();
            input
                .take(max + 1)
                .read_to_string(&mut text)
                .map_err(error)?;
            if text.len() as u64 > max || text.contains('\0') {
                return Err("oversized or binary file".into());
            }
            Ok(
                json!({"path":display,"version":digest(text.as_bytes()),"content":text,"identity":id}),
            )
        }
        Operation::Write => {
            let bytes = field(args, "content")?.as_bytes();
            let expected = Expected {
                version: args
                    .get("expected_version")
                    .map(|v| v.as_str().ok_or("invalid expected_version"))
                    .transpose()?,
                identity: args["expected_identity"].as_str(),
                create: args["create_new"] == true,
                executable: false,
            };
            root.write(path, bytes, expected, cancel).map_err(error)?;
            Ok(json!({"path":display,"bytes":bytes.len()}))
        }
        _ => Err("unsupported restricted operation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn command_errors_keep_actionable_results_without_platform_diagnostics() {
        assert_eq!(
            command_error("MXC command timed out after 500 ms".into()),
            "command timed out after 500 ms"
        );
        assert_eq!(
            command_error("MXC: MXC published 1/3 files; stopped at a.txt: denied".into()),
            "published 1/3 files; stopped at a.txt: denied"
        );
        let error = command_error("MXC: failed to start internal runtime /private/path".into());
        assert!(!error.contains("MXC") && !error.contains("private/path"));
    }

    #[tokio::test]
    async fn nested_secrets_are_excluded_before_reads_scans_and_writes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        for name in [
            ".git/config",
            "worktree/.git",
            "worktree-meta/HEAD",
            "worktree-meta/commondir",
            "traces/runs/012345abcdef.lock",
            "traces/012345ABCDEF.jsonl",
            "traces/runs/abcdef123456.pending",
            ".oven/runtime/hook",
            ".oven.toml",
            "sub/.env.local",
            "sub/private.pem",
            "sub/.AWS/credentials",
            "sub/id_ed25519",
        ] {
            let path = root.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "secret_marker").unwrap();
        }
        fs::write(root.join("sub/safe"), "ordinary_marker").unwrap();
        fs::hard_link(root.join("sub/.env.local"), root.join("hard")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("sub/.env.local", root.join("alias")).unwrap();
        let ws = Workspace::new(root);
        let token = CancellationToken::new();
        for name in [
            ".git/config",
            "worktree/.git",
            "worktree-meta/HEAD",
            "worktree-meta/commondir",
            "traces/runs/012345abcdef.lock",
            "traces/012345ABCDEF.jsonl",
            "traces/runs/abcdef123456.pending",
            ".oven/runtime/hook",
            ".oven.toml",
            "sub/.env.local",
            "sub/private.pem",
            "sub/.AWS/credentials",
            "sub/id_ed25519",
            "hard",
            "../outside",
            "alias",
        ] {
            for op in [
                Operation::Read,
                Operation::Snapshot,
                Operation::Stat,
                Operation::Write,
            ] {
                let args = json!({"path":name,"content":"replaced"});
                #[cfg(not(unix))]
                if name == "alias" {
                    continue;
                }
                assert!(
                    ws.guarded(op, &args, &token).await.is_err(),
                    "{op:?} {name}"
                );
            }
        }
        for op in [Operation::Grep, Operation::Glob] {
            let pattern = if op == Operation::Grep {
                "marker"
            } else {
                "**/*"
            };
            let result = ws
                .guarded(
                    op,
                    &json!({"pattern":pattern,"line_bytes":256,"limit":10}),
                    &token,
                )
                .await
                .unwrap();
            assert_eq!(result["matches"].as_array().unwrap().len(), 1, "{result}");
            assert!(!result.to_string().contains("secret"));
            assert!(result["omitted"].as_u64().unwrap() > 0);
        }
        let items = ws
            .guarded(
                Operation::List,
                &json!({"path":"sub","with_types":true}),
                &token,
            )
            .await
            .unwrap();
        assert_eq!(items["entries"].as_array().unwrap().len(), 1);
        assert_eq!(
            fs::read(root.join("sub/.env.local")).unwrap(),
            b"secret_marker"
        );
    }

    #[tokio::test]
    async fn edits_reopen_the_original_file_and_reject_link_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let ws = Workspace::new(root);
        let token = CancellationToken::new();
        let args = json!({"path":"src/regular","content":"before","create_new":true});
        ws.guarded(Operation::Write, &args, &token).await.unwrap();
        assert!(ws.guarded(Operation::Write, &args, &token).await.is_err());
        let snapshot = ws
            .guarded(Operation::Snapshot, &args, &token)
            .await
            .unwrap();
        let update = json!({"path":"src/regular","content":"after","expected_version":snapshot["version"],"expected_identity":snapshot["identity"]});
        ws.guarded(Operation::Write, &update, &token).await.unwrap();
        assert!(ws.guarded(Operation::Write, &update, &token).await.is_err());
        let target = root.join("src/regular");
        assert_eq!(fs::read(&target).unwrap(), b"after");
        fs::rename(root.join("src"), root.join(".oven")).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(".oven", root.join("src")).unwrap();
        #[cfg(windows)]
        assert!(
            std::process::Command::new("cmd.exe")
                .current_dir(root)
                .args(["/d", "/c", "mklink", "/J", "src", ".oven"])
                .status()
                .unwrap()
                .success()
        );
        let args = json!({"path":"src/regular","content":"bad"});
        assert!(ws.guarded(Operation::Write, &args, &token).await.is_err());
        assert!(ws.guarded(Operation::Read, &args, &token).await.is_err());
        assert_eq!(fs::read(&target).unwrap(), b"after");
    }
}
