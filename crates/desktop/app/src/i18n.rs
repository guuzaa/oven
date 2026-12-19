pub use oven_ui::i18n::{Caption, Key, Locale};
pub fn token_usage(
    lang: Locale,
    usage: oven_llm::Usage,
    window: Option<u32>,
    provider_ms: u64,
) -> (String, String) {
    fn percent(part: u32, total: u32) -> String {
        if total == 0 {
            return "—".into();
        }
        let tenths = u64::from(part) * 1000 / u64::from(total);
        if part > 0 && tenths == 0 {
            "<0.1%".into()
        } else if tenths.is_multiple_of(10) {
            format!("{}%", tenths / 10)
        } else {
            format!("{}.{}%", tenths / 10, tenths % 10)
        }
    }
    let context = percent(
        usage.input_tokens.saturating_add(usage.output_tokens),
        window.unwrap_or_default(),
    );
    let cache = usage
        .cache_read_tokens
        .map_or_else(|| "—".into(), |read| percent(read, usage.input_tokens));
    let speed = if provider_ms == 0 || usage.output_tokens == 0 {
        "—".into()
    } else {
        format!(
            "{:.1}",
            f64::from(usage.output_tokens) * 1000. / provider_ms as f64
        )
    };
    let (label, hit) = match lang {
        Locale::Zh => ("上下文", "缓存命中"),
        Locale::En => ("Context", "Cache hit"),
        Locale::Ja => ("コンテキスト", "キャッシュヒット"),
        Locale::Ko => ("컨텍스트", "캐시 적중"),
    };
    let summary = format!("{label} {context}");
    let details = format!("{summary}  ·  {hit} {cache}  ·  {speed} tokens/s");
    (summary, details)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_usage_uses_response_time_and_does_not_double_count_cache() {
        let usage = oven_llm::Usage {
            input_tokens: 80,
            output_tokens: 20,
            cache_read_tokens: Some(50),
            reasoning_tokens: 8,
        };
        assert_eq!(
            token_usage(Locale::Zh, usage, Some(400), 500).1,
            "上下文 25%  ·  缓存命中 62.5%  ·  40.0 tokens/s"
        );
        assert_eq!(
            token_usage(Locale::En, usage, None, 0).1,
            "Context —  ·  Cache hit 62.5%  ·  — tokens/s"
        );
        assert!(
            token_usage(Locale::En, usage, Some(200000), 500)
                .0
                .contains("<0.1%")
        );
        assert_eq!(
            token_usage(Locale::Zh, Default::default(), Some(8192), 0).1,
            "上下文 0%  ·  缓存命中 —  ·  — tokens/s"
        );
    }
}
