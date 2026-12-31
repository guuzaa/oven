#[path = "i18n/error.rs"]
pub mod error;
#[path = "i18n/notice.rs"]
pub(crate) mod notice;
use oven_llm::ReasoningEffort;
pub use oven_ui::i18n::{Caption, Key, Locale};

pub(crate) fn effort_label(level: ReasoningEffort, lang: Locale) -> String {
    use ReasoningEffort::{Budget, Default, High, Low, Max, Medium, Minimal, Off, On, XHigh};
    lang.get(match level {
        Default => Key::EffortDefault,
        On => Key::EffortOn,
        Off => Key::EffortOff,
        Minimal => Key::EffortMinimal,
        Low => Key::EffortLow,
        Medium => Key::EffortMedium,
        High => Key::EffortHigh,
        XHigh => Key::EffortExtra,
        Max => Key::EffortMax,
        Budget(tokens) => return tokens.to_string(),
    })
    .to_owned()
}

#[derive(Clone)]
pub struct UsageMeter {
    pub label: &'static str,
    pub fraction: f32,
    pub percent: String,
    pub tokens: String,
    pub speed: Option<String>,
}

impl UsageMeter {
    fn new(label: &'static str, part: u32, total: u32) -> Self {
        let tenths = u64::from(part) * 1000 / u64::from(total);
        Self {
            label,
            fraction: (part as f32 / total as f32).min(1.),
            percent: percent(part, tenths),
            tokens: format!("{part} / {total} tokens"),
            speed: None,
        }
    }

    pub fn details(&self) -> String {
        let mut details = format!("{} {}  ·  {}", self.label, self.percent, self.tokens);
        if let Some(speed) = &self.speed {
            details.push_str("  ·  ");
            details.push_str(speed);
        }
        details
    }
}

fn percent(part: u32, tenths: u64) -> String {
    if part > 0 && tenths == 0 {
        "<0.1%".into()
    } else if tenths.is_multiple_of(10) {
        format!("{}%", tenths / 10)
    } else {
        format!("{}.{}%", tenths / 10, tenths % 10)
    }
}

/// Use cumulative boundaries to keep the three displayed percentages at 100%.
pub fn context_shares(parts: [u32; 3], used: u32) -> [String; 3] {
    let mut sum = 0;
    let mut previous = 0;
    parts.map(|part| {
        sum += u64::from(part);
        let end = (sum * 1000 + u64::from(used) / 2) / u64::from(used);
        let text = percent(part, end - previous);
        previous = end;
        text
    })
}

pub fn token_usage(
    lang: Locale,
    usage: oven_llm::Usage,
    window: Option<u32>,
    provider_ms: u64,
) -> (Option<UsageMeter>, Option<UsageMeter>) {
    let (label, hit) = match lang {
        Locale::Zh => ("上下文", "缓存命中"),
        Locale::En => ("Context", "Cache hit"),
        Locale::Ja => ("コンテキスト", "キャッシュヒット"),
        Locale::Ko => ("컨텍스트", "캐시 적중"),
    };
    let used = usage.input_tokens.saturating_add(usage.output_tokens);
    let context = window.filter(|&limit| limit > 0 && used > 0).map(|limit| {
        let mut meter = UsageMeter::new(label, used, limit);
        if provider_ms > 0 && usage.output_tokens > 0 {
            let speed = f64::from(usage.output_tokens) * 1000. / provider_ms as f64;
            meter.speed = Some(format!("{speed:.1} tokens/s"));
        }
        meter
    });
    let cache = usage
        .cache_read_tokens
        .filter(|_| usage.input_tokens > 0)
        .map(|read| UsageMeter::new(hit, read, usage.input_tokens));
    (context, cache)
}

#[cfg(test)]
mod tests {
    use super::*;
    use oven_llm::Usage;

    #[test]
    fn token_usage_uses_response_time_and_does_not_double_count_cache() {
        let usage = Usage {
            input_tokens: 80,
            output_tokens: 20,
            cache_read_tokens: Some(50),
            reasoning_tokens: 8,
        };
        let (context, cache) = token_usage(Locale::Zh, usage, Some(400), 500);
        let context = context.unwrap();
        let cache = cache.unwrap();
        assert_eq!(context.fraction, 0.25);
        assert_eq!(
            context.details(),
            "上下文 25%  ·  100 / 400 tokens  ·  40.0 tokens/s"
        );
        assert_eq!(cache.fraction, 0.625);
        assert_eq!(cache.details(), "缓存命中 62.5%  ·  50 / 80 tokens");
    }

    #[test]
    fn missing_metrics_are_hidden_independently_of_measured_cache_misses() {
        let mut usage = Usage::default();
        let (context, cache) = token_usage(Locale::En, usage, Some(8192), 0);
        assert!(context.is_none() && cache.is_none());
        usage.input_tokens = 80;
        let (context, cache) = token_usage(Locale::En, usage, Some(8192), 0);
        assert!(context.is_some() && cache.is_none());
        usage.cache_read_tokens = Some(0);
        for window in [None, Some(0)] {
            let (context, cache) = token_usage(Locale::En, usage, window, 0);
            assert!(context.is_none());
            let cache = cache.unwrap();
            assert_eq!(cache.fraction, 0.);
            assert_eq!(cache.details(), "Cache hit 0%  ·  0 / 80 tokens");
        }
        usage.input_tokens = 0;
        assert!(token_usage(Locale::En, usage, None, 0).1.is_none());
    }

    #[test]
    fn shares_use_occupied_context_and_round_to_a_whole() {
        assert_eq!(context_shares([10, 20, 70], 100), ["10%", "20%", "70%"]);
        assert_eq!(context_shares([1, 1, 1], 3), ["33.3%", "33.4%", "33.3%"]);
        assert_eq!(context_shares([0, 0, 100], 100), ["0%", "0%", "100%"]);
    }

    #[test]
    fn percentages_preserve_small_and_almost_complete_values() {
        assert!(
            UsageMeter::new("Context", 1, 200000)
                .details()
                .contains("<0.1%")
        );
        assert!(
            UsageMeter::new("Cache hit", 9999, 10000)
                .details()
                .contains("99.9%")
        );
        assert_eq!(UsageMeter::new("Context", 401, 400).fraction, 1.);
    }
}
