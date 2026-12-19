//! Decode the public models.dev response into Oven's local catalog.
use super::{Catalog, ModelMetadata, Models, ProviderPreset};
use anyhow::{Result, ensure};
use serde_json::Value;

pub(super) fn parse(bytes: &[u8]) -> Result<Catalog> {
    let data: Value = serde_json::from_slice(bytes)?;
    let mut catalog = Catalog::default();
    for (provider, entry) in data.as_object().into_iter().flatten() {
        if provider.is_empty()
            || !provider
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        {
            continue;
        }
        let Some(models) = entry["models"].as_object() else {
            continue;
        };
        let entries: Models = models
            .iter()
            .filter_map(|(id, model)| {
                if id.is_empty()
                    || id.chars().any(char::is_whitespace)
                    || model["id"] != id.as_str()
                {
                    return None;
                }
                let limit = |key: &str| {
                    u32::try_from(model["limit"][key].as_u64()?)
                        .ok()
                        .filter(|v| *v > 0)
                };
                let context = limit("context")?;
                let output = limit("output");
                if output.is_some_and(|n| n > context) {
                    return None;
                }
                let modalities = &model["modalities"];
                if modalities["output"]
                    .as_array()
                    .is_some_and(|a| !a.iter().any(|v| v == "text"))
                {
                    return None;
                }
                let metadata = ModelMetadata {
                    context_window: Some(context),
                    max_output_tokens: output,
                    supports_tools: model["tool_call"].as_bool(),
                    supports_vision: modalities["input"]
                        .as_array()
                        .filter(|a| !a.is_empty())
                        .map(|a| a.iter().any(|v| v == "image")),
                    ..Default::default()
                };
                Some((id.clone(), metadata))
            })
            .collect();
        if !entries.is_empty() {
            catalog.providers.insert(
                provider.clone(),
                ProviderPreset::from_entry(provider, entry),
            );
            catalog.models.insert(provider.clone(), entries);
        }
    }
    ensure!(!catalog.models.is_empty(), "empty model catalog");
    Ok(catalog)
}
