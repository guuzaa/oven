use super::{Workspace, workspace::field};
use crate::{
    matching::{GlobMatcher, Regex, compile_glob, compile_regex},
    walk_dir_stream,
};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
use tokio::io::AsyncReadExt;
use tokio_util::sync::CancellationToken;
impl Workspace {
    pub(super) async fn glob(
        &self,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let limit = number(args, "limit")?;
        let pattern = field(args, "pattern")?;
        let matcher =
            compile_glob(pattern).map_err(|e| format!("glob: invalid pattern {pattern:?}: {e}"))?;

        let base_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(".");
        let base = self.resolve(base_str).await?;
        let is_dir = tokio::fs::metadata(&base)
            .await
            .is_ok_and(|meta| meta.is_dir());
        if !is_dir {
            return Err(format!(
                "glob: not a directory: {}",
                crate::display_path(&base)
            ));
        }

        let mut hits = Vec::new();
        let mut truncated = false;
        let mut entries = walk_dir_stream(&base);
        while let Some(entry) = entries.recv().await {
            if cancel.is_cancelled() {
                return Err("cancelled".into());
            }
            let entry = entry.map_err(|e| format!("glob: walk: {e}"))?;
            if entry.is_file()
                && let Ok(rel) = entry.path().strip_prefix(&base)
                && matcher.is_match(rel)
            {
                if hits.len() == limit {
                    truncated = true;
                    break;
                }
                let full = entry.path().strip_prefix(&self.root).unwrap_or(rel);
                hits.push(crate::display_path(full));
            }
        }
        Ok(json!({"matches":hits,"limit":limit,"truncated":truncated}))
    }
    pub(super) async fn grep(
        &self,
        args: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        let limit = number(args, "limit")?;
        let bounds = (
            limit,
            number(args, "line_bytes")?,
            self.scan_budget.as_deref(),
            cancel,
        );
        let pattern = field(args, "pattern")?;
        let re = compile_regex(
            pattern,
            args.get("case_insensitive")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false),
        )
        .map_err(|e| format!("grep: invalid regex {pattern:?}: {e}"))?;

        let include = args
            .get("include")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|p| {
                compile_glob(p).map_err(|e| format!("grep: invalid include pattern {p:?}: {e}"))
            })
            .transpose()?;

        let base_str = args
            .get("path")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(".");
        let base = self.resolve(base_str).await?;
        let meta = match tokio::fs::metadata(&base).await {
            Ok(meta) => meta,
            Err(_) => {
                return Err(format!("grep: not found: {}", crate::display_path(&base)));
            }
        };

        let mut out = Vec::new();
        if meta.is_file() {
            let rel = base.strip_prefix(&self.root).unwrap_or(&base);
            scan_file(&base, rel, &re, include.as_ref(), &mut out, bounds).await?;
        } else {
            let mut entries = walk_dir_stream(&base);
            while let Some(entry) = entries.recv().await {
                if out.len() >= limit {
                    break;
                }
                if cancel.is_cancelled() {
                    return Err("cancelled".into());
                }
                let entry = entry.map_err(|e| format!("grep: walk: {e}"))?;
                if entry.is_file() {
                    let full = entry.path();
                    let rel = full.strip_prefix(&self.root).unwrap_or(full);
                    scan_file(full, rel, &re, include.as_ref(), &mut out, bounds).await?;
                }
            }
        }

        Ok(
            json!({"matches":out,"limit":limit,"truncated":out.len()>=limit || out.iter().any(|h|h.clipped)}),
        )
    }
}
fn number(args: &Value, key: &str) -> Result<usize, String> {
    args[key]
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .ok_or_else(|| format!("invalid {key}"))
}
#[derive(serde::Serialize)]
struct Hit {
    path: String,
    line: usize,
    text: String,
    #[serde(skip)]
    clipped: bool,
}

async fn scan_file(
    full: &Path,
    rel: &Path,
    re: &Regex,
    include: Option<&GlobMatcher>,
    out: &mut Vec<Hit>,
    (limit, max_line_len, budget, cancel): (usize, usize, Option<&AtomicU64>, &CancellationToken),
) -> Result<(), String> {
    if let Some(m) = include
        && let Some(name) = full.file_name()
        && !m.is_match(Path::new(name))
    {
        return Ok(());
    }
    let error = |e| format!("grep: read {}: {}", crate::display_path(full), e);
    let bytes = if let Some(remaining) = budget {
        let meta = tokio::fs::metadata(full).await.map_err(error)?;
        let len = meta.len();
        if !meta.is_file()
            || len > 8 * 1024 * 1024
            || remaining
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(len))
                .is_err()
        {
            return Err("PTC search file or scan limit exceeded".into());
        }
        let mut bytes = Vec::new();
        tokio::fs::File::open(full)
            .await
            .map_err(error)?
            .take(len + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(error)?;
        if bytes.len() as u64 != len {
            return Err("file changed during search".into());
        }
        bytes
    } else {
        tokio::fs::read(full).await.map_err(error)?
    };
    if bytes.contains(&0) {
        return Ok(());
    }
    let content = String::from_utf8_lossy(&bytes);
    for (idx, line) in content.lines().enumerate() {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        if out.len() >= limit {
            return Ok(());
        }
        if re.is_match(line) {
            let trimmed = if line.len() > max_line_len {
                let end = line.floor_char_boundary(max_line_len);
                format!("{}…", &line[..end])
            } else {
                line.to_string()
            };
            out.push(Hit {
                path: crate::display_path(rel),
                line: idx + 1,
                text: trimmed,
                clipped: line.len() > max_line_len,
            });
        }
    }
    Ok(())
}
