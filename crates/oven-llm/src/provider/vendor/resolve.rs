//! 归一化：把请求里的推理意图按模型能力收敛成 wire 上能说的话。
//!
//! 规则只有一处在这里：意图（用户要什么）加能力（模型能表达什么）得出
//! 归一化意图，再按厂商方言拆到各通道上。

use crate::domain::ReasoningEffort;

use super::Dialect;
use super::capability::EffortSupport;

/// 归一化后的推理意图：与 wire 无关，只说"关还是开、开到什么程度"。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReasoningIntent {
    /// 不表态：不发任何推理字段，交给上游默认。
    Unset,
    /// 关闭推理。
    Off,
    /// 开启推理，不指定档位。
    On,
    /// 开启推理，指定档位。
    At(ReasoningEffort),
}

/// 各通道上最终要发的值。`None` = 该通道不发。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Channels {
    /// 档位通道上的词（`reasoning_effort` / `reasoning.effort`）。
    pub level: Option<&'static str>,
    /// 开关通道上的值（`thinking.type`）。
    pub toggle: Option<bool>,
    pub budget_tokens: Option<u32>,
}

/// The value shown by clients and used by the transport. A named budget
/// preset stays named in the UI until the request output limit is known.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedReasoning {
    pub requested: Option<ReasoningEffort>,
    pub effective: Option<ReasoningEffort>,
}

impl EffortSupport {
    pub fn resolve(&self, model: &str, requested: Option<ReasoningEffort>) -> ResolvedReasoning {
        use ReasoningEffort::{Default, Off, On};
        let requested = requested.filter(|e| *e != Default);
        let effective = match self.intent(model, requested) {
            ReasoningIntent::Unset => None,
            ReasoningIntent::Off => Some(Off),
            ReasoningIntent::On => Some(On),
            ReasoningIntent::At(level) => Some(level),
        };
        ResolvedReasoning {
            requested,
            effective,
        }
    }

    pub(crate) fn intent(
        &self,
        model: &str,
        requested: Option<ReasoningEffort>,
    ) -> ReasoningIntent {
        use ReasoningEffort::{High, Medium};
        let mapped = match requested {
            Some(Medium)
                if (model == "deepseek" || model.starts_with("deepseek/"))
                    && !self.levels().contains(&Medium)
                    && self.levels().contains(&High) =>
            {
                Some(High)
            }
            other => other,
        };
        resolve_reasoning(mapped, self)
    }
}

/// 把请求意图按模型能力归一化。
///
/// - `Unknown`：不干预，原样通过。
/// - `Unsupported`：不发任何推理字段。
/// - `Toggle`：档位请求折叠成"开启"，关闭保持关闭。
/// - `Levels(S)`：档位按强度钳到 `S` 里不强于请求的最高档；请求比 `S` 里
///   最弱的还弱时取 `S` 里最弱的档；`S` 不含 `Off` 时"关闭"降到最弱的档。
pub fn resolve_reasoning(
    intent: Option<ReasoningEffort>,
    support: &EffortSupport,
) -> ReasoningIntent {
    let Some(requested) = intent.filter(|e| *e != ReasoningEffort::Default) else {
        return ReasoningIntent::Unset;
    };
    if matches!(requested, ReasoningEffort::Budget(_))
        && !matches!(support, EffortSupport::Budget { .. })
    {
        return ReasoningIntent::Unset;
    }
    match support {
        EffortSupport::Budget { min, max } => match requested {
            ReasoningEffort::Off => ReasoningIntent::Off,
            ReasoningEffort::Budget(n) => {
                ReasoningIntent::At(ReasoningEffort::Budget(n.max(*min).min(*max)))
            }
            ReasoningEffort::On => ReasoningIntent::At(ReasoningEffort::Low),
            other => ReasoningIntent::At(other),
        },
        EffortSupport::Unknown => match requested {
            ReasoningEffort::Off => ReasoningIntent::Off,
            ReasoningEffort::On => ReasoningIntent::On,
            other => ReasoningIntent::At(other),
        },
        EffortSupport::Unsupported | EffortSupport::Fixed => ReasoningIntent::Unset,
        EffortSupport::Toggle => match requested {
            ReasoningEffort::Off => ReasoningIntent::Off,
            _ => ReasoningIntent::On,
        },
        EffortSupport::Levels(supported) => match requested {
            ReasoningEffort::Off if supported.contains(&ReasoningEffort::Off) => {
                ReasoningIntent::Off
            }
            other => {
                clamp_level(other, supported).map_or(ReasoningIntent::Unset, ReasoningIntent::At)
            }
        },
    }
}

/// 按方言把归一化意图拆到各通道上。
///
/// 模型的能力说了算：只有开关的模型走开关通道，有档位的模型走档位通道。
/// 能力未知时才问厂商方言——那是"我们不知道这个模型"时的兜底。
pub fn channels(intent: ReasoningIntent, dialect: Dialect, support: &EffortSupport) -> Channels {
    let budget_tokens = if let (EffortSupport::Budget { min, max }, ReasoningIntent::At(effort)) =
        (support, intent)
    {
        let percent = [5, 10, 25, 50, 75, 95];
        Some(effort.budget_tokens().unwrap_or_else(|| {
            let fraction = percent[effort.ladder_index().unwrap_or_default()];
            ((u64::from(*max) * fraction / 100) as u32)
                .max(*min)
                .min(*max)
        }))
    } else {
        None
    };
    let (level, toggle) = match intent {
        ReasoningIntent::Unset => (None, None),
        ReasoningIntent::Off => (Some("none"), Some(false)),
        ReasoningIntent::On => (None, Some(true)),
        ReasoningIntent::At(effort) => (effort.keyword(), Some(true)),
    };
    let (level, toggle) = match support {
        EffortSupport::Toggle | EffortSupport::Budget { .. } => (None, toggle),
        EffortSupport::Levels(_) => (level, None),
        EffortSupport::Unsupported | EffortSupport::Fixed => (None, None),
        _ => match dialect {
            Dialect::Level => (level, None),
            Dialect::Toggle => (None, toggle),
            Dialect::Both => (level, toggle),
        },
    };
    Channels {
        level,
        toggle,
        budget_tokens,
    }
}

/// 把档位钳到模型支持的集合里。
///
/// 取不强于请求的最高档；请求（`Off` 或预算）不在强度阶梯上时，取集合里
/// 最弱的档。集合里没有可用档位时返回 `None`。
pub fn clamp_level(
    requested: ReasoningEffort,
    supported: &[ReasoningEffort],
) -> Option<ReasoningEffort> {
    match requested.ladder_index() {
        Some(requested_rank) => supported
            .iter()
            .copied()
            .filter(|level| {
                level
                    .ladder_index()
                    .is_some_and(|rank| rank <= requested_rank)
            })
            .max_by_key(|level| level.ladder_index())
            .or_else(|| weakest_level(supported)),
        None => weakest_level(supported),
    }
}

/// 集合里最弱的档。`Off` 不是档位，不参与。
fn weakest_level(supported: &[ReasoningEffort]) -> Option<ReasoningEffort> {
    supported
        .iter()
        .copied()
        .filter(|level| level.ladder_index().is_some())
        .min_by_key(|level| level.ladder_index())
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;
    use ReasoningEffort::{Budget, High, Low, Max, Medium, Off};
    use ReasoningIntent::{At, On, Unset};

    #[track_caller]
    fn assert_resolution(
        requested: ReasoningEffort,
        support: &EffortSupport,
        expected: ReasoningIntent,
    ) {
        assert_eq!(
            resolve_reasoning(Some(requested), support),
            expected,
            "{requested:?} on {support:?}"
        );
    }

    #[track_caller]
    fn assert_dialect(
        intent: ReasoningIntent,
        dialect: Dialect,
        level: Option<&'static str>,
        toggle: Option<bool>,
    ) {
        assert_eq!(
            channels(intent, dialect, &EffortSupport::Unknown),
            Channels {
                level,
                toggle,
                budget_tokens: None
            }
        );
    }

    fn levels(levels: &[ReasoningEffort]) -> EffortSupport {
        EffortSupport::Levels(Cow::Owned(levels.to_vec()))
    }

    #[test]
    fn an_unset_intent_stays_unset_whatever_the_model_supports() {
        for support in [
            EffortSupport::Unknown,
            EffortSupport::Unsupported,
            EffortSupport::Toggle,
            levels(&[Low]),
        ] {
            assert_eq!(resolve_reasoning(None, &support), Unset);
        }
    }

    #[test]
    fn an_unsupported_model_sends_nothing() {
        assert_resolution(High, &EffortSupport::Unsupported, Unset);
        assert_resolution(Off, &EffortSupport::Unsupported, Unset);
    }

    #[test]
    fn an_unknown_model_passes_the_intent_through() {
        assert_resolution(High, &EffortSupport::Unknown, At(High));
        assert_resolution(Off, &EffortSupport::Unknown, ReasoningIntent::Off);
    }

    #[test]
    fn a_toggle_only_model_folds_a_level_into_on() {
        assert_resolution(High, &EffortSupport::Toggle, On);
        assert_resolution(Off, &EffortSupport::Toggle, ReasoningIntent::Off);
    }

    #[test]
    fn a_level_is_clamped_down_to_the_supported_set() {
        let support = levels(&[Low, High]);
        assert_resolution(Medium, &support, At(Low));
        assert_resolution(Max, &support, At(High));
        assert_resolution(High, &support, At(High));
    }

    #[test]
    fn a_level_weaker_than_the_whole_set_falls_to_the_weakest() {
        let support = levels(&[Medium, High]);
        assert_resolution(Low, &support, At(Medium));
    }

    #[test]
    fn a_set_without_off_lowers_the_request_to_the_weakest_level() {
        let support = levels(&[Low, High]);
        assert_resolution(Off, &support, At(Low));
    }

    #[test]
    fn a_set_with_off_keeps_the_request_off() {
        let support = levels(&[Off, Low]);
        assert_resolution(Off, &support, ReasoningIntent::Off);
    }

    #[test]
    fn a_budget_is_not_a_named_level() {
        let support = levels(&[Low, High]);
        assert_resolution(Budget(2048), &support, Unset);
    }

    #[test]
    fn the_level_dialect_fills_only_the_level_channel() {
        assert_dialect(At(High), Dialect::Level, Some("high"), None);
    }

    #[test]
    fn the_toggle_dialect_fills_only_the_toggle_channel() {
        assert_dialect(At(High), Dialect::Toggle, None, Some(true));
    }

    #[test]
    fn the_permissive_dialect_fills_both_channels() {
        assert_dialect(At(High), Dialect::Both, Some("high"), Some(true));
    }

    #[test]
    fn off_fills_the_level_channel_with_none_and_the_toggle_with_false() {
        assert_dialect(
            ReasoningIntent::Off,
            Dialect::Both,
            Some("none"),
            Some(false),
        );
    }

    #[test]
    fn on_fills_the_toggle_channel_only() {
        assert_dialect(On, Dialect::Both, None, Some(true));
    }

    #[test]
    fn a_model_with_levels_uses_the_level_channel_whatever_the_dialect() {
        let support = levels(&[Low, High]);
        let channels = channels(At(High), Dialect::Both, &support);
        assert_eq!(channels.level, Some("high"));
        assert_eq!(channels.toggle, None);
    }

    #[test]
    fn a_switch_only_model_uses_the_switch_channel_whatever_the_dialect() {
        let channels = channels(At(High), Dialect::Both, &EffortSupport::Toggle);
        assert_eq!(channels.level, None);
        assert_eq!(channels.toggle, Some(true));
    }

    #[test]
    fn a_budget_has_no_level_word() {
        assert_dialect(At(Budget(2048)), Dialect::Both, None, Some(true));
    }

    fn assert_channels(
        resolved: ReasoningIntent,
        support: &EffortSupport,
        channels: Channels,
        label: &str,
    ) {
        // 不表态与不支持都不发任何字段。
        if matches!(resolved, Unset) {
            assert_eq!(channels, Channels::default(), "{label}");
        }

        // 档位通道上的词要么是"关闭"，要么在模型支持的集合里；能力未知的模型
        // 不干预，原样通过。
        if let Some(word) = channels.level {
            let allowed = word == "none"
                || matches!(support, EffortSupport::Unknown)
                || support
                    .levels()
                    .iter()
                    .any(|level| level.keyword() == Some(word));
            assert!(allowed, "{label}: {word}");
        }

        // 开关关掉时，档位通道要么说"关闭"，要么不说话。
        if channels.toggle == Some(false) {
            assert!(
                matches!(channels.level, None | Some("none")),
                "{label}: {:?}",
                channels.level
            );
        }
    }

    /// 意图 × 能力 × 方言：每个组合都过一遍，三条不变量全程成立。
    #[test]
    fn the_matrix_pins_every_combination() {
        let supports = [
            ("unknown", EffortSupport::Unknown),
            ("unsupported", EffortSupport::Unsupported),
            ("toggle", EffortSupport::Toggle),
            ("levels", levels(&[Off, Low, High])),
        ];
        let intents = [
            ("unset", None),
            ("off", Some(Off)),
            ("low", Some(Low)),
            ("high", Some(High)),
            ("max", Some(Max)),
            ("budget", Some(Budget(2048))),
        ];
        let dialects = [
            ("level", Dialect::Level),
            ("toggle", Dialect::Toggle),
            ("both", Dialect::Both),
        ];

        for (support_name, support) in &supports {
            for (intent_name, intent) in &intents {
                let resolved = resolve_reasoning(*intent, support);
                for (dialect_name, dialect) in &dialects {
                    let channels = channels(resolved, *dialect, support);
                    let label = format!("{support_name} × {intent_name} × {dialect_name}");
                    assert_channels(resolved, support, channels, &label);
                }
            }
        }
    }
}
