use oven_llm::canonical_vendor;

use super::{CommandContext, CommandOutcome, SlashCommand};
use crate::core::config::{ModelMetadata, ProviderConfig};
use crate::core::error::AppError;

pub struct Setup;

/// Parse the same provider options before opening a project as in a chat.
pub fn parse_provider_setup(args: &str) -> Result<ProviderConfig, AppError> {
    Setup::parse(args)
}

impl Setup {
    fn parse(args: &str) -> Result<ProviderConfig, AppError> {
        Self::request(args).map(|(config, _)| config)
    }

    fn request(args: &str) -> Result<(ProviderConfig, bool), AppError> {
        let mut cfg = ProviderConfig::default();
        let mut activate = true;
        let mut metadata = ModelMetadata::default();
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
                "activate" => {
                    activate = value
                        .parse()
                        .map_err(|_| AppError::Runtime("activate must be true or false".into()))?;
                }
                "name" => cfg.name = Some(canonical_vendor(value)),
                "model" => cfg.model = Some(value.to_owned()),
                "reasoning" | "model_reasoning" => {
                    let target = if key == "reasoning" {
                        &mut cfg.metadata
                    } else {
                        &mut metadata
                    };
                    target.clear_reasoning = value == "-";
                    target.reasoning = (!target.clear_reasoning)
                        .then(|| value.parse())
                        .transpose()
                        .map_err(|msg: &str| AppError::Runtime(msg.into()))?;
                }
                "context_window" | "max_output_tokens" => {
                    let n = value
                        .parse::<u32>()
                        .ok()
                        .filter(|&n| n > 0)
                        .ok_or_else(|| {
                            AppError::Runtime(format!("{key} must be a positive integer"))
                        })?;
                    if key == "context_window" {
                        metadata.context_window = Some(n);
                    } else {
                        metadata.max_output_tokens = Some(n);
                    }
                }
                "api_key" => cfg.api_key = Some(value.to_string()),
                "base_url" => cfg.base_url = Some(value.to_string()),
                "alternate_url" if value == "-" => cfg.alternate_urls = Some(Vec::new()),
                "alternate_url" => cfg
                    .alternate_urls
                    .get_or_insert_default()
                    .push(value.into()),
                "protocol" => {
                    cfg.protocol =
                        Some(ProviderConfig::parse_protocol(value).ok_or_else(|| {
                            AppError::Runtime(format!(
                                "invalid protocol '{value}'; expected completions, responses, messages, llamacpp or ollama"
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
                        "unknown field '{key}'; expected name, api_key, base_url, alternate_url, protocol, model, context_window, max_output_tokens, reasoning, model_reasoning or activate"
                    )));
                }
            }
        }
        if !metadata.is_empty() {
            let model = cfg
                .model
                .as_deref()
                .ok_or_else(|| AppError::Runtime("model is required for model settings".into()))?;
            if matches!((metadata.context_window, metadata.max_output_tokens), (Some(window), Some(output)) if output > window)
            {
                return Err(AppError::Runtime(
                    "max_output_tokens exceeds context_window".into(),
                ));
            }
            cfg.models.insert(model.to_owned(), metadata);
        }
        cfg.normalize();
        if !activate && cfg.name.is_none() {
            return Err(AppError::Runtime(
                "name is required when activate=false".into(),
            ));
        }
        if cfg.name.is_some()
            && let Some(id) = cfg.model.clone()
        {
            cfg.remember_model(&id);
        }
        Ok((cfg, activate))
    }
}

impl SlashCommand for Setup {
    fn name(&self) -> &'static str {
        "setup"
    }

    fn description(&self) -> &'static str {
        "Configure provider: /setup name=... [model=...] [api_key=...]"
    }

    fn execute(&self, cx: &mut CommandContext<'_>, args: &str) -> Result<CommandOutcome, AppError> {
        if args.trim().is_empty() {
            return Ok(CommandOutcome::Reply(format!(
                "current model: {}\nusage: /setup name=<provider> [model=<id>] [api_key=<key>]",
                cx.agent()?.model().as_str()
            )));
        }
        let (provider, activate) = Self::request(args)?;
        Ok(CommandOutcome::ProviderChanged {
            provider: Box::new(provider),
            activate,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::test_support::with_context;
    use oven_llm::ProviderKind;
    use oven_llm::ProviderName;

    fn run(args: &str) -> Result<CommandOutcome, AppError> {
        with_context(ProviderName::Custom("mock".into()), |cx| {
            Setup.execute(cx, args)
        })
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
            CommandOutcome::ProviderChanged { provider, activate } => {
                assert!(activate);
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
    fn saving_without_switching_requires_a_named_provider() {
        assert!(matches!(
            run("name=ollama model=local activate=false"),
            Ok(CommandOutcome::ProviderChanged {
                activate: false,
                ..
            })
        ));
        assert!(run("model=other activate=false").is_err());
        assert!(run("name=ollama activate=maybe").is_err());
    }

    #[test]
    fn grok_name_canonicalizes_to_xai() {
        let out = run("name=grok api_key=xai-key").unwrap();
        match out {
            CommandOutcome::ProviderChanged { provider, .. } => {
                assert_eq!(provider.name.as_deref(), Some("xai"));
            }
            other => panic!("expected ProviderChanged, got {other:?}"),
        }
    }

    #[test]
    fn custom_protocol_is_kept() {
        let out = run("name=my-proxy protocol=responses api_key=sk").unwrap();
        match out {
            CommandOutcome::ProviderChanged { provider, .. } => {
                assert_eq!(provider.name.as_deref(), Some("my-proxy"));
                assert_eq!(provider.protocol, Some(ProviderKind::Responses));
            }
            other => panic!("expected ProviderChanged, got {other:?}"),
        }
    }

    #[test]
    fn gateway_keeps_upstream_model_namespace() {
        let mut cfg =
            Setup::parse("name=openrouter model=openrouter/acme/chat context_window=12345")
                .unwrap();
        cfg.normalize();
        assert_eq!(cfg.effective_model(), "openrouter/acme/chat");
        assert_eq!(
            cfg.models["openrouter/acme/chat"].context_window,
            Some(12345)
        );
        assert_eq!(
            oven_llm::ModelId::from(cfg.effective_model().as_str()).wire_id(),
            "acme/chat"
        );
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
    fn reasoning_rejects_invalid_overrides() {
        for args in [
            "model_reasoning=toggle",
            "model_reasoning=-",
            "reasoning=none",
            "reasoning=high,on",
            "reasoning=low,typo",
            "reasoning=0..8192",
            "reasoning=100..99",
            "reasoning=default",
        ] {
            assert!(Setup::parse(args).is_err(), "{args}");
        }
    }

    #[test]
    fn unsupported_protocol_lists_the_accepted_choices() {
        let error = run("protocol=other").unwrap_err();
        assert!(
            error
                .to_string()
                .contains("expected completions, responses, messages, llamacpp or ollama")
        );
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
