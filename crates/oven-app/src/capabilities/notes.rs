//! Map host requests to the session's durable memory store.
use super::services::Resources;
use crate::core::memory::{parse_id, parse_scope};
use crate::core::session::SessionStore;
use oven_agent::TurnContext;
use oven_host::Operation;
use oven_mem::{Memory, MemoryKind, MemoryScope, PutOutcome};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
struct Query {
    #[serde(default)]
    query: String,
    #[serde(default)]
    tags: Vec<String>,
    status: Option<String>,
    scope: Option<MemoryScope>,
    kind: Option<MemoryKind>,
    limit: usize,
}
#[derive(Deserialize)]
struct Page {
    scope: MemoryScope,
    #[serde(default)]
    path: String,
    offset: usize,
    limit: usize,
}
#[derive(Deserialize)]
struct Properties {
    tags: Option<Vec<String>>,
    title: Option<String>,
    stale_after: Option<String>,
}
pub(super) async fn invoke(
    r: &Resources,
    cx: &TurnContext,
    op: Operation,
    args: &Value,
    name: &str,
) -> Result<Value, String> {
    let store = r.memory.as_ref().ok_or("missing memory store")?;
    let field = |key: &str| args[key].as_str().ok_or_else(|| format!("missing {key}"));
    match op {
        Operation::Browse => {
            let p: Page = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            if !(1..=30).contains(&p.limit) {
                return Err("memory.list limit must be 1–30".into());
            }
            store
                .topic_page(p.scope, &p.path, p.offset, p.limit)
                .map(|page| json!(page))
                .map_err(|e| e.to_string())
        }
        Operation::Find => {
            let q: Query = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
            if !(1..=20).contains(&q.limit) {
                return Err("memory.search limit must be 1–20".into());
            }
            let hits = store
                .search_filtered(
                    &q.query,
                    q.scope,
                    q.kind,
                    &q.tags,
                    q.status.as_deref(),
                    q.limit,
                )
                .await;
            Ok(Value::Array(hits.iter().map(|e| {
                json!({
                    "scope":e.scope.as_str(), "id":e.id.as_str(),"kind":e.kind.as_str(),
                    "status":e.metadata.status(),"description":e.description,"next":e.metadata.superseded_by
                })
            }).collect()))
        }
        _ => {
            let id = parse_id(field("id")?)?;
            let scope = parse_scope(field("scope")?).map_err(|e| format!("{name}: {e}"))?;
            match op {
                Operation::Recall => {
                    let note = store.read(scope, &id).await.map_err(|e| e.to_string())?;
                    if cx.mode() != oven_proto::AgentMode::Ask {
                        store.record_read(scope, &id).await;
                    }
                    let related: Vec<_> = note.related().iter().map(ToString::to_string).collect();
                    let meta = &note.metadata;
                    Ok(json!({
                        "kind":note.kind.as_str(), "description":note.description, "body":note.body,
                        "title":meta.title, "timestamp":meta.timestamp, "status":meta.status,
                        "superseded_by":meta.superseded_by,"stale_after":meta.stale_after,
                        "tags":meta.tags,"related":related,"due":meta.due().ok()
                    }))
                }
                Operation::Forget => {
                    store.forget(scope, &id).await.map_err(|e| e.to_string())?;
                    Ok(Value::Null)
                }
                Operation::Put => {
                    let props: Properties =
                        serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                    let kind = match field("kind")? {
                        "fact" => MemoryKind::Fact,
                        "preference" => MemoryKind::Preference,
                        kind => {
                            return Err(oven_mem::MemoryError::UnknownKind { kind: kind.into() }
                                .to_string());
                        }
                    };
                    let memory = Memory {
                        id,
                        scope,
                        kind,
                        description: field("description")?.into(),
                        body: field("body")?.into(),
                        source: r.sessions.as_ref().map(SessionStore::current_id),
                        metadata: oven_mem::Metadata {
                            tags: props.tags,
                            title: props.title,
                            stale_after: props.stale_after,
                            ..Default::default()
                        },
                    };
                    let similar:Vec<_>=store.similar(&memory).iter().map(|e|{
                        json!({"scope":e.scope.as_str(),"id":e.id.as_str(),"description":e.description})
                    }).collect();
                    let mut result = json!({"similar":similar});
                    match store.put(memory).await.map_err(|e| e.to_string())? {
                        PutOutcome::Duplicate { existing } => {
                            result["existing"] = json!(existing.to_string())
                        }
                        PutOutcome::Created => {}
                        PutOutcome::Replaced {
                            previous_description,
                        } => result["previous"] = json!(previous_description),
                    }
                    Ok(result)
                }
                _ => Err("unknown memory operation".into()),
            }
        }
    }
}
