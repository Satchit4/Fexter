use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde_json::{json, Value};
use tokio::sync::Mutex;

use crate::{
    analytics::sentiment::sentiment_from_text,
    error::{FexterError, Result},
    models::NewsItem,
    providers::NewsProvider,
};

pub struct ExaNewsClient {
    client: Client,
    api_key: String,
    base_url: String,
    max_retries: u32,
    min_request_interval: Duration,
    last_request: Mutex<Instant>,
}

impl ExaNewsClient {
    pub fn new(
        client: Client,
        api_key: impl Into<String>,
        base_url: impl Into<String>,
        max_retries: u32,
        min_request_interval_ms: u64,
    ) -> Self {
        Self {
            client,
            api_key: api_key.into(),
            base_url: base_url.into().trim_end_matches('/').to_string(),
            max_retries,
            min_request_interval: Duration::from_millis(min_request_interval_ms),
            last_request: Mutex::new(Instant::now() - Duration::from_secs(5)),
        }
    }

    async fn throttle(&self) {
        let mut last = self.last_request.lock().await;
        let elapsed = last.elapsed();
        if elapsed < self.min_request_interval {
            tokio::time::sleep(self.min_request_interval - elapsed).await;
        }
        *last = Instant::now();
    }

    async fn search(&self, ticker: &str, limit: usize) -> Result<Value> {
        let url = format!("{}/search", self.base_url);
        let payload = json!({
            "query": format!("{ticker} stock market earnings guidance analyst sentiment"),
            "numResults": limit,
            "type": "keyword",
            "useAutoprompt": true,
        });

        for attempt in 0..=self.max_retries {
            self.throttle().await;
            let response = self
                .client
                .post(&url)
                .header("x-api-key", &self.api_key)
                .header("Authorization", format!("Bearer {}", self.api_key))
                .json(&payload)
                .send()
                .await;

            match response {
                Ok(resp) if resp.status().is_success() => {
                    return resp.json::<Value>().await.map_err(FexterError::Http)
                }
                Ok(resp) => {
                    if attempt == self.max_retries {
                        let status = resp.status();
                        let body = resp
                            .text()
                            .await
                            .unwrap_or_else(|_| "<unreadable>".to_string());
                        return Err(FexterError::Validation(format!(
                            "exa returned {status}: {body}"
                        )));
                    }
                }
                Err(err) => {
                    if attempt == self.max_retries {
                        return Err(FexterError::Http(err));
                    }
                }
            }

            let backoff = 120_u64.saturating_mul(2_u64.pow(attempt));
            tokio::time::sleep(Duration::from_millis(backoff)).await;
        }

        Err(FexterError::Validation(
            "exa search failed after retries".to_string(),
        ))
    }
}

fn parse_datetime(value: Option<&str>) -> DateTime<Utc> {
    value
        .and_then(|v| DateTime::parse_from_rfc3339(v).ok())
        .map(|dt| dt.with_timezone(&Utc))
        .unwrap_or_else(Utc::now)
}

#[async_trait(?Send)]
impl NewsProvider for ExaNewsClient {
    async fn enrich_news(&self, ticker: &str, limit: usize) -> Result<Vec<NewsItem>> {
        let json = self.search(ticker, limit).await?;

        let results = json
            .pointer("/results")
            .or_else(|| json.pointer("/data/results"))
            .and_then(|v| v.as_array())
            .ok_or_else(|| FexterError::MissingData("exa results missing".to_string()))?;

        let mut news = Vec::with_capacity(results.len());
        for row in results {
            let title = row
                .pointer("/title")
                .and_then(|v| v.as_str())
                .unwrap_or("Untitled")
                .to_string();
            let source = row
                .pointer("/author")
                .or_else(|| row.pointer("/source"))
                .and_then(|v| v.as_str())
                .unwrap_or("Exa")
                .to_string();
            let published_at =
                parse_datetime(row.pointer("/publishedDate").and_then(|v| v.as_str()));
            let url = row
                .pointer("/url")
                .and_then(|v| v.as_str())
                .map(ToString::to_string);
            let relevance = row
                .pointer("/score")
                .and_then(|v| v.as_f64())
                .unwrap_or(0.4)
                .clamp(0.0, 1.0);
            let sentiment = sentiment_from_text(&title);

            news.push(NewsItem {
                source,
                title,
                published_at,
                sentiment,
                relevance,
                url,
            });
        }

        Ok(news)
    }
}
