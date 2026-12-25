use crate::desktop::{Field, Key};
use gpui::{App, Entity};
use oven_llm::{EffortSupport, ReasoningEffort};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum ReasoningMode {
    Inherit,
    Unsupported,
    Fixed,
    Toggle,
    Levels,
    Budget,
    Unknown,
}

pub(in crate::desktop) struct ReasoningForm {
    pub mode: ReasoningMode,
    pub levels: Vec<ReasoningEffort>,
    pub min: Entity<Field>,
    pub max: Entity<Field>,
    initial: Option<EffortSupport>,
}

impl ReasoningForm {
    pub fn new(cx: &mut App) -> Self {
        Self {
            mode: ReasoningMode::Inherit,
            levels: Vec::new(),
            min: Field::new(Key::MinBudget, false, cx),
            max: Field::new(Key::MaxBudget, false, cx),
            initial: None,
        }
    }

    pub fn load(
        &mut self,
        support: Option<&EffortSupport>,
        inherited: &EffortSupport,
        cx: &mut App,
    ) {
        use ReasoningEffort::{High, Low, Medium};
        self.initial = support.cloned();
        // Seed the multi-select without turning inherited choices into an override.
        self.levels = match support.unwrap_or(inherited) {
            EffortSupport::Levels(levels) => levels.to_vec(),
            _ => vec![Low, Medium, High],
        };
        let mut bounds = None;
        self.mode = match support {
            None => ReasoningMode::Inherit,
            Some(EffortSupport::Unknown) => ReasoningMode::Unknown,
            Some(EffortSupport::Unsupported) => ReasoningMode::Unsupported,
            Some(EffortSupport::Fixed) => ReasoningMode::Fixed,
            Some(EffortSupport::Toggle) => ReasoningMode::Toggle,
            Some(EffortSupport::Levels(_)) => ReasoningMode::Levels,
            Some(EffortSupport::Budget { min, max }) => {
                bounds = Some([*min, *max]);
                ReasoningMode::Budget
            }
        };
        for (i, field) in [&self.min, &self.max].into_iter().enumerate() {
            let text = bounds.map(|b| b[i].to_string()).unwrap_or_default();
            field.update(cx, |f, cx| f.set(text, cx));
        }
    }

    pub fn toggle(&mut self, level: ReasoningEffort) {
        if self.levels.contains(&level) {
            // "Off" alone isn't a valid ladder. Keep one named level selected.
            if level.is_off() || self.levels.iter().any(|&l| !l.is_off() && l != level) {
                self.levels.retain(|&l| l != level);
            }
        } else {
            self.levels.push(level);
            self.levels.sort_by_key(|l| l.ladder_index());
        }
    }

    pub fn argument(
        &self,
        output: Option<u32>,
        cx: &App,
    ) -> Result<Option<String>, (Key, &Entity<Field>)> {
        let value = match self.mode {
            ReasoningMode::Inherit => return Ok(self.initial.as_ref().map(|_| "-".into())),
            ReasoningMode::Unknown => EffortSupport::Unknown,
            ReasoningMode::Unsupported => EffortSupport::Unsupported,
            ReasoningMode::Fixed => EffortSupport::Fixed,
            ReasoningMode::Toggle => EffortSupport::Toggle,
            ReasoningMode::Levels => EffortSupport::Levels(self.levels.clone().into()),
            ReasoningMode::Budget => {
                let read = |field: &Entity<Field>| {
                    field
                        .read(cx)
                        .text
                        .trim()
                        .parse::<u32>()
                        .ok()
                        .filter(|&n| n > 0)
                };
                let min = read(&self.min).ok_or((Key::InvalidBudget, &self.min))?;
                let max = read(&self.max)
                    .filter(|&n| n >= min)
                    .ok_or((Key::InvalidBudget, &self.max))?;
                if output.is_some_and(|n| min >= n) {
                    return Err((Key::BudgetOutputLimit, &self.min));
                }
                EffortSupport::Budget { min, max }
            }
        };
        if self.initial.as_ref() == Some(&value) {
            return Ok(None);
        }
        Ok(Some(
            oven_models::ReasoningConfigValue(value).into_setup_value(),
        ))
    }
}
