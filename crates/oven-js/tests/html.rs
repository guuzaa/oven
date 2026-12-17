use rquickjs::{Context, Function, Runtime};
fn web_page(content_type: &str, body: &str) -> String {
    let runtime = Runtime::new().unwrap();
    let vm = Context::full(&runtime).unwrap();
    vm.with(|ctx| {
        let f: Function = ctx
            .eval(include_str!("../../../runtime/js/html.js"))
            .unwrap();
        let page = ctx
            .json_parse(serde_json::json!({"body":body,"content_type":content_type}).to_string())
            .unwrap();
        f.call((page,)).unwrap()
    })
}
#[test]
fn web_fetch_uses_media_type_before_sniffing() {
    let page = "  <HTML><h2> Oven </h2></HTML> \n";
    assert_eq!(web_page("text/plain", page), page);
    assert_eq!(
        web_page("application/json", "{\"html\":\"<p>\"}"),
        "{\"html\":\"<p>\"}"
    );
    for media in ["", "Application/XHTML+XML; charset=utf-8", "text/html"] {
        assert_eq!(web_page(media, page), "## Oven\n");
    }
}

#[test]
fn web_fetch_handles_attributes_entities_and_hidden_content() {
    let page = r#"<!-- <p>hidden</p> --><style>p {}</style>
        <SCRIPT>if (a < b) document.write("<h1>x</h1>")</script><noscript>hidden</noscript>
        <p>A&nbsp;&amp; B &#20013;&#x6587; <a title="a > href='bad'" HREF='/a?x=1&amp;y=2'>link</a>
        <img src=/icon alt="Oven"></p><p><b>bold</b> and <em>italic</em></p>"#;
    assert_eq!(
        web_page("text/html", page),
        "A & B 中文 [link](/a?x=1&y=2) ![Oven](/icon)\n\n**bold** and *italic*\n"
    );
}

#[test]
fn web_fetch_renders_nested_lists_tables_and_code() {
    let page = "<ol start='3'><li>one<ul><li>nested</li></ul></li><li>two</li></ol>\
        <table><tr><th>A</th><th>B</th></tr><tr><td>1</td><td>2</td></tr></table>\
        <pre><code>if a &lt; b:\n    f()\n</code></pre>";
    assert_eq!(
        web_page("text/html", page),
        "3. one\n  - nested\n4. two\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n```\nif a < b:\n    f()\n```\n"
    );
}

#[test]
fn web_fetch_recovers_text_and_skips_unclosed_scripts() {
    assert_eq!(
        web_page("text/html", "<p>a < b &unknown; &#xD800;<script>secret"),
        "a < b &unknown; �\n"
    );
    assert_eq!(web_page("text/html", "<!-- unfinished"), "");
    assert_eq!(
        web_page("text/html", "<p>before<a href=\"unfinished"),
        "before\n"
    );
}
