use oven_llm::{ModelId, canonical_vendor};

use super::{CommandContext, CommandOutcome, SlashCommand};
use crate::core::config::{ModelMetadata, ProviderConfig};
use crate::core::error::AppError;

pub struct Setup;

impl Setup {
    fn parse(args: &str) -> Result<ProviderConfig, AppError> {
        let mut cfg = ProviderConfig::default();
        let mut limits = ModelMetadata::default();
        for token in args.split_whitespace() {
            let Some((key, value)) = token.split_once('=') else {
                return Err(AppError::Runtime(format!(
                    "invalid argument '{token}'; usage: /setup name=... api_key=..."
                )));
            };
            if value.is_empty() {
                return Err(AppError::Runtime(format!("empty value for '{key}'")));
            }
            match key {
                "name" => cfg.name = Some(canonical_vendor(value)),
                "model" => cfg.model = Some(value.to_owned()),
                "context_window" | "max_output_tokens" => {
                    let n = value
                        .parse::<u32>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or_else(|| {
                            AppError::Runtime(format!("{key} must be a positive integer"))
                        })?;
                    if key == "context_window" {
                        limits.context_window = Some(n);
                    } else {
                        limits.max_output_tokens = Some(n);
                    }
                }
                "api_key" => cfg.api_key = Some(value.to_string()),
                "base_url" => cfg.base_url = Some(value.to_string()),
                "protocol" => {
                    cfg.protocol =
                        Some(ProviderConfig::parse_protocol(value).ok_or_else(|| {
                            AppError::Runtime(format!(
                                "invalid protocol '{value}'; expected completions or responses"
                            ))
                        })?);
                }
                "kind" => {
                    return Err(AppError::Runtime(
                        "kind is no longer used; known providers pick a protocol automatically"
                            .into(),
                    ));
                }
                _ => {
                    return Err(AppError::Runtime(format!(
                        "unknown field '{key}'; expected name, api_key, base_url, protocol, model, context_window or max_output_tokens"
                    )));
                }
            }
        }
        if limits.context_window.is_some() || limits.max_output_tokens.is_some() {
            let model = cfg
                .model
                .as_deref()
                .ok_or_else(|| AppError::Runtime("model is required for token limits".into()))?;
            if matches!((limits.context_window, limits.max_output_tokens), (Some(window), Some(output)) if output > window)
            {
                return Err(AppError::Runtime(
                    "max_output_tokens exceeds context_window".into(),
                ));
            }
            cfg.models
                .insert(ModelId::from(model).wire_id().to_owned(), limits);
        }
        cfg.normalize();
        Ok(cfg)
    }
}

impl SlashCommand for Setup {
    fn name(&self) -> &'static str {
        "setup"
    }

    fn description(&self) -> &'static str {
        "Configure provider: /setup name=... api_key=..."
    }

    fn execute(&self, cx: &mut CommandContext<'_>, args: &str) -> Result<CommandOutcome, AppError> {
        if args.trim().is_empty() {
            return Ok(CommandOutcome::Reply(format!(
                "current model: {}\nusage: /setup name=<provider> api_key=<key>",
                cx.agent()?.model().as_str()
            )));
        }
        Ok(CommandOutcome::ProviderChanged {
            provider: Self::parse(args)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capabilities::subagent::Subagents;
    use async_trait::async_trait;
    use futures::stream::BoxStream;
    use oven_agent::Agent;
    use oven_llm::{
        CallOptions, ModelId, ModelInfo, Provider, ProviderError, ProviderKind, ProviderName,
        Request, Response, Result as LlmResult, Router, StreamEvent,
    };

    struct MockProvider;

    #[async_trait]
    impl Provider for MockProvider {
        async fn complete(&self, _req: &Request, _options: &CallOptions) -> LlmResult<Response> {
            Err(ProviderError::Api {
                status: 500,
                body: "unused".into(),
            })
        }

        async fn stream(
            &self,
            _req: &Request,
            _options: &CallOptions,
        ) -> LlmResult<BoxStream<'static, LlmResult<StreamEvent>>> {
            Err(ProviderError::Api {
                status: 500,
                body: "unused".into(),
            })
        }

        fn resolve_model(&self, _id: &ModelId) -> Option<&ModelInfo> {
            None
        }

        fn provider_name(&self) -> ProviderName {
            ProviderName::Custom("mock".into())
        }
    }

    fn fresh_agent() -> Agent {
        let mut router = Router::new();
        router.register(Box::new(MockProvider));
        Agent::new(router, Vec::new())
    }

    fn run(args: &str) -> Result<CommandOutcome, AppError> {
        with_context(|cx| Setup.execute(cx, args))
    }

    fn with_context<T>(run: impl FnOnce(&mut CommandContext<'_>) -> T) -> T {
        let mut agent = fresh_agent();
        let subagents = Subagents::bare(agent.id(), agent.router_handle());
        run(&mut CommandContext::with_agent(&mut agent, &subagents))
    }

    #[test]
    fn no_args_reports_usage() {
        let out = run("").unwrap();
        let CommandOutcome::Reply(text) = out else {
            panic!("expected Reply, got {out:?}");
        };
        assert!(text.contains("current model: default"));
        assert!(text.contains("usage: /setup"));
        assert!(!text.contains("kind="));
    }

    #[test]
    fn parses_all_fields() {
        let out = run("name=deepseek api_key=sk-test").unwrap();
        match out {
            CommandOutcome::ProviderChanged { provider } => {
                assert_eq!(provider.name.as_deref(), Some("deepseek"));
                assert!(provider.protocol.is_none());
                assert_eq!(provider.api_key.as_deref(), Some("sk-test"));
                assert!(provider.model.is_none());
                assert!(provider.base_url.is_none());
            }
            other => panic!("expected ProviderChanged, got {other:?}"),
        }
    }

    #[test]
    fn grok_name_canonicalizes_to_xai() {
        let out = run("name=grok api_key=xai-key").unwrap();
        match out {
            CommandOutcome::ProviderChanged { provider } => {
                assert_eq!(provider.name.as_deref(), Some("xai"));
            }
            other => panic!("expected ProviderChanged, got {other:?}"),
        }
    }

    #[test]
    fn custom_protocol_is_kept() {
        let out = run("name=my-proxy protocol=responses api_key=sk").unwrap();
        match out {
            CommandOutcome::ProviderChanged { provider } => {
                assert_eq!(provider.name.as_deref(), Some("my-proxy"));
                assert_eq!(provider.protocol, Some(ProviderKind::Responses));
            }
            other => panic!("expected ProviderChanged, got {other:?}"),
        }
    }

    #[test]
    fn model_limits_apply_only_to_the_selected_model() {
        let cfg = Setup::parse(
            "context_window=128000 name=proxy model=proxy/local max_output_tokens=8192",
        )
        .unwrap();
        assert_eq!(cfg.model.as_deref(), Some("local"));
        assert_eq!(cfg.models["local"].context_window, Some(128000));
        assert_eq!(cfg.models["local"].max_output_tokens, Some(8192));
        assert_eq!(cfg.metadata.context_window, None);
        for args in [
            "context_window=1",
            "model=x context_window=0",
            "model=x max_output_tokens=-1",
            "model=x context_window=2 max_output_tokens=3",
        ] {
            assert!(Setup::parse(args).is_err(), "{args}");
        }
    }

    #[test]
    fn kind_is_rejected() {
        let err = run("kind=chat").unwrap_err();
        assert!(err.to_string().contains("kind is no longer used"));
    }

    #[test]
    fn unknown_field_errors() {
        let err = run("foo=bar").unwrap_err();
        assert!(err.to_string().contains("unknown field"));
    }

    #[test]
    fn bare_token_errors() {
        let err = run("deepseek").unwrap_err();
        assert!(err.to_string().contains("invalid argument"));
    }

    #[test]
    fn empty_value_errors() {
        let err = run("name=").unwrap_err();
        assert!(err.to_string().contains("empty value"));
    }
}
