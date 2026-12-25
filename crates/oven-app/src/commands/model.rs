use oven_llm::{ModelId, ParseEffortError, ReasoningEffort, Router, RouterError};

use super::{CommandContext, CommandOutcome, SlashCommand};
use crate::core::error::AppError;

const USAGE: &str = "usage: /model <id> [default|on|none|minimal|low|medium|high|xhigh|max|budget]";

pub struct Model;

/// The result of parsing `/model` arguments: either a request to report
/// the current model, or a validated switch.
pub(crate) enum ModelDirective {
    Query,
    Switch {
        model: String,
        reasoning_effort: Option<ReasoningEffort>,
    },
}

impl Model {
    pub(crate) const NAME: &'static str = "model";

    pub(crate) fn parse_effort(s: &str) -> Result<ReasoningEffort, AppError> {
        s.parse()
            .map_err(|err: ParseEffortError| AppError::Runtime(err.to_string()))
    }

    pub(crate) fn qualify_against(router: &Router, raw: &str) -> Result<String, AppError> {
        let id = ModelId::from(raw);
        let qualified = router.qualify(&id);
        if qualified.vendor().is_some() {
            match router.provider(&qualified) {
                Ok(_) => Ok(qualified.to_string()),
                Err(RouterError::UnknownModel(_) | RouterError::NoProviderRegistered) => {
                    Err(AppError::Runtime(format!(
                        "model '{qualified}' is not available; run /setup to configure that provider"
                    )))
                }
            }
        } else {
            Ok(qualified.to_string())
        }
    }

    /// Renders the "current model" summary shared by the idle `/model`
    /// reply and the mid-turn query path (see `runtime::apply_model_during_turn`).
    pub(crate) fn describe(
        router: &Router,
        model: &str,
        reasoning_effort: Option<ReasoningEffort>,
    ) -> String {
        let id = router.qualify(&ModelId::from(model));
        let resolved = router
            .effort_support(&id)
            .resolve(id.as_str(), reasoning_effort);
        let effort = resolved
            .effective
            .map_or_else(|| "default".to_string(), |e| e.to_string());
        format!("current model: {model} (reasoning effort: {effort})")
    }

    /// Parses `/model` arguments against `router`, qualifying any model id
    /// without requiring `&mut Agent`. An omitted effort restores the target model’s preference.
    pub(crate) fn resolve(router: &Router, args: &str) -> Result<ModelDirective, AppError> {
        let tokens: Vec<&str> = args.split_whitespace().collect();
        let (raw_model, reasoning_effort) = match tokens.as_slice() {
            [] => return Ok(ModelDirective::Query),
            [model] => (*model, None),
            [model, effort] => (*model, Some(Self::parse_effort(effort)?)),
            _ => return Err(AppError::Runtime(USAGE.to_string())),
        };
        Ok(ModelDirective::Switch {
            model: Self::qualify_against(router, raw_model)?,
            reasoning_effort,
        })
    }
}

impl SlashCommand for Model {
    fn name(&self) -> &str {
        Self::NAME
    }

    fn description(&self) -> &'static str {
        "Switch model and reasoning effort: /model <id> [default|on|none|minimal|low|medium|high|xhigh|max|budget]"
    }

    fn execute(&self, cx: &mut CommandContext<'_>, args: &str) -> Result<CommandOutcome, AppError> {
        let agent = cx.agent()?;
        match Self::resolve(&agent.router(), args)? {
            ModelDirective::Query => Ok(CommandOutcome::Reply(Self::describe(
                &agent.router(),
                agent.model().as_str(),
                agent.reasoning_effort(),
            ))),
            ModelDirective::Switch {
                model,
                reasoning_effort,
            } => Ok(CommandOutcome::ModelChanged {
                model,
                reasoning_effort,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::subagent::Subagents;
    use crate::commands::test_support::{fresh_agent, with_context};
    use oven_llm::ProviderName;

    fn run(args: &str) -> Result<CommandOutcome, AppError> {
        with_context(ProviderName::DeepSeek, |cx| Model.execute(cx, args))
    }

    #[test]
    fn no_args_reports_current_settings() {
        let out = run("").unwrap();
        let CommandOutcome::Reply(text) = out else {
            panic!("expected Reply, got {out:?}");
        };
        assert!(text.contains("current model: default"));
        assert!(text.contains("default"));
    }

    #[test]
    fn model_only_leaves_effort_to_target() {
        let mut agent = fresh_agent(ProviderName::DeepSeek);
        agent.set_reasoning_effort(Some(ReasoningEffort::High));
        let subagents = Subagents::bare(agent.id(), agent.router_handle());
        let mut cx = CommandContext::with_agent(&mut agent, &subagents);
        let out = Model.execute(&mut cx, "deepseek-chat").unwrap();
        assert!(matches!(
            out,
            CommandOutcome::ModelChanged {
                ref model,
                reasoning_effort: None,
            } if model == "deepseek/deepseek-chat"
        ));
    }

    #[test]
    fn qualifies_bare_id_and_vendor_alias() {
        let out = run("deepseek-v4-flash").unwrap();
        assert!(matches!(
            out,
            CommandOutcome::ModelChanged { ref model, .. } if model == "deepseek/deepseek-v4-flash"
        ));
        let out = run("deepseek/deepseek-v4-flash:responses").unwrap();
        assert!(matches!(
            out,
            CommandOutcome::ModelChanged { ref model, .. } if model == "deepseek/deepseek-v4-flash:responses"
        ));
    }

    #[test]
    fn cross_vendor_slug_errors() {
        let err = run("xai/grok-4.6").unwrap_err();
        assert!(err.to_string().contains("run /setup"));
        let err = run("grok/grok-4.6").unwrap_err();
        assert!(err.to_string().contains("xai/grok-4.6"));
        assert!(err.to_string().contains("run /setup"));
    }

    #[test]
    fn effort_is_parsed_case_insensitively() {
        for (raw, expected) in [
            ("none", ReasoningEffort::Off),
            ("LOW", ReasoningEffort::Low),
            ("Medium", ReasoningEffort::Medium),
            ("high", ReasoningEffort::High),
        ] {
            let out = run(&format!("gpt-4o {raw}")).unwrap();
            assert!(
                matches!(
                    out,
                    CommandOutcome::ModelChanged {
                        ref model,
                        reasoning_effort: Some(e),
                    } if e == expected && model == "deepseek/gpt-4o"
                ),
                "{raw}"
            );
        }
    }

    #[test]
    fn invalid_effort_errors() {
        let err = run("gpt-4o turbo").unwrap_err();
        assert!(err.to_string().contains("invalid reasoning effort"));
    }

    #[test]
    fn too_many_tokens_error() {
        let err = run("gpt-4o high extra").unwrap_err();
        assert!(err.to_string().contains("usage:"));
    }
}
