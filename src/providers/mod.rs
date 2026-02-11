use async_trait::async_trait;

use crate::{error::Result, models::*};

pub mod exa;
pub mod financial_datasets;
pub mod llm;

#[async_trait(?Send)]
pub trait MarketDataProvider {
    async fn quote(&self, ticker: &str) -> Result<Quote>;
    async fn fundamentals(&self, ticker: &str) -> Result<Fundamentals>;
    async fn historical_bars(
        &self,
        ticker: &str,
        range: &str,
        interval: &str,
    ) -> Result<Vec<OhlcvBar>>;
    async fn top_liquid_universe(&self, universe: &str) -> Result<Vec<String>>;
    async fn news(&self, ticker: &str, limit: usize) -> Result<Vec<NewsItem>>;
}

#[async_trait(?Send)]
pub trait NewsProvider {
    async fn enrich_news(&self, ticker: &str, limit: usize) -> Result<Vec<NewsItem>>;
}

#[async_trait(?Send)]
pub trait NarrativeProvider {
    async fn generate_commentary(&self, analysis: &AnalysisResult) -> Result<Option<String>>;
}
