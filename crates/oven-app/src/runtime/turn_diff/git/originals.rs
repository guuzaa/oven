//! Read only the blobs needed for clean paths, with a combined byte ceiling.
use super::super::snapshot::{Budget, Content, Eol, Files};
use super::{MAX_BLOBS, MAX_OUTPUT, Status, invalid, run};
use oven_proto::Incomplete;
use std::{collections::BTreeMap, io, path::Path};

struct Blob {
    path: String,
    conversion: Eol,
    size: usize,
}

impl Status {
    pub(in super::super) async fn originals(
        &self,
        root: &Path,
        paths: &[&str],
        budget: &mut Budget,
    ) -> io::Result<(Files, BTreeMap<String, Eol>)> {
        let mut normalize = BTreeMap::new();
        let Some(head) = &self.head else {
            let mut missing = paths
                .iter()
                .map(|&p| (p.to_owned(), Content::Missing))
                .collect();
            self.ignored.mask_additions(&mut missing);
            return Ok((missing, normalize));
        };
        if paths.is_empty() {
            return Ok((Files::new(), normalize));
        }
        let mut queries = Vec::new();
        for path in paths {
            queries.extend_from_slice(format!("{head}:{}{path}\0", self.repo.prefix).as_bytes());
        }
        let metadata = check(root, &queries).await?;
        let mut body = metadata.as_slice();
        let mut out = Files::new();
        let mut requests = Vec::new();
        let mut blobs = Vec::new();
        let mut remaining = MAX_BLOBS;
        for (&path, query) in paths.iter().zip(queries.split(|&b| b == 0)) {
            if let Some(rest) = body
                .strip_prefix(query)
                .and_then(|s| s.strip_prefix(b" missing\n"))
            {
                body = rest;
                out.insert(path.into(), Content::Missing);
                continue;
            }
            let (header, rest) = line(body)?;
            body = rest;
            let mut fields = header.split(|&b| b == b' ');
            let oid = fields.next().ok_or_else(invalid)?;
            let mode = fields.next().ok_or_else(invalid)?;
            let size = std::str::from_utf8(fields.next().ok_or_else(invalid)?)
                .map_err(|_| invalid())?
                .parse::<usize>()
                .map_err(|_| invalid())?;
            if !oid.iter().all(u8::is_ascii_hexdigit) {
                return Err(invalid());
            }
            let attrs = self.attributes.get(path).copied().unwrap_or_default();
            if matches!(mode, b"040000" | b"40000" | b"tree") {
                out.insert(path.into(), Content::Missing);
            } else if attrs.unsupported || !matches!(mode, b"100644" | b"100755" | b"blob") {
                out.insert(path.into(), Content::Unknown(Incomplete::Unsupported));
            } else if let Some(rest) = remaining.checked_sub(size.saturating_add(96)) {
                remaining = rest;
                requests.extend_from_slice(oid);
                requests.push(b'\n');
                blobs.push(Blob {
                    path: path.into(),
                    conversion: attrs.conversion(self.autocrlf),
                    size,
                });
            } else {
                out.insert(path.into(), Content::Unknown(Incomplete::Limit));
            }
        }
        self.ignored.mask_additions(&mut out);
        if blobs.is_empty() {
            return Ok((out, normalize));
        }
        let data = run(root, &["cat-file", "--batch"], &requests, MAX_BLOBS).await?;
        let mut cache = std::mem::take(budget);
        (out, *budget, normalize) = tokio::task::spawn_blocking(move || {
            let mut body = data.as_slice();
            for blob in blobs {
                let (_, rest) = line(body)?;
                let (bytes, rest) = rest.split_at_checked(blob.size).ok_or_else(invalid)?;
                body = rest.strip_prefix(b"\n").ok_or_else(invalid)?;
                // Compare against the clean (LF) form, not a hypothetical checkout.
                if blob.conversion != Eol::Raw
                    && !bytes.contains(&0)
                    && !bytes.windows(2).any(|p| p == b"\r\n")
                {
                    normalize.insert(blob.path.clone(), blob.conversion);
                }
                out.insert(blob.path, cache.blob(bytes));
            }
            Ok::<_, io::Error>((out, cache, normalize))
        })
        .await??;
        Ok((out, normalize))
    }
}

fn line(bytes: &[u8]) -> io::Result<(&[u8], &[u8])> {
    let n = bytes.iter().position(|&b| b == b'\n').ok_or_else(invalid)?;
    Ok((&bytes[..n], &bytes[n + 1..]))
}

async fn check(root: &Path, queries: &[u8]) -> io::Result<Vec<u8>> {
    // Older Git versions only report the object type, without the tree mode.
    match run(
        root,
        &[
            "cat-file",
            "--batch-check=%(objectname) %(objectmode) %(objectsize)",
            "-z",
        ],
        queries,
        MAX_OUTPUT,
    )
    .await
    {
        Ok(data) => Ok(data),
        Err(_) => {
            run(
                root,
                &["cat-file", "--batch-check", "-z"],
                queries,
                MAX_OUTPUT,
            )
            .await
        }
    }
}
