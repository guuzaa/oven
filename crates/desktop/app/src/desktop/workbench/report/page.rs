//! Rebuild the supported report elements. Never hand a workspace document or
//! a file URL to the native view, even when the document supplies its own CSP.
use quick_xml::{
    Reader,
    escape::escape,
    events::{BytesStart, Event},
};
use std::fmt::Write;

const HEADER: &str = r#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'"><meta name="viewport" content="width=device-width, initial-scale=1"><style>:root{color-scheme:light dark}body{font:14px/1.5 system-ui,sans-serif;overflow-wrap:anywhere}</style>"#;
const LIMIT: usize = 256 * 1024;

// Group by tag length. Resolve directly from the input, including mixed case,
// and keep canonical names on the stack without allocating for each tag.
const ELEMENTS: &[&[&str]] = &[
    &[],
    &["b", "i", "p", "s"],
    &[
        "br", "dd", "dl", "dt", "em", "h1", "h2", "h3", "h4", "h5", "h6", "hr", "li", "ol", "td",
        "th", "tr", "ul",
    ],
    &["div", "nav", "pre", "sub", "sup"],
    &[
        "body", "code", "head", "html", "main", "mark", "meta", "span",
    ],
    &[
        "aside", "input", "label", "meter", "small", "style", "table", "tbody", "tfoot", "thead",
        "title",
    ],
    &["figure", "footer", "header", "strong"],
    &["article", "caption", "details", "section", "summary"],
    &["progress"],
    &[],
    &["blockquote", "figcaption"],
];

fn element_name(bytes: &[u8]) -> Option<&'static str> {
    ELEMENTS
        .get(bytes.len())?
        .iter()
        .copied()
        .find(|tag| bytes.eq_ignore_ascii_case(tag.as_bytes()))
}

// CSP also blocks resource requests in CSS. Reject references here so an
// incomplete report falls back to source instead of silently losing content.
fn inline_css(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    !lower.contains(['\\', '<'])
        && ![
            "url(",
            "image(",
            "image-set(",
            "@import",
            "@font-face",
            "src(",
        ]
        .iter()
        .any(|s| lower.contains(s))
}

fn element(tag: &BytesStart<'_>, output: &mut String) -> Option<&'static str> {
    let name = element_name(tag.name().as_ref())?;
    if name == "meta" {
        // Replace metadata, including any CSP. Reject refresh redirects.
        for (i, attr) in tag.html_attributes().enumerate() {
            if i >= 16 {
                return None;
            }
            let attr = attr.ok()?;
            if attr.key.as_ref().eq_ignore_ascii_case(b"http-equiv")
                && !attr.value.eq_ignore_ascii_case(b"content-security-policy")
            {
                return None;
            }
        }
        return Some(name);
    }
    output.push('<');
    output.push_str(name);
    let mut typed = false;
    for (i, attr) in tag.html_attributes().enumerate() {
        if i >= 16 {
            return None;
        }
        let attr = attr.ok()?;
        let key = std::str::from_utf8(attr.key.as_ref())
            .ok()?
            .to_ascii_lowercase();
        let value = std::str::from_utf8(&attr.value).ok()?;
        match (name, key.as_str()) {
            (
                _,
                "id" | "class" | "lang" | "dir" | "title" | "aria-hidden" | "aria-label" | "role",
            ) => {}
            (_, "style") if inline_css(value) => {}
            ("input", "type") if matches!(value, "radio" | "checkbox") => typed = true,
            ("input", "name" | "checked")
            | ("label", "for")
            | ("details", "open")
            | ("th", "scope") => {}
            ("td" | "th", "colspan" | "rowspan") if matches!(value.parse::<u8>(), Ok(1..=64)) => {}
            ("meter" | "progress", "min" | "max" | "value" | "low" | "high" | "optimum")
                if value.parse::<f64>().is_ok_and(f64::is_finite) => {}
            _ => return None,
        }
        write!(output, " {key}=\"{}\"", escape(value)).ok()?;
    }
    if name == "input" && !typed {
        return None;
    }
    output.push('>');
    Some(name)
}

pub fn render(source: &str) -> Option<String> {
    if source.len() > LIMIT || source.contains('\0') {
        return None;
    }
    let mut reader = Reader::from_str(source);
    // HTML void elements have no closing tag. Balance the rest explicitly.
    reader.config_mut().check_end_names = false;
    let mut output = String::from(HEADER);
    let mut stack = Vec::<&str>::new();
    let mut count = 0;
    let mut rows = 0;
    let mut content = false;
    loop {
        let event = reader.read_event().ok()?;
        let css = stack.last() == Some(&"style");
        match &event {
            Event::Start(tag) | Event::Empty(tag) if !css => {
                count += 1;
                if count > 8192 || stack.len() >= 64 {
                    return None;
                }
                let name = element(tag, &mut output)?;
                if name == "tr" {
                    rows += 1;
                    if rows > 1024 {
                        return None;
                    }
                }
                content |= !matches!(name, "html" | "head" | "body" | "meta" | "title" | "style");
                if !matches!(name, "meta" | "input" | "hr" | "br") {
                    if matches!(event, Event::Empty(_)) {
                        write!(output, "</{name}>").ok()?;
                    } else {
                        stack.push(name);
                    }
                }
            }
            Event::End(tag) => {
                let name = stack.pop()?;
                if !tag.name().as_ref().eq_ignore_ascii_case(name.as_bytes()) {
                    return None;
                }
                write!(output, "</{name}>").ok()?;
            }
            Event::Text(data) => {
                let text = std::str::from_utf8(data).ok()?;
                if css {
                    if !inline_css(text) {
                        return None;
                    }
                    output.push_str(text);
                } else {
                    output.push_str(&escape(text));
                }
            }
            Event::GeneralRef(data)
                if !css && data.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'#') =>
            {
                output.push('&');
                output.push_str(std::str::from_utf8(data).ok()?);
                output.push(';');
            }
            Event::DocType(data) if data.eq_ignore_ascii_case(b"html") => {}
            Event::Comment(_) if !css => {}
            Event::Eof => {
                return (content && stack.is_empty() && output.len() < 2 * 1024 * 1024)
                    .then_some(output);
            }
            _ => return None,
        }
    }
}

#[cfg(any(target_os = "macos", windows))]
pub fn open(window: &gpui::Window, html: &str) -> anyhow::Result<wry::WebView> {
    #[cfg(windows)]
    use wry::{WebViewBuilderExtWindows, WebViewExtWindows};
    let builder = wry::WebViewBuilder::new()
        .with_incognito(true)
        .with_javascript_disabled()
        .with_devtools(false)
        .with_visible(false)
        .with_focused(false)
        .with_navigation_handler(|url| url == "about:blank")
        .with_new_window_req_handler(|_, _| wry::NewWindowResponse::Deny)
        .with_download_started_handler(|_, _| false);
    #[cfg(windows)]
    let builder = builder
        .with_default_context_menus(false)
        .with_browser_accelerator_keys(false);
    let view = builder.build_as_child(window)?;
    #[cfg(windows)]
    // SAFETY: The new WebView2 is on its owning UI thread and has no content yet.
    unsafe {
        let settings = view.webview().Settings()?;
        settings.SetAreHostObjectsAllowed(false)?;
        settings.SetIsWebMessageEnabled(false)?;
    }
    view.load_html(html)?;
    Ok(view)
}

#[cfg(test)]
mod tests {
    use super::{ELEMENTS, element_name, render};

    #[test]
    fn report_element_lookup_keeps_html_case_insensitive() {
        for &tag in ELEMENTS.iter().copied().flatten() {
            assert_eq!(element_name(tag.to_ascii_uppercase().as_bytes()), Some(tag));
        }
    }

    #[test]
    fn report_rebuilds_the_sample_and_replaces_metadata() {
        let source = include_str!("../../../../../../../docs/visual-results/report.html");
        let html = render(source).unwrap();
        assert!(html.starts_with(super::HEADER));
        assert_eq!(html.matches("Content-Security-Policy").count(), 1);
        assert!(html.contains("<details>") && html.contains("type=\"radio\""));
        assert!(html.contains("&nbsp;") && html.contains("19.74"));
        let html = render("<meta http-equiv='Content-Security-Policy' content='allow-everything'><p title='\" onclick=\"bad'>A &lt; B</p>").unwrap();
        assert!(!html.contains("allow-everything"));
        assert!(html.contains("&quot; onclick=&quot;bad"));
    }

    #[test]
    fn report_rejects_active_external_malformed_and_unbounded_content() {
        for input in [
            "<script>alert(1)</script>",
            "<p ONLOAD='x'>test</p>",
            "<input type=file>",
            "<input>",
            "<img src='file:///etc/passwd'>",
            "<form></form>",
            "<a href='https://a'>a</a>",
            "<meta http-equiv=refresh content='0;https://a'><p>hi</p>",
            "<iframe></iframe>",
            "<style>@import 'https://example.invalid';</style><p>hi</p>",
            "<div style='background:URL(https://a)'>link</div>",
            "<svg></svg>",
            "<base href='./'>",
            "<h1>no end",
            "<p></div>",
            "<p>\0</p>",
            "<progress value='NaN'></progress>",
            "",
            &"<p>x</p>".repeat(8193),
            &"x".repeat(super::LIMIT + 1),
            &"<tr></tr>".repeat(1025),
            &format!("{}{}", "<div>".repeat(65), "</div>".repeat(65)),
        ] {
            assert!(render(input).is_none(), "accepted {:.60}", input);
        }
    }
}
