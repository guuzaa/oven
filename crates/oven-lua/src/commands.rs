//! Compiled-in commands use the Lua callback protocol. Keep only
//! metadata at startup. The running instance belongs to one explicit turn.
use crate::{Manifest, vm::Vm};
use serde::{Deserialize, Deserializer, de::Error};
use std::{collections::BTreeMap, sync::LazyLock};

struct Command {
    description: String,
    source: &'static str,
}

static CATALOG: LazyLock<BTreeMap<String, Command>> = LazyLock::new(|| {
    let mut catalog = BTreeMap::new();
    let scripts: &[&str] = include!(concat!(env!("OUT_DIR"), "/commands.rs"));
    for &source in scripts {
        let manifest = Manifest::parse(source).expect("embedded command manifest");
        let name = manifest.id.clone();
        let (_, registrations) = Vm::load(source.into(), manifest, |_| {}, Default::default())
            .expect("embedded command declarations");
        let command = registrations
            .iter()
            .find(|r| r.kind == "command" && r.name == name)
            .expect("command must register its own command");
        assert!(
            catalog
                .insert(
                    name,
                    Command {
                        description: command.description.clone(),
                        source
                    }
                )
                .is_none()
        );
    }
    catalog
});

pub fn source(name: &str) -> Option<&'static str> {
    CATALOG.get(name).map(|w| w.source)
}

pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Vec<(String, String)>, D::Error> {
    let names = Vec::<String>::deserialize(d)?;
    let mut commands = Vec::new();
    for name in names {
        let command = CATALOG
            .get(&name)
            .ok_or_else(|| D::Error::custom(format!("unknown bundled command {name}")))?;
        if commands.iter().any(|(key, _)| key == &name) {
            return Err(D::Error::custom(format!(
                "duplicate bundled command {name}"
            )));
        }
        commands.push((name, command.description.clone()));
    }
    Ok(commands)
}
