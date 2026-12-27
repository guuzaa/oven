mod spellings;
use oven_proto::Incomplete;
use sha2::{Digest, Sha256};
use spellings::Spellings;
pub(super) use spellings::tracked_aliases;
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, Read},
    path::Path,
    time::Instant,
};

const MAX_TEXT: usize = 1024 * 1024;
const MAX_HASH: u64 = 64 * 1024 * 1024;
pub(super) type Files = BTreeMap<String, Content>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Eol {
    #[default]
    Raw,
    Auto,
    Text,
}

impl Eol {
    // A reverse edit can introduce or remove a lone CR or control bytes.
    // Classify this particular text, independently of the checkout's digest.
    pub(super) fn clean(self, text: &str) -> Cow<'_, str> {
        if self == Self::Raw || !text.contains("\r\n") {
            return Cow::Borrowed(text);
        }
        let cleaned = text.replace("\r\n", "\n");
        if self == Self::Auto {
            let mut stats = TextStats::default();
            stats.observe(cleaned.as_bytes());
            if stats.is_binary() {
                return Cow::Borrowed(text);
            }
        }
        Cow::Owned(cleaned)
    }
}

#[derive(Default)]
struct TextStats {
    binary: bool,
    printable: usize,
    controls: usize,
    ends_in_sub: bool,
}

impl TextStats {
    // The CR of each CRLF pair has already been removed, so every
    // remaining CR here is a lone one, including at a read boundary.
    fn observe(&mut self, cleaned: &[u8]) {
        if self.binary || cleaned.is_empty() {
            return;
        }
        self.ends_in_sub = cleaned.last() == Some(&0x1a);
        for &byte in cleaned {
            match byte {
                0 | b'\r' => {
                    self.binary = true;
                    break;
                }
                b'\n' => {}
                8 | 9 | 12 | 27 => self.printable += 1,
                0..=31 | 127 => self.controls += 1,
                _ => self.printable += 1,
            }
        }
    }

    fn is_binary(&self) -> bool {
        // A trailing DOS EOF marker does not count as a control character.
        self.binary || self.controls - usize::from(self.ends_in_sub) > self.printable / 128
    }
}

pub(super) enum Content {
    Missing,
    Known {
        digest: [u8; 32],
        // Keep original checkout bytes for undo, even when Git compares LF.
        text: Option<String>,
        conversion: Eol,
    },
    Unknown(Incomplete),
}

pub(super) struct Budget(usize);

impl Default for Budget {
    fn default() -> Self {
        Self(8 * MAX_TEXT)
    }
}

impl Budget {
    pub fn blob(&mut self, bytes: &[u8]) -> Content {
        self.content(bytes, Sha256::digest(bytes).into(), Eol::Raw)
    }

    fn content(&mut self, bytes: &[u8], digest: [u8; 32], conversion: Eol) -> Content {
        let text = if bytes.len() <= self.0.min(MAX_TEXT) && !bytes.contains(&0) {
            std::str::from_utf8(bytes).ok().map(str::to_owned)
        } else {
            None
        };
        if let Some(text) = &text {
            self.0 -= text.len();
        }
        Content::Known {
            digest,
            conversion,
            text,
        }
    }
}

#[cfg(unix)]
fn open(root: &Path, path: &str, names: &mut Spellings) -> io::Result<File> {
    use rustix::fs::{Mode, OFlags, openat};
    let mut dir = File::open(root)?;
    let mut offset = 0;
    let mut parts = path.split('/').peekable();
    while let Some(name) = parts.next() {
        names.check(&path[..offset], name, &dir)?;
        offset += name.len() + 1;
        let flags = OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK;
        dir = openat(&dir, name, flags, Mode::empty())?.into();
        if parts.peek().is_some() && dir.metadata()?.is_file() {
            return Err(io::ErrorKind::NotFound.into());
        }
    }
    Ok(dir)
}

#[cfg(not(unix))]
fn open(root: &Path, path: &str, names: &mut Spellings) -> io::Result<File> {
    File::open(checked_path(root, path, names, false)?)
}

#[cfg(not(unix))]
fn checked_path(
    root: &Path,
    path: &str,
    names: &mut Spellings,
    directory: bool,
) -> io::Result<std::path::PathBuf> {
    let mut target = root.to_owned();
    let mut offset = 0;
    let mut parts = path.split('/').peekable();
    while let Some(part) = parts.next() {
        names.check(&path[..offset], part, &target)?;
        offset += part.len() + 1;
        target.push(part);
        let meta = target.symlink_metadata()?;
        if meta.is_symlink() {
            return Err(io::ErrorKind::Unsupported.into());
        }
        if meta.is_dir() != (directory || parts.peek().is_some()) {
            return Err(io::ErrorKind::NotFound.into());
        }
    }
    if !target.canonicalize()?.starts_with(root.canonicalize()?) {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(target)
}

// A CR at a buffer boundary must wait for the next byte.
fn clean_chunk(buf: &mut [u8], eof: bool) -> (usize, bool) {
    let pending = !eof && buf.last() == Some(&b'\r');
    let len = buf.len() - usize::from(pending);
    if !buf.contains(&b'\r') {
        return (len, false);
    }
    let mut out = 0;
    for i in 0..len {
        if buf[i] != b'\r' || buf.get(i + 1) != Some(&b'\n') {
            buf[out] = buf[i];
            out += 1;
        }
    }
    (out, pending)
}

fn read(
    root: &Path,
    path: &str,
    conversion: Eol,
    names: &mut Spellings,
    budget: &mut Budget,
    deadline: Instant,
) -> io::Result<Content> {
    for _ in 0..2 {
        let mut file = match open(root, path, names) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Content::Missing),
            Err(e) => return Err(e),
        };
        let meta = file.metadata()?;
        if meta.is_dir() {
            return Ok(Content::Missing);
        }
        if !meta.is_file() {
            return Ok(Content::Unknown(Incomplete::Unsupported));
        }
        if meta.len() > MAX_HASH {
            return Ok(Content::Unknown(Incomplete::Limit));
        }
        let mut text = Vec::new();
        let mut digest = Sha256::new();
        let mut count = 0u64;
        let keep = meta.len() <= budget.0.min(MAX_TEXT) as u64;
        let mut buf = [0u8; 32768];
        let mut pending = false;
        // Auto conversion depends on the entire file, even past the text budget.
        let mut raw = (conversion == Eol::Auto).then(Sha256::new);
        let mut stats = TextStats::default();
        loop {
            if Instant::now() >= deadline || count > MAX_HASH {
                return Ok(Content::Unknown(Incomplete::Limit));
            }
            let offset = usize::from(pending);
            if pending {
                buf[0] = b'\r';
            }
            let n = file.read(&mut buf[offset..])?;
            count += n as u64;
            let mut len = offset + n;
            if keep && count <= MAX_TEXT as u64 {
                text.extend_from_slice(&buf[offset..len]);
            }
            if let Some(raw) = &mut raw {
                raw.update(&buf[offset..len]);
            }
            if conversion != Eol::Raw {
                (len, pending) = clean_chunk(&mut buf[..len], n == 0);
            }
            if raw.is_some() {
                stats.observe(&buf[..len]);
            }
            digest.update(&buf[..len]);
            if n == 0 {
                break;
            }
        }
        let end = file.metadata()?;
        if count == meta.len() && meta.len() == end.len() && meta.modified()? == end.modified()? {
            if let Some(raw) = raw
                && stats.is_binary()
            {
                digest = raw;
            }
            return Ok(if keep {
                budget.content(&text, digest.finalize().into(), conversion)
            } else {
                Content::Known {
                    digest: digest.finalize().into(),
                    text: None,
                    conversion,
                }
            });
        }
    }
    Ok(Content::Unknown(Incomplete::Unreadable))
}

pub(super) async fn capture(
    root: &Path,
    paths: BTreeSet<String>,
    normalize: BTreeMap<String, Eol>,
    precompose: bool,
    deadline: Instant,
) -> io::Result<(Files, Budget)> {
    let root = root.to_owned();
    Ok(tokio::task::spawn_blocking(move || {
        let mut budget = Budget::default();
        let mut files = Files::new();
        let mut names = Spellings::new(&paths, precompose);
        for path in paths {
            let content = if Instant::now() >= deadline {
                Content::Unknown(Incomplete::Limit)
            } else {
                read(
                    &root,
                    &path,
                    normalize.get(&path).copied().unwrap_or_default(),
                    &mut names,
                    &mut budget,
                    deadline,
                )
                .unwrap_or(Content::Unknown(Incomplete::Unreadable))
            };
            files.insert(path, content);
        }
        (files, budget)
    })
    .await?)
}

#[cfg(test)]
mod tests {
    use super::clean_chunk;
    #[test]
    fn newline_cleanup_preserves_lone_cr_and_handles_split_crlf() {
        let mut part = *b"a\r\nb\r";
        assert_eq!(clean_chunk(&mut part, false), (3, true));
        assert_eq!(&part[..3], b"a\nb");
        let mut rest = *b"\r\nc\r";
        assert_eq!(clean_chunk(&mut rest, true), (3, false));
        assert_eq!(&rest[..3], b"\nc\r");
    }
}
