use super::{Listing, MAX_ARCHIVE, MarketError, Package, Page, Provider, package::valid_name};
use crate::trust::display_control;
use async_trait::async_trait;
use oven_errors::Language;
use reqwest::{Client, RequestBuilder, redirect::Policy};
use serde::Deserialize;
use std::time::Duration;

pub const MODELSCOPE: ModelScope<'static> = ModelScope {
    api: "https://modelscope.cn/openapi/v1/skills",
    site: "https://www.modelscope.cn/skills",
};
const PAGE_SIZE: u32 = 12;
const MAX_RESPONSE: usize = 1024 * 1024;
const MAX_LABEL: usize = 150;
const MAX_DESCRIPTION: usize = 2048;
const TIMEOUT: Duration = Duration::from_secs(20);

pub struct ModelScope<'a> {
    api: &'a str,
    site: &'a str,
}

#[derive(Deserialize)]
struct Response {
    success: bool,
    data: Results,
}

#[derive(Deserialize)]
struct Results {
    total: u32,
    page_number: u32,
    page_size: u32,
    skills: Option<Vec<Entry>>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    display_name: Option<String>,
    license: Option<String>,
    description: Option<String>,
    downloads: Option<u64>,
    locales: Option<Locales>,
}

#[derive(Deserialize)]
struct Locales {
    zh: Option<Translation>,
    en: Option<Translation>,
}

#[derive(Deserialize)]
struct Translation {
    description: Option<String>,
}

impl Entry {
    fn listing(self, site: &str, lang: Language) -> Option<Listing> {
        let name = skill_name(&self.id)?.to_owned();
        let title = text(self.display_name, MAX_LABEL).unwrap_or_else(|| name.clone());
        let translated = self.locales.and_then(|locales| match lang {
            Language::Zh => locales.zh,
            _ => locales.en,
        });
        let description = translated
            .and_then(|t| t.description)
            .filter(|s| !s.trim().is_empty())
            .or(self.description)
            .unwrap_or_default();
        Some(Listing {
            url: format!("{site}/{}", self.id),
            id: self.id,
            name,
            title,
            license: text(self.license, MAX_LABEL),
            description: text(Some(description), MAX_DESCRIPTION).unwrap_or_default(),
            downloads: self.downloads.unwrap_or_default(),
        })
    }
}

fn text(value: Option<String>, max: usize) -> Option<String> {
    let value = value?;
    let mut chars = value.trim().chars().filter(|c| !display_control(*c));
    let mut label = chars.by_ref().take(max).collect::<String>();
    if chars.next().is_some() {
        label.push('…');
    }
    (!label.is_empty()).then_some(label)
}

fn skill_name(id: &str) -> Option<&str> {
    let (owner, name) = id.split_once('/')?;
    (valid_name(owner.strip_prefix('@').unwrap_or(owner)) && valid_name(name)).then_some(name)
}

fn get(url: &str) -> Result<RequestBuilder, MarketError> {
    let client = Client::builder()
        .timeout(TIMEOUT)
        .redirect(Policy::none())
        .build()
        .map_err(|_| MarketError::Network)?;
    Ok(client.get(url))
}

async fn read(request: RequestBuilder, limit: usize) -> Result<Vec<u8>, MarketError> {
    let mut response = request.send().await.map_err(|_| MarketError::Network)?;
    if !response.status().is_success() {
        return Err(MarketError::Network);
    }
    if response.content_length().is_some_and(|n| n > limit as u64) {
        return Err(MarketError::Limit);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| MarketError::Network)? {
        if chunk.len() > limit - bytes.len() {
            return Err(MarketError::Limit);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[async_trait]
impl Provider for ModelScope<'_> {
    fn name(&self) -> &'static str {
        "ModelScope"
    }

    async fn search(&self, query: &str, page: u32, lang: Language) -> Result<Page, MarketError> {
        let mut request = get(self.api)?.query(&[("page_number", page), ("page_size", PAGE_SIZE)]);
        if !query.trim().is_empty() {
            request = request.query(&[("search", query.trim())]);
        }
        let bytes = read(request, MAX_RESPONSE).await?;
        let Response { success, data } =
            serde_json::from_slice(&bytes).map_err(|_| MarketError::Response)?;
        // The public API sends "skills": null for an empty search.
        let skills = data.skills.unwrap_or_default();
        if !success
            || data.page_number != page
            || data.page_size != PAGE_SIZE
            || skills.len() > PAGE_SIZE as usize
            || (data.total > 0 && skills.is_empty())
        {
            return Err(MarketError::Response);
        }
        let items: Vec<_> = skills
            .into_iter()
            .filter_map(|entry| entry.listing(self.site, lang))
            .collect();
        if data.total > 0 && items.is_empty() {
            return Err(MarketError::Response);
        }
        Ok(Page {
            items,
            number: page,
            pages: data.total.div_ceil(PAGE_SIZE),
            total: data.total,
        })
    }

    async fn preview(&self, listing: &Listing) -> Result<Package, MarketError> {
        if skill_name(&listing.id) != Some(&listing.name) {
            return Err(MarketError::Response);
        }
        let url = format!("{}/{}", self.site, listing.id);
        let request = get(&format!("{url}/archive/zip/master"))?;
        let bytes = read(request, MAX_ARCHIVE).await?;
        let name = listing.name.clone();
        tokio::task::spawn_blocking(move || Package::from_zip(name, url, &bytes))
            .await
            .map_err(|_| MarketError::Package)?
    }
}

#[cfg(test)]
mod tests {
    use super::{MODELSCOPE, MarketError, ModelScope, PAGE_SIZE, Provider, get, read, skill_name};
    use crate::skill_market::package::tests::{DOC, archive};
    use oven_errors::Language;
    use serde_json::json;
    use wiremock::matchers::{method, path, query_param};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[tokio::test]
    async fn searches_with_encoded_query_and_previews_the_official_archive() {
        let server = MockServer::start().await;
        let base = server.uri();
        let api = format!("{base}/openapi/v1/skills");
        let site = format!("{base}/skills");
        let provider = ModelScope {
            api: &api,
            site: &site,
        };
        let query = "rust & 代码";
        Mock::given(method("GET"))
            .and(path("/openapi/v1/skills"))
            .and(query_param("page_size", PAGE_SIZE.to_string()))
            .and(query_param("page_number", "2"))
            .and(query_param("search", query))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "success":true, "data":{
                    "total":14, "page_number":2, "page_size":PAGE_SIZE,
                    "skills":[
                        {"id":"@author/review","display_name":"Rev\u{202e}iew","license":"MIT","downloads":42,"description":"中文",
                         "locales":{"en":{"description":"Review code"}},
                         "source_url":"https://untrusted.invalid"},
                        {"id":"org/example","description":"Fallback","locales":{"en":{"description":""}}},
                        {"id":"../invalid"}
                    ]
                }
            })))
            .expect(1).mount(&server).await;
        Mock::given(method("GET"))
            .and(path("/skills/@author/review/archive/zip/master"))
            .respond_with(
                ResponseTemplate::new(200).set_body_bytes(archive(&[("source/SKILL.md", DOC)])),
            )
            .expect(1)
            .mount(&server)
            .await;
        let page = provider.search(query, 2, Language::En).await.unwrap();
        assert_eq!((page.pages, page.number, page.total), (2, 2, 14));
        assert_eq!(page.items.len(), 2);
        let first = &page.items[0];
        assert_eq!(first.url, format!("{site}/@author/review"));
        assert_eq!(first.downloads, 42);
        assert_eq!(first.title, "Review");
        assert_eq!(first.license.as_deref(), Some("MIT"));
        assert_eq!(first.description, "Review code");
        assert_eq!(page.items[1].description, "Fallback");
        let package = provider.preview(first).await.unwrap();
        assert_eq!(package.document(), DOC);
    }

    #[tokio::test]
    async fn accepts_null_for_no_results_and_rejects_redirects_and_oversize_data() {
        let server = MockServer::start().await;
        let base = server.uri();
        let provider = ModelScope {
            api: &base,
            site: &base,
        };
        Mock::given(path("/")).respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "success":true,"data":{"skills":null,"page_number":1,"page_size":PAGE_SIZE,"total":0}
        }))).mount(&server).await;
        Mock::given(path("/redirect"))
            .respond_with(ResponseTemplate::new(302).insert_header("location", "/"))
            .mount(&server)
            .await;
        assert!(
            provider
                .search("", 1, Language::Zh)
                .await
                .unwrap()
                .items
                .is_empty()
        );
        assert_eq!(
            read(get(&base).unwrap(), 8).await.unwrap_err(),
            MarketError::Limit
        );
        assert_eq!(
            read(get(&format!("{base}/redirect")).unwrap(), 1024)
                .await
                .unwrap_err(),
            MarketError::Network
        );
        for invalid in [
            "team/..",
            "//host/skill",
            "owner/x?y",
            "@x/a#evil",
            "x/y/z",
            "x/%2e",
        ] {
            assert_eq!(skill_name(invalid), None);
        }
    }

    #[tokio::test]
    #[ignore = "manual read-only check against the public ModelScope API"]
    async fn live_modelscope_read_only() {
        let page = MODELSCOPE
            .search("code-review", 1, Language::En)
            .await
            .unwrap();
        let package = MODELSCOPE.preview(&page.items[0]).await.unwrap();
        eprintln!(
            "{} results, {} bytes of instructions, {} attachments",
            page.total,
            package.document().len(),
            package.attachments().len()
        );
    }
}
