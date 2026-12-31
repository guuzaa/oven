//! Translate built-in command receipts without changing the raw text used for copying.
use super::{Key, Locale, effort_label};
use crate::model::watch;

pub(crate) fn plugin_updates(lang: Locale, line: &str) -> Option<String> {
    let count = line
        .strip_prefix("Plugin updates pending (")?
        .strip_suffix(')')?;
    let n = count.parse::<usize>().ok()?;
    Some(lang.get(Key::PluginUpdates).replace("{}", &n.to_string()))
}

pub(crate) fn localized(lang: Locale, text: &str) -> Option<String> {
    if let Some((line, body)) = text.split_once('\n') {
        let line = line.trim_end_matches('\r');
        if let Some(path) = body.strip_prefix("saved to ")
            && !path.contains('\n')
            && (line == "provider unchanged" || line.starts_with("provider updated ("))
        {
            let summary = localized(lang, line)?;
            let location = lang.get(Key::ProviderSavedAt).replace("{}", path);
            return Some(format!("{summary}\n{location}"));
        }
        if line.starts_with("model switched to ") {
            return Some(format!("{}\n{body}", localized(lang, line)?));
        }
        return watch::notification(lang, text);
    }
    let key = match text {
        "planning on" => Key::PlanningEnabled,
        "planning off" => Key::PlanningDisabled,
        "ask restrictions on" => Key::AskRestrictedOn,
        "ask restrictions off" => Key::AskRestrictedOff,
        "Plugins refreshed" => Key::PluginsRefreshed,
        "provider updated" => Key::ProviderUpdated,
        "provider unchanged" => Key::ProviderUnchanged,
        _ => {
            if let Some(model) = text.strip_prefix("model switched to ") {
                let switched = lang.get(Key::ModelSwitched);
                if let Some((name, effort)) = model
                    .strip_suffix(')')
                    .and_then(|s| s.rsplit_once(" (effort: "))
                    && let Ok(level) = effort.parse()
                {
                    return Some(format!(
                        "{switched} {name} ({} · {})",
                        lang.get(Key::Effort),
                        effort_label(level, lang)
                    ));
                }
                return Some(format!("{switched} {model}"));
            }
            if let Some(name) = text.strip_prefix("mode switched to ") {
                let mode = match name {
                    "ptc" => "PTC",
                    "agent" => "Agent",
                    "plan" => "Plan",
                    "ask" => "Ask",
                    _ => name,
                };
                return Some(lang.get(Key::ModeSwitched).replace("{}", mode));
            }
            if let Some(fields) = text
                .strip_prefix("provider updated (")
                .and_then(|s| s.strip_suffix(')'))
            {
                return Some(format!("{} ({fields})", lang.get(Key::ProviderUpdated)));
            }
            return plugin_updates(lang, text).or_else(|| watch::notification(lang, text));
        }
    };
    Some(lang.get(key).to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Locale, localized, plugin_updates};

    #[test]
    fn known_receipts_are_localized_without_rewriting_external_output() {
        for lang in Locale::ALL {
            for raw in [
                "planning on",
                "planning off",
                "ask restrictions on",
                "ask restrictions off",
                "Plugins refreshed",
                "provider updated",
            ] {
                assert!(
                    localized(lang, raw)
                        .is_some_and(|s| !s.is_empty() && (lang == Locale::En || s != raw))
                );
            }
            assert!(
                localized(lang, "mode switched to my-agent")
                    .unwrap()
                    .contains("my-agent")
            );
            assert!(
                localized(lang, "model switched to host/name (effort: high)")
                    .unwrap()
                    .contains("host/name")
            );
            assert!(
                plugin_updates(lang, "Plugin updates pending (17)")
                    .unwrap()
                    .contains("17")
            );
            let saved = localized(
                lang,
                "provider updated (name=sample)\nsaved to /sample/config.toml",
            )
            .unwrap();
            assert!(saved.contains("name=sample") && saved.contains("/sample/config.toml"));
            assert!(localized(lang, "Plugin updates pending (many)").is_none());
            assert!(localized(lang, "planning on\ncustom output").is_none());
        }
        assert_eq!(
            localized(Locale::Zh, "model switched to host/name (effort: high)").as_deref(),
            Some("已切换模型 host/name (推理强度 · 高)")
        );
        assert_eq!(
            localized(Locale::Zh, "Plugin updates pending (2)").as_deref(),
            Some("有 2 个插件待更新")
        );
    }
}
