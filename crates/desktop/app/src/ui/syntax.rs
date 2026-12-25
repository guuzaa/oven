use super::Theme;
use crate::runtime::files::TEXT_LIMIT;
use gpui::{HighlightStyle, rgb};
use limn::Token;
use std::{ops::Range, path::Path};

// A single fence can span an entire streamed reply. Bound the number of
// styled runs GPUI needs to shape without truncating the selectable text.
pub(crate) const MAX_SPANS: usize = 8192;

pub(super) struct FileSyntax {
    language: &'static str,
    tokens: Vec<Token>,
}

impl FileSyntax {
    pub(super) fn for_path(path: &Path) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        let key = match path.extension().and_then(|ext| ext.to_str()) {
            Some("C" | "H" | "cppm" | "ixx") => "cpp",
            Some("zon") if name.ends_with(".zig.zon") => "zig",
            Some(_) if name.eq_ignore_ascii_case("CMakeLists.txt") => "cmake",
            Some(ext) => ext,
            None => name.trim_start_matches('.'),
        };
        let language = limn::lang::all().lookup(key)?.name();
        (language != "plain").then_some(Self {
            language,
            tokens: Vec::new(),
        })
    }

    pub(super) fn invalidate(&mut self) {
        self.tokens.clear();
    }

    // Keep spans across repaints and resolve colors against the current theme.
    pub(super) fn highlights(
        &mut self,
        source: &str,
        theme: Theme,
    ) -> impl Iterator<Item = (Range<usize>, HighlightStyle)> {
        if self.tokens.is_empty() && source.len() <= TEXT_LIMIT {
            limn::lang::all().tokenize_into(&mut self.tokens, source, self.language);
        }
        self.tokens
            .iter()
            .filter_map(move |token| token_style(*token, 0, theme))
    }
}

fn token_style(
    token: Token,
    offset: usize,
    theme: Theme,
) -> Option<(Range<usize>, HighlightStyle)> {
    let color = theme.syntax_color(token.kind)?;
    let (start, end) = token.span();
    Some((
        offset + start..offset + end,
        HighlightStyle {
            color: Some(rgb(color).into()),
            ..Default::default()
        },
    ))
}

pub(crate) fn highlight(
    source: &str,
    language: &str,
    offset: usize,
    t: Theme,
    styles: &mut Vec<(Range<usize>, HighlightStyle)>,
) {
    if source.is_empty() || language.is_empty() || styles.len() >= MAX_SPANS {
        return;
    }
    limn::lang::all().each_token_while(source, language, |token| {
        if let Some(style) = token_style(token, offset, t) {
            styles.push(style);
        }
        styles.len() < MAX_SPANS
    });
}

#[cfg(test)]
mod tests {
    use super::{FileSyntax, Path, Theme};
    use gpui::{WindowAppearance, rgb};
    use limn::TokenKind;

    #[test]
    fn file_highlights_follow_the_language_and_current_theme() {
        for (path, source, word, kind) in [
            (
                "src/main.cpp",
                "int main() { return 0; }",
                "return",
                TokenKind::Keyword,
            ),
            (
                "src/main.zig",
                "const n: u8 = 42;",
                "const",
                TokenKind::Keyword,
            ),
            (
                "data.JSON",
                r#"{"名字": "示例", "n": 42}"#,
                "42",
                TokenKind::Number,
            ),
            (
                "Cargo.toml",
                "[package]\r\nname = \"示例\"",
                "\"示例\"",
                TokenKind::String,
            ),
        ] {
            let mut syntax = FileSyntax::for_path(Path::new(path)).unwrap();
            for appearance in [WindowAppearance::Light, WindowAppearance::Dark] {
                let theme = Theme::new(appearance);
                let mut runs = syntax.highlights(source, theme);
                let color = rgb(theme.syntax_color(kind).unwrap()).into();
                assert!(
                    runs.any(|(range, style)| &source[range] == word && style.color == Some(color)),
                    "{path}"
                );
            }
        }
    }

    #[test]
    fn file_names_use_grammar_aliases_and_fall_back_to_plain_text() {
        for (path, language) in [
            ("main.cc", "cpp"),
            ("lib.hpp", "cpp"),
            ("build.zig.zon", "zig"),
            ("CMakeLists.txt", "cmake"),
            ("Makefile", "make"),
            ("Dockerfile", "docker"),
            (".gitignore", "gitignore"),
            ("settings.jsonc", "json"),
            ("index.mts", "ts"),
            ("config.yml", "yaml"),
        ] {
            assert_eq!(
                FileSyntax::for_path(Path::new(path)).unwrap().language,
                language
            );
        }
        for path in ["README", "notes.txt", "file.unknown"] {
            assert!(FileSyntax::for_path(Path::new(path)).is_none());
        }
    }
}
