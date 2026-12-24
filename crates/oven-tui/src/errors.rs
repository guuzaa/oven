use oven_errors::{Code, Language};

pub(crate) fn message(code: Code) -> &'static str {
    let language = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok())
        .find(|value| !value.is_empty())
        .and_then(|tag| Language::parse(&tag))
        .unwrap_or(Language::En);
    code.text(language)
}
