use serde::{Deserialize, Deserializer, de::Error};
use std::{
    collections::BTreeMap,
    sync::{LazyLock, OnceLock},
};

struct Command {
    source: &'static str,
    description: OnceLock<Result<String, String>>,
}

static COMMANDS: LazyLock<BTreeMap<&str, Command>> = LazyLock::new(|| {
    let scripts: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/commands.rs"));
    scripts
        .iter()
        .map(|&(name, source)| {
            (
                name,
                Command {
                    source,
                    description: OnceLock::new(),
                },
            )
        })
        .collect()
});

pub fn command_source(name: &str) -> Option<&'static str> {
    COMMANDS.get(name).map(|command| command.source)
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<(String, String)>, D::Error> {
    let names = Vec::<String>::deserialize(d)?;
    let mut commands = Vec::new();
    for name in names {
        let command = COMMANDS
            .get(name.as_str())
            .ok_or_else(|| D::Error::custom(format!("unknown bundled command {name}")))?;
        if commands.iter().any(|(key, _)| key == &name) {
            return Err(D::Error::custom(format!(
                "duplicate bundled command {name}"
            )));
        }
        let description = command
            .description
            .get_or_init(|| crate::plugin::command_description(&name, command.source))
            .as_ref()
            .map_err(D::Error::custom)?;
        commands.push((name, description.clone()));
    }
    Ok(commands)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::load;
    use oven_plugin::Runtime;

    #[tokio::test]
    async fn selected_commands_match_their_runtime_registration() {
        assert!(COMMANDS.contains_key("loop"));
        for name in COMMANDS.keys() {
            let profile = load(false, &format!("oven.setCommands([{name:?}])")).unwrap();
            let source = command_source(name).unwrap();
            let plugin = crate::JsRuntime
                .load(source.into(), Box::new(|_| {}))
                .await
                .unwrap();
            let registered = plugin
                .registrations()
                .iter()
                .filter(|r| r.kind == "command")
                .map(|r| (r.name.clone(), r.description.clone()))
                .collect::<Vec<_>>();
            assert_eq!(profile.commands, registered);
        }
    }

    #[test]
    fn command_selection_rejects_unknown_and_repeated_names() {
        assert!(
            load(true, "oven.setCommands([])")
                .unwrap()
                .commands
                .is_empty()
        );
        for (names, error) in [
            ("['missing/command']", "unknown bundled command"),
            ("['loop', 'loop']", "duplicate bundled command"),
        ] {
            assert!(
                load(false, &format!("oven.setCommands({names})"))
                    .unwrap_err()
                    .contains(error)
            );
        }
    }
}
