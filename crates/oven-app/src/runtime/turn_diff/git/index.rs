//! Index visibility flags and effective worktree attributes at the turn boundary.
use super::{super::snapshot::Eol, Status, invalid, run};
use std::{collections::HashMap, io, path::Path};

const MAX_INDEX: usize = 16 * 1024 * 1024;

#[derive(Default, Clone, Copy)]
pub(super) struct Attributes {
    pub unsupported: bool,
    text: Option<Eol>,
    crlf: Option<Eol>,
    eol: bool,
}

impl Attributes {
    pub fn conversion(self, autocrlf: bool) -> Eol {
        self.text.or(self.crlf).unwrap_or(if self.eol {
            Eol::Text
        } else if autocrlf {
            Eol::Auto
        } else {
            Eol::Raw
        })
    }
}

#[derive(Default)]
pub(super) struct Index {
    pub attributes: HashMap<String, Attributes>,
    pub tracked: Vec<u8>,
    extra: Vec<u8>,
}

impl Index {
    pub async fn scan(root: &Path, baseline: bool) -> io::Result<Self> {
        // -v lowercases assume-unchanged entries. S (including s) marks
        // skip-worktree, which can be set independently of sparse checkout.
        // Ignore rules can treat the index name and the checkout spelling
        // differently. Use the entire tracked list for spelling checks.
        let entries = run(
            root,
            &["ls-files", "--cached", "-v", "-z", "--", "."],
            &[],
            MAX_INDEX,
        )
        .await?;
        let rows = entries.split(|&b| b == 0).filter(|e| !e.is_empty());
        let mut index = Self::default();
        for entry in rows {
            let path = entry.get(2..).ok_or_else(invalid)?;
            if entry[0] == b'S' || entry[0].is_ascii_lowercase() {
                index.extra.extend_from_slice(path);
                index.extra.push(0);
            }
            index.tracked.extend_from_slice(path);
            index.tracked.push(0);
        }
        if baseline && !index.tracked.is_empty() {
            // Query before the agent can edit, stage or remove a rules file.
            // --all omits unspecified attributes, keeping the usual case small.
            let raw = run(
                root,
                &["check-attr", "-z", "--stdin", "--all"],
                &index.tracked,
                MAX_INDEX,
            )
            .await?;
            index.read_attributes(&raw)?;
        }
        Ok(index)
    }

    fn read_attributes(&mut self, data: &[u8]) -> io::Result<()> {
        let mut fields = data.split(|&b| b == 0);
        while let Some(path) = fields.next().filter(|s| !s.is_empty()) {
            let name = fields.next().ok_or_else(invalid)?;
            let value = fields.next().ok_or_else(invalid)?;
            if !matches!(
                name,
                b"text" | b"crlf" | b"eol" | b"filter" | b"working-tree-encoding" | b"ident"
            ) {
                continue;
            }
            let Ok(path) = std::str::from_utf8(path) else {
                continue;
            };
            let attr = self.attributes.entry(path.into()).or_default();
            match name {
                b"text" => attr.text = text_setting(value),
                b"crlf" => attr.crlf = text_setting(value),
                b"eol" => attr.eol = matches!(value, b"lf" | b"crlf"),
                _ => attr.unsupported |= !matches!(value, b"unset" | b"unspecified"),
            }
        }
        Ok(())
    }

    pub fn include_extra(&mut self, status: &mut Status) {
        for path in self.extra.split(|&b| b == 0).filter(|p| !p.is_empty()) {
            status.add_relative(path);
        }
    }
}

fn text_setting(value: &[u8]) -> Option<Eol> {
    match value {
        b"set" | b"input" => Some(Eol::Text),
        b"auto" => Some(Eol::Auto),
        b"unset" => Some(Eol::Raw),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Eol, Index};

    #[test]
    fn explicit_text_overrides_legacy_crlf_in_either_order() {
        let mut index = Index::default();
        index.read_attributes(
            b"a\0crlf\0unset\0b\0crlf\0input\0c\0crlf\0set\0c\0text\0unset\0d\0text\0set\0d\0crlf\0unset\0",
        ).unwrap();
        assert_eq!(index.attributes["a"].conversion(true), Eol::Raw);
        assert_eq!(index.attributes["b"].conversion(false), Eol::Text);
        assert_eq!(index.attributes["c"].conversion(true), Eol::Raw);
        assert_eq!(index.attributes["d"].conversion(false), Eol::Text);
    }
}
