//! Serialize object runs, not offsets or GPUI entity IDs. Only image attachments
//! own bytes. A workspace file remains a reference to the user's current file.
use crate::ui::input::inline::{Fragment, Item, Quote};
use base64::{Engine, engine::general_purpose::STANDARD};
use oven_app::images;
use oven_store::{chat::Anchor, drafts::Key};
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf, sync::Arc};
use tokio::sync::oneshot;

#[derive(Serialize, Deserialize)]
enum Part {
    Text(String),
    File(PathBuf, Option<u64>),
    Image(oven_llm::ImageRef, String),
    Paste(Arc<str>),
    Quote(Arc<str>, Option<Arc<Anchor>>),
}

fn encode(data: &Fragment) -> io::Result<Vec<u8>> {
    let mut parts = Vec::new();
    let mut start = 0;
    for entry in &data.items {
        if start < entry.at {
            parts.push(Part::Text(data.text[start..entry.at].to_owned()));
        }
        parts.push(match &entry.item {
            Item::File { path, bytes } => Part::File(path.clone(), *bytes),
            Item::Image(image) => Part::Image(
                image.clone(),
                STANDARD.encode(image.read().map_err(io::Error::other)?),
            ),
            Item::Paste { text, .. } => Part::Paste(text.clone()),
            Item::Quote(q) => Part::Quote(q.text.clone(), q.anchor.clone()),
        });
        start = entry.end();
    }
    if start < data.text.len() {
        parts.push(Part::Text(data.text[start..].to_owned()));
    }
    Ok(serde_json::to_vec(&parts)?)
}

fn decode(bytes: &[u8]) -> io::Result<Fragment> {
    let mut data = Fragment::default();
    let mut attached = Vec::new();
    for part in serde_json::from_slice::<Vec<Part>>(bytes)? {
        data.push(match part {
            Part::Text(text) => {
                data.text.push_str(&text);
                continue;
            }
            Part::File(path, bytes) => Item::File { path, bytes },
            Part::Image(mut image, encoded) => {
                attached.push(image.clone());
                images::validate_attachments(&attached).map_err(io::Error::other)?;
                images::bind_draft(
                    &mut image,
                    STANDARD.decode(encoded).map_err(io::Error::other)?,
                )
                .map_err(io::Error::other)?;
                Item::Image(image)
            }
            Part::Paste(text) => Item::Paste {
                lines: text.split('\n').count(),
                text,
            },
            Part::Quote(text, anchor) => Item::Quote(Quote {
                text,
                anchor,
                ..Default::default()
            }),
        });
    }
    Ok(data)
}

#[derive(Default)]
pub struct Recovery {
    pub data: Fragment,
    pub sides: Vec<Arc<Anchor>>,
}

fn load(key: &Key, home: &std::path::Path) -> io::Result<Recovery> {
    let snapshot = key.load(home);
    #[cfg(test)]
    super::tests::snapshot_failure("draft", &snapshot);
    let snapshot = snapshot.map_err(io::Error::other)?;
    let data = snapshot
        .payload
        .as_deref()
        .map(decode)
        .transpose()?
        .unwrap_or_default();
    Ok(Recovery {
        data,
        sides: snapshot.sides,
    })
}

pub enum Job {
    Load(Key, oneshot::Sender<io::Result<Recovery>>),
    Save(Key, Arc<Fragment>),
}

impl Job {
    pub async fn run(self) -> io::Result<()> {
        tokio::task::spawn_blocking(move || {
            let home = oven_app::dirs::config_home().ok_or(io::ErrorKind::NotFound)?;
            match self {
                Self::Load(key, send) => {
                    let _ = send.send(load(&key, &home));
                    Ok(())
                }
                Self::Save(key, data) => {
                    let bytes = (!data.text.is_empty()).then(|| encode(&data)).transpose()?;
                    key.save(&home, bytes.as_deref()).map_err(io::Error::other)
                }
            }
        })
        .await
        .map_err(io::Error::other)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_preserves_literal_objects_long_pastes_and_quotes() {
        let mut original = Fragment::default();
        original.text.push_str("测试\u{fffc}");
        original.push(Item::Paste {
            text: "a\nb\n".into(),
            lines: 3,
        });
        original.push(Item::Quote(Quote::from("quoted")));
        original.text.push_str("end");
        let restored = decode(&encode(&original).unwrap()).unwrap();
        assert_eq!(restored.text, original.text);
        assert_eq!(restored.items, original.items);
    }

    #[test]
    fn corrupted_image_is_not_restored_as_a_valid_attachment() {
        let image = images::from_bytes(include_bytes!("../../tests/scenarios/button.png")).unwrap();
        let bad = serde_json::to_vec(&vec![Part::Image(image, STANDARD.encode(b"bad"))]).unwrap();
        assert!(decode(&bad).is_err());
    }
}
