use super::*;

fn apply(format: Format, text: &mut String, range: Range<usize>) -> Range<usize> {
    let change = format.toggle(text, range);
    let mut prev = text.len();
    for edit in change.edits {
        assert!(edit.range.end <= prev);
        prev = edit.range.start;
        text.replace_range(edit.range, &edit.insert);
    }
    assert!(text.get(change.selection.clone()).is_some());
    change.selection
}

#[test]
fn removing_bold_from_a_suffix_preserves_the_selected_text() {
    for (original, suffix, expected, bold) in [
        ("一二**三四五六**", "五六", "一二**三四**五六", "三四"),
        ("**first last**", "last", "**first** last", "first"),
    ] {
        let mut text = original.to_owned();
        let start = text.find(suffix).unwrap();
        let selected = apply(Format::Bold, &mut text, start..start + suffix.len());
        assert_eq!(text, expected);
        assert_eq!(&text[selected], suffix);
        let view = Presentation::new(text);
        let runs: Vec<_> = view
            .styles
            .iter()
            .filter(|(_, style)| *style == Style::Bold)
            .map(|(range, _)| &view.text[range.clone()])
            .collect();
        assert_eq!(runs, [bold]);
    }
}

#[test]
fn toggle_formats_across_lines_and_objects() {
    let original = "开始\n需求🦀 \n\n  \u{fffc}继续\n末尾";
    for format in [
        Format::Heading(HeadingLevel::H2),
        Format::Bold,
        Format::Italic,
        Format::Strike,
        Format::Ordered,
        Format::Code,
        Format::CodeBlock,
        Format::Quote,
        Format::Task,
        Format::Bullet,
    ] {
        let mut text = original.to_string();
        let r = text.find('需').unwrap()..text.find("\n末").unwrap();
        let formatted = apply(format, &mut text, r);
        assert_ne!(text, original);
        assert_eq!(text.matches('\u{fffc}').count(), 1);
        apply(format, &mut text, formatted);
        assert_eq!(text, original, "{format:?}");
    }
}

#[test]
fn empty_selection_opens_a_typing_position() {
    for (format, expected) in [
        (Format::Bold, "****"),
        (Format::Code, "``"),
        (Format::CodeBlock, "```\n\n```"),
    ] {
        let mut text = String::new();
        let r = apply(format, &mut text, 0..0);
        assert_eq!(text, expected);
        assert_eq!(r, text.len() / 2..text.len() / 2);
        apply(format, &mut text, r);
        assert!(text.is_empty());
    }
}

#[test]
fn folded_markdown_maps_nested_delimiters_to_content() {
    let source = "## **需求**\n_中文🦀_ 和 `let`\nmore";
    let view = Presentation::new(source.into());
    assert_eq!(view.text, "需求\n中文🦀 和 let\nmore");
    for (i, _) in view.text.char_indices().chain([(view.text.len(), ' ')]) {
        let pos = view.mapping.source(i);
        assert!(source.is_char_boundary(pos));
        assert_eq!(view.mapping.visible(pos), i);
    }
    assert_eq!(view.mapping.source(0), "## **".len());
    assert_eq!(view.mapping.boundary(2), 0..5);
    let close = source.find("**\n").unwrap();
    assert_eq!(view.mapping.boundary(close), close..close + 2);
    assert!(
        view.styles
            .iter()
            .any(|(r, s)| *s == Style::Bold && &view.text[r.clone()] == "需求")
    );
    assert!(view.styles.iter().any(|(_, s)| *s == Style::Italic));
}

#[test]
fn code_and_incomplete_markdown_remain_literal() {
    let text = "```rs\n**text**\n```\n\n**incomplete\n\n";
    let view = Presentation::new(text.into());
    assert_eq!(view.text, text);
    assert!(view.styles.iter().any(|(_, s)| *s == Style::Code));
    let mut value = text.to_owned();
    apply(Format::CodeBlock, &mut value, 0..text.len());
    assert!(value.starts_with("````\n"));
}

#[test]
fn continue_or_end_a_list_except_in_code() {
    for (source, expected) in [
        ("- [x] 一", "- [x] 一\n- [ ] "),
        ("  - 二", "  - 二\n  - "),
        ("- [ ] ", ""),
        ("## ", ""),
        ("> ## ", "> "),
        ("> ", ""),
        ("```\n- 一", "```\n- 一\n"),
    ] {
        let mut text = source.to_owned();
        let edit = newline(&text, text.len()..text.len());
        text.replace_range(edit.range, &edit.insert);
        assert_eq!(text, expected);
    }
}

#[test]
fn code_spans_keep_literal_backticks() {
    let mut text = "a`b".to_owned();
    let r = apply(Format::Code, &mut text, 0..3);
    assert_eq!(text, "``a`b``");
    apply(Format::Code, &mut text, r);
    assert_eq!(text, "a`b");
}

#[test]
fn deleting_nested_styled_text_preserves_neighbors() {
    let view = Presentation::new("## **_a_ b**\nnext".into());
    assert_eq!(view.text, "a b\nnext");
    assert_eq!(view.mapping.deletion(6..7), 5..8);
    assert_eq!(view.mapping.deletion(6..10), 0..12);
    let view = Presentation::new("**one** and _two_".into());
    assert_eq!(view.mapping.deletion(2..5), 0..7);
    assert_eq!(view.mapping.deletion(3..4), 3..4);
}

#[test]
fn list_conversions_preserve_indentation_quotes_and_checked_items() {
    let mut text = "> + 第一\n>   - [x] 第二\n\n第三".to_string();
    let end = text.len();
    let selection = apply(Format::Task, &mut text, 0..end);
    assert_eq!(text, "> - [ ] 第一\n>   - [x] 第二\n\n- [ ] 第三");
    let selection = apply(Format::Ordered, &mut text, selection);
    assert_eq!(text, "> 1. 第一\n>   2. 第二\n\n3. 第三");
    let selection = apply(Format::Bullet, &mut text, selection);
    assert_eq!(text, "> - 第一\n>   - 第二\n\n- 第三");
    apply(Format::Bullet, &mut text, selection);
    assert_eq!(text, "> 第一\n>   第二\n\n第三");
}

#[test]
fn continued_lists_keep_their_delimiter_and_quote_depth() {
    for (source, expected) in [
        ("009) 项", "009) 项\n010) "),
        ("> 9. [X] 好", "> 9. [X] 好\n> 10. [ ] "),
        ("> > 1. ", "> > "),
        ("> > ", "> "),
        (">引用", ">引用\n>"),
        (">", ""),
        (">>引用", ">>引用\n>>"),
        (">>", ">"),
        (">- ", ">"),
        ("+ [x] item", "+ [x] item\n+ [ ] "),
        ("~~~text\n1. raw", "~~~text\n1. raw\n"),
        ("    1. code", "    1. code\n"),
        ("12.34", "12.34\n"),
        ("1234567890. invalid", "1234567890. invalid\n"),
    ] {
        let edit = newline(source, source.len()..source.len());
        let mut text = source.to_owned();
        text.replace_range(edit.range, &edit.insert);
        assert_eq!(text, expected);
    }
}

#[test]
fn cjk_italics_and_alternate_delimiters_toggle_cleanly() {
    let mut text = "请编辑这里".to_owned();
    let r = apply(Format::Italic, &mut text, "请".len().."请编辑".len());
    assert_eq!(text, "请*编辑*这里");
    assert_eq!(Presentation::new(text.clone()).text, "请编辑这里");
    apply(Format::Italic, &mut text, r);
    assert_eq!(text, "请编辑这里");
    for (format, mark) in [
        (Format::Bold, "__"),
        (Format::Italic, "_"),
        (Format::Strike, "~~"),
    ] {
        let mut text = format!("{mark}中文{mark}");
        apply(format, &mut text, mark.len()..mark.len() + "中文".len());
        assert_eq!(text, "中文");
    }
}

#[test]
fn rich_and_source_styles_keep_code_offsets_and_task_state() {
    let text =
        "# 开始\n\n- [x] ~~完成~~\n- [ ] `todo`\n\n```rust title\nlet a = \"**中文**\";\n```";
    let raw = Presentation::source(text.into());
    assert_eq!(raw.text, text);
    let rich = Presentation::new(text.into());
    assert_eq!(
        rich.text,
        "开始\n\n☑ 完成\n☐ todo\n\n```rust title\nlet a = \"**中文**\";\n```"
    );
    for view in [&raw, &rich] {
        for (r, _) in &view.styles {
            assert!(view.text.get(r.clone()).is_some(), "{r:?}");
        }
        for (kind, contents) in [
            (
                Style::Task(true),
                if view.text == text { "[x]" } else { "☑" },
            ),
            (
                Style::Task(false),
                if view.text == text { "[ ]" } else { "☐" },
            ),
            (Style::Syntax("rust".into()), "let a = \"**中文**\";\n"),
        ] {
            assert!(
                view.styles
                    .iter()
                    .any(|(r, s)| *s == kind && &view.text[r.clone()] == contents),
                "{:?}",
                view.styles
            );
        }
    }
    let end = text.find("~~\n").unwrap();
    assert_eq!(raw.mapping.visible(end), end);
    assert_eq!(rich.mapping.visible(end), "开始\n\n☑ 完成".len());
}

#[test]
fn inline_formatting_leaves_block_markers_in_place() {
    let mut text = "## 标题\n\n- [x] **已完成**\n> 2. 更多".to_string();
    let end = text.len();
    let selection = apply(Format::Bold, &mut text, 0..end);
    assert_eq!(text, "## **标题**\n\n- [x] **已完成**\n> 2. **更多**");
    apply(Format::Bold, &mut text, selection);
    assert_eq!(text, "## 标题\n\n- [x] 已完成\n> 2. 更多");
}

#[test]
fn line_breaks_fall_outside_nested_and_adjacent_styles() {
    let raw = "**_one_**`two`";
    let view = Presentation::new(raw.into());
    assert_eq!(view.text, "onetwo");
    for i in 6..=10 {
        assert_eq!(view.mapping.line_break(i), 9);
    }
    assert_eq!(view.mapping.line_break(3), 0);
    assert_eq!(view.mapping.line_break(raw.len() - 1), raw.len());
    assert_eq!(Presentation::source(raw.into()).mapping.line_break(6), 6);
}

#[test]
fn heading_choices_replace_existing_levels_and_preserve_quotes() {
    let mut text = "# 一\n\n> ## 二\n正文".to_string();
    let end = text.len();
    assert_eq!(heading_at(&text, 0), Some(HeadingLevel::H1));
    assert_eq!(
        heading_at(&text, text.find('二').unwrap()),
        Some(HeadingLevel::H2)
    );
    let r = apply(Format::Heading(HeadingLevel::H3), &mut text, 0..end);
    assert_eq!(text, "### 一\n\n> ### 二\n### 正文");
    assert_eq!(heading_at(&text, r.start), Some(HeadingLevel::H3));
    apply(Format::Paragraph, &mut text, r);
    assert_eq!(text, "一\n\n> 二\n正文");
    assert_eq!(heading_at(&text, 0), None);
    assert!(
        Format::Paragraph
            .toggle(&text, 0..text.len())
            .edits
            .is_empty()
    );
}

#[test]
fn rich_lists_preserve_source_and_nested_caret_positions() {
    let source = "- **一**\n  + [x] 中文🦀\n  + [ ] 未完成\n\n* 三\n\n1. [X] 有序\n2. 正文\n\n> - [ ] 引用\n> > + 二";
    let view = Presentation::new(source.into());
    assert_eq!(
        view.text,
        "• 一\n  ☑ 中文🦀\n  ☐ 未完成\n\n• 三\n\n1. ☑ 有序\n2. 正文\n\n│ ☐ 引用\n│ │ • 二"
    );
    for (i, _) in view.text.char_indices().chain([(view.text.len(), ' ')]) {
        let pos = view.mapping.source(i);
        assert!(source.is_char_boundary(pos));
        assert_eq!(view.mapping.visible(pos), i);
    }
    for i in 0..=source.len() {
        if source.is_char_boundary(i) {
            assert!(view.text.is_char_boundary(view.mapping.visible(i)));
        }
    }
    let start = source.find("+ [x]").unwrap();
    assert_eq!(view.mapping.marker(start, true), Some(start..start + 5));
    assert_eq!(
        view.mapping.marker(start + 5, false),
        Some(start..start + 5)
    );
    assert_eq!(
        view.mapping.task_at(view.text.find('☑').unwrap()),
        Some(start + 3)
    );
    assert_eq!(Presentation::source(source.into()).text, source);
}

#[test]
fn markdown_symbols_respect_quotes_fences_and_empty_items() {
    for (source, expected) in [
        ("- [ ] ", "☐ "),
        ("+ [X] ", "☑ "),
        ("  *   [ ] a", "  ☐ a"),
        ("- [x] a\n\n- [ ] b", "☑ a\n\n☐ b"),
        ("- [ ]no-space", "• [ ]no-space"),
        ("- \u{fffc}", "• \u{fffc}"),
        (
            "## title ##\n\n---\n\n> quoted\n> next",
            "title\n\n────────\n\n│ quoted\n│ next",
        ),
        ("> ```sh\n> > raw\n> ```", "│ ```sh\n│ > raw\n│ ```"),
        ("\\- text\n\n`- [x] raw`", "\\- text\n\n- [x] raw"),
        ("    - [x] code", "    - [x] code"),
        (
            "```\n- [ ] raw\n> x\n---\n```",
            "```\n- [ ] raw\n> x\n---\n```",
        ),
    ] {
        assert_eq!(Presentation::new(source.into()).text, expected, "{source}");
        assert_eq!(Presentation::source(source.into()).text, source);
    }
}

#[test]
fn formula_preserves_unknown_tokens_and_incomplete_groups() {
    assert_eq!(
        formula(r"\sqrt{x^2+y^2} + \frac{\pi}{r_1}"),
        "√(x²+y²) + (π)/(r₁)"
    );
    for value in [
        r"\frac{a}",
        r"\unknown{中文}",
        r"x^{",
        r"x_🦀",
        r"\frac{a}{b",
    ] {
        assert_eq!(formula(value), value);
    }
}

#[test]
fn draft_preserves_pipes_and_dollar_delimiters() {
    let raw = "| A | B |\n| --- | --- |\n| 中 | $x_1^2$ |\n\n$$\\frac{1}{2}$$";
    let rich = Presentation::new(raw.into());
    assert_eq!(rich.text, raw);
    assert!(rich.styles.is_empty());
    for (at, _) in raw.char_indices() {
        assert_eq!(rich.mapping.source(at), at);
        assert_eq!(rich.mapping.visible(at), at);
    }
}

#[test]
fn draft_index_preserves_source_ranges_and_empty_lines() {
    for source in [
        "",
        "# ",
        "## 标题\n\n> - [x] **one**\n>   - two\n\n```rs\nlet x = 1;\n```\n\n",
        "- # title\n  - item\n\n    text\n\n> ```\n> 代码\n> ```",
        "正文\n\n    代码🦀",
        "\n\n## heading\n\n```\n未闭合",
    ] {
        let view = Presentation::new(source.into());
        let mut cursor = 0;
        for (r, _) in view.index.sections(source) {
            assert_eq!(r.start, cursor);
            assert!(source.get(r.clone()).is_some());
            if r.end < source.len() {
                assert_eq!(source.as_bytes()[r.end], b'\n');
            }
            cursor = r.end + 1;
        }
        assert_eq!(cursor, source.len() + 1);
    }
    assert_eq!(Presentation::new("# ".into()).text, "");
    let raw = "# A\n- B\n  - C\n\n```rs\n代码\n```";
    let view = Presentation::new(raw.into());
    let sections = view.index.sections(raw);
    assert_eq!(
        sections
            .iter()
            .map(|(r, k)| (&raw[r.clone()], *k))
            .collect::<Vec<_>>(),
        [
            ("# A", BlockKind::Heading(HeadingLevel::H1)),
            ("- B", BlockKind::Item),
            ("  - C", BlockKind::Item),
            ("", BlockKind::Paragraph),
            ("```rs\n代码\n```", BlockKind::Code)
        ]
    );
}

#[test]
fn object_and_delimiter_folds_share_raw_coordinates() {
    let text = "# **中\u{fffc}**\n- [ ] 文\u{fffc}";
    let at = text.find('\u{fffc}').unwrap();
    for rich in [true, false] {
        let view =
            Presentation::with_objects(text.into(), rich, std::iter::once(at..at + 3), "MMMMMMMM");
        assert_eq!(view.mapping.visible(at), view.text.find('M').unwrap());
        assert_eq!(view.mapping.source(view.mapping.visible(at) + 1), at);
        assert_eq!(view.mapping.source(view.mapping.visible(at) + 7), at + 3);
        assert_eq!(view.mapping.visible(text.len()), view.text.len());
        assert_eq!(
            view.index.blocks.last().unwrap().source.start,
            text.find('-').unwrap()
        );
        assert!(view.text.ends_with('\u{fffc}'));
    }
}

#[test]
fn typed_prefixes_only_convert_at_block_boundaries() {
    for (source, expected) in [
        ("[]", "- [ ] "),
        ("【】", "- [ ] "),
        ("[ ]", "- [ ] "),
        (">   []", ">   - [ ] "),
        ("1。", "1. "),
        ("》", "> "),
    ] {
        let mut text = source.to_owned();
        let edit = space_shortcut(&text, text.len()).unwrap();
        text.replace_range(edit.range, &edit.insert);
        assert_eq!(text, expected);
    }
    for text in ["x []", "```\n[]", "    []", "~~~\n> []", "foo。", "\\[]"] {
        assert!(space_shortcut(text, text.len()).is_none(), "{text}");
    }
    for text in [
        "```\n```",
        "```js\n```rs",
        "~~~\n```",
        "text ```",
        "    ```",
        "``` has spaces",
    ] {
        assert!(fence_enter(text, text.len()).is_none(), "{text}");
    }
    assert!(fence_enter("```rs\nbody\n```", 5).is_none());
    assert!(backspace("```\n1. text", 7).is_none());
    assert_eq!(backspace(">引用", 1).unwrap().range, 0..1);
    assert_eq!(backspace(">>引用", 2).unwrap().range, 1..2);
    assert_eq!(backspace("> 12. **one**", 6).unwrap().range, 2..6);
    assert_eq!(backspace("## 标题", 3).unwrap().range, 0..3);
}

#[test]
fn indent_moves_descendants_and_keeps_selection_and_object_positions() {
    for (source, expected) in [
        (
            "1. 一\n2. 二\n   - 子\n3. 三",
            "1. 一\n   1. 二\n      - 子\n3. 三",
        ),
        (
            "> - 一\n> - 二\n>   下一行",
            "> - 一\n>   - 二\n>     下一行",
        ),
        ("- [x] 一\n- [ ] 二\u{fffc}", "- [x] 一\n  - [ ] 二\u{fffc}"),
    ] {
        let mut text = source.to_owned();
        let start = text.find('二').unwrap();
        let mut selection = start..start + '二'.len_utf8();
        for (outdent, want) in [(false, expected), (true, source)] {
            let change = indent_list(&text, selection, outdent).unwrap_or_else(|| {
                panic!(
                    "{text:?} {outdent} {:?}",
                    Presentation::new(text.clone()).index
                )
            });
            for edit in change.edits {
                text.replace_range(edit.range, &edit.insert);
            }
            selection = change.selection;
            assert_eq!(text, want);
            assert_eq!(&text[selection.clone()], "二");
        }
    }
    assert!(indent_list("```\n- code\n```", 6..6, false).is_none());
    assert!(indent_list("plain", 0..0, false).is_none());
}

#[test]
fn partial_inline_toggles_split_and_rejoin_unicode_runs() {
    for (format, mark) in [
        (Format::Bold, "**"),
        (Format::Italic, "*"),
        (Format::Strike, "~~"),
    ] {
        for (selection, split) in [
            ("甲乙", "甲乙|丙丁戊己|"),
            ("丙丁", "|甲乙|丙丁|戊己|"),
            ("戊己", "|甲乙丙丁|戊己"),
        ] {
            let original = format!("{mark}甲乙丙丁戊己{mark}");
            let mut text = original.clone();
            let start = text.find(selection).unwrap();
            let r = apply(format, &mut text, start..start + selection.len());
            assert_eq!(text, split.replace('|', mark));
            assert_eq!(&text[r.clone()], selection);
            assert_eq!(Presentation::new(text.clone()).text, "甲乙丙丁戊己");
            let r = apply(format, &mut text, r);
            assert_eq!(text, original);
            assert_eq!(&text[r], selection);
        }
    }
}

#[test]
fn literal_newline_stops_rich_quote_styling_without_changing_source() {
    let source = "# 一级标题\n> 引用内容\n正常文本\n>第二段引用";
    let draft = Presentation::new(source.into());
    assert_eq!(draft.text, "一级标题\n│ 引用内容\n正常文本\n│第二段引用");
    let quotes: Vec<_> = draft
        .styles
        .iter()
        .filter(|(_, style)| *style == Style::Quote)
        .map(|(r, _)| &draft.text[r.clone()])
        .collect();
    assert_eq!(quotes, ["│ 引用内容", "│第二段引用"]);
    assert_eq!(Presentation::source(source.into()).text, source);
}
