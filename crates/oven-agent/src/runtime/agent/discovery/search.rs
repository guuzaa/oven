use super::*;
use crate::{ToolOutcome, TurnContext};
use oven_proto::AgentError;
use serde_json::{Value, json};

pub(super) const SEARCH: &str = "tool_search";
pub(super) const INVOKE: &str = "tool_invoke";

pub(super) fn gateways() -> [Declaration; 2] {
    let search = json!({
        "type":"object",
        "properties":{
            "query":{"type":"string"},
            "group":{"type":"string"},
            "page":{"type":"integer","minimum":1}
        },
        "additionalProperties":false
    });
    let invoke = json!({
        "type":"object",
        "properties":{"name":{"type":"string"},"arguments":{"type":"object"}},
        "required":["name","arguments"],
        "additionalProperties":false
    });
    [
        Declaration{
            name:SEARCH.into(),
            description:Some("Find tools by exact name, keywords or group (lua:id, mcp:server). Empty query browses all. Pages start at 1. Use tool_invoke with the returned schema.".into()),
            input_schema:Arc::new(search)
        },
        Declaration{
            name:INVOKE.into(),
            description:Some("Call a discovered tool by name with arguments matching its latest schema.".into()),
            input_schema:Arc::new(invoke)
        }
    ]
}

fn terms(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    for part in text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
    {
        words.push(part.to_lowercase());
        // Index adjacent Han characters without a language-specific dictionary.
        if part.chars().count() > 2 {
            let mut prev = None;
            for c in part.chars() {
                if ('\u{3400}'..='\u{9fff}').contains(&c) {
                    if let Some(p) = prev {
                        words.push(format!("{p}{c}"));
                    }
                    prev = Some(c);
                } else {
                    prev = None
                }
            }
        }
    }
    words
}

// The index never holds an executor or a permission decision. Only tokenize
// declarations reached by a non-exact query, once per visible registry.
pub(super) type Index = Arc<BTreeMap<String, std::sync::OnceLock<Document>>>;

pub(super) struct Document {
    length: usize,
    counts: BTreeMap<String, usize>,
}

impl Document {
    fn new(e: &Entry) -> Self {
        let words = terms(&format!(
            "{} {} {} {}",
            e.tool.name,
            e.keywords.join(" "),
            e.tool.description.as_deref().unwrap_or_default(),
            e.tool.input_schema
        ));
        let length = words.len();
        let mut counts = BTreeMap::new();
        for word in words {
            *counts.entry(word).or_default() += 1;
        }
        Self { length, counts }
    }
}

fn rank<'a>(
    mut entries: Vec<&'a Entry>,
    query: &str,
    preferred: &[String],
    index: &Index,
) -> Vec<&'a Entry> {
    if let Some(exact) = entries.iter().find(|e| e.tool.name == query) {
        return vec![exact];
    }
    let words = terms(query);
    if words.is_empty() {
        entries.sort_by_key(|e| !preferred.contains(&e.tool.name));
        return entries;
    }
    // Corpus statistics depend on this call's live permissions and group.
    let docs: Vec<_> = entries
        .iter()
        .map(|e| index[&e.tool.name].get_or_init(|| Document::new(e)))
        .collect();
    let n = docs.len() as f64;
    let avg = docs.iter().map(|d| d.length).sum::<usize>() as f64 / n;
    let mut scores = vec![0.; docs.len()];
    for word in words {
        let df = docs.iter().filter(|d| d.counts.contains_key(&word)).count() as f64;
        let idf = (1. + (n - df + 0.5) / (df + 0.5)).ln();
        for (doc, score) in docs.iter().zip(&mut scores) {
            if let Some(&freq) = doc.counts.get(&word) {
                let tf = freq as f64;
                *score += idf * tf * 2.2 / (tf + 1.2 * (0.25 + 0.75 * doc.length as f64 / avg));
            }
        }
    }
    let mut hits: Vec<_> = entries
        .into_iter()
        .zip(scores)
        .filter(|(_, s)| *s > 0.)
        .collect();
    hits.sort_by(|(a, x), (b, y)| {
        preferred
            .contains(&b.tool.name)
            .cmp(&preferred.contains(&a.tool.name))
            .then(y.total_cmp(x))
    });
    hits.into_iter().map(|(e, _)| e).collect()
}

pub(super) struct Search {
    pub entries: Vec<Entry>,
    pub index: Index,
    pub preferred: Vec<String>,
    pub seen: Seen,
    pub mode: oven_proto::AgentMode,
}

#[async_trait::async_trait]
impl Tool for Search {
    fn name(&self) -> &str {
        SEARCH
    }
    fn description(&self) -> &str {
        "Search available tools"
    }
    fn schema(&self) -> Arc<Value> {
        gateways()[0].input_schema.clone()
    }
    async fn run(&self, args: &Value, ctx: &TurnContext) -> Result<ToolOutcome, AgentError> {
        if ctx.mode() != self.mode {
            return Err("mode changed, search again".into());
        }
        let page = args
            .get("page")
            .map_or(Some(1), Value::as_u64)
            .filter(|p| *p > 0)
            .ok_or("invalid page")?;
        let query = args
            .get("query")
            .map_or(Some(""), Value::as_str)
            .filter(|q| q.len() <= 512)
            .ok_or("invalid query")?
            .trim();
        let group = args
            .get("group")
            .map_or(Some(""), Value::as_str)
            .ok_or("invalid group")?;
        let entries = self
            .entries
            .iter()
            .filter(|e| {
                self.index.contains_key(&e.tool.name)
                    && ctx.allows(&e.tool.name)
                    && e.live.available()
                    && (group.is_empty() || e.group == group)
            })
            .collect();
        let hits = rank(entries, query, &self.preferred, &self.index);
        // Paginate on complete schemas, including for unusually large MCP declarations.
        let mut current = 1;
        let mut count = 0;
        let mut bytes = 0;
        let mut results = Vec::new();
        let mut found = Vec::new();
        for entry in hits {
            let item = json!({"group":entry.group,"name":entry.tool.name,"description":entry.tool.description,"parameters":entry.tool.input_schema});
            let size = item.to_string().len() + 1;
            if count > 0
                && (count == 5 || bytes + size > super::super::notify::MAX_TOOL_OUTPUT_BYTES - 128)
            {
                current += 1;
                count = 0;
                bytes = 0;
            }
            if current > page {
                break;
            }
            count += 1;
            bytes += size;
            if current == page {
                results.push(item);
                found.push((entry.tool.name.clone(), entry.version()));
            }
        }
        let result = json!({"tools":results,"page":page,"has_more":current>page}).to_string();
        if result.len() > super::super::notify::MAX_TOOL_OUTPUT_BYTES {
            return Err("tool schema exceeds tool result limit".into());
        }
        self.seen.lock().unwrap().extend(found);
        Ok(result.into())
    }
}
