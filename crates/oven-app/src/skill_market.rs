//! On-demand public skill catalogs. Providers fetch data, never write to the skill registry.
mod modelscope;
mod package;

use async_trait::async_trait;
pub use modelscope::MODELSCOPE;
use oven_errors::Language;
pub use package::Package;
use thiserror::Error;

const MAX_ARCHIVE: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Listing {
    pub id: String,
    pub name: String,
    pub title: String,
    pub license: Option<String>,
    pub description: String,
    pub downloads: u64,
    pub url: String,
}

#[derive(Debug)]
pub struct Page {
    pub items: Vec<Listing>,
    pub number: u32,
    pub pages: u32,
    pub total: u32,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MarketError {
    #[error("could not reach the skill market")]
    Network,
    #[error("invalid skill market response")]
    Response,
    #[error("skill package exceeds the size or file count limit")]
    Limit,
    #[error("invalid or unsafe skill package")]
    Package,
    #[error("a skill with that name already exists")]
    Exists,
    #[error("could not install the skill")]
    Write,
}

#[async_trait]
pub trait Provider: Send + Sync {
    fn name(&self) -> &'static str;

    /// Pages are one-based. An empty query browses the public catalog.
    async fn search(&self, query: &str, page: u32, lang: Language) -> Result<Page, MarketError>;

    async fn preview(&self, listing: &Listing) -> Result<Package, MarketError>;
}
