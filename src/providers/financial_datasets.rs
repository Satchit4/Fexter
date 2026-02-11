use std::time::{Duration, Instant};

use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, NaiveDate, Utc};
use reqwest::{Client, Url};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::{
    analytics::sentiment::sentiment_from_text,
    error::{FexterError, Result},
    models::{Fundamentals, NewsItem, OhlcvBar, Quote},
    providers::MarketDataProvider,
};

pub struct FinancialDatasetsClient {
    client: Client,
    base_url: String,
    api_key: String,
    provider_kind: ProviderKind,
    max_retries: u32,
    min_request_interval: Duration,
    last_request: Mutex<Instant>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProviderKind {
    FinancialDatasets,
    AlphaVantage,
    Massive,
}

impl FinancialDatasetsClient {
    pub fn new(
        client: Client,
        base_url: impl Into<String>,
        api_key: impl Into<String>,
        max_retries: u32,
        min_request_interval_ms: u64,
    ) -> Self {
        let raw_base_url = base_url.into();
        let provider_kind = detect_provider_kind(&raw_base_url);
        let normalized_base_url = normalize_base_url(raw_base_url, provider_kind);
        Self {
            client,
            base_url: normalized_base_url,
            api_key: api_key.into(),
            provider_kind,
            max_retries,
            min_request_interval: Duration::from_millis(min_request_interval_ms),
            last_request: Mutex::new(Instant::now() - Duration::from_secs(5)),
        }
    }

    async fn quote_from_recent_bars(&self, ticker: &str) -> Result<Quote> {
        let bars = self.historical_bars(ticker, "5d", "1d").await?;
        let last = bars.last().ok_or_else(|| {
            FexterError::MissingData(format!("no recent bars available for {ticker}"))
        })?;

        let previous = bars.iter().rev().nth(1);
        let change_pct = previous
            .filter(|prev| prev.close.abs() > f64::EPSILON)
            .map(|prev| ((last.close - prev.close) / prev.close) * 100.0)
            .unwrap_or(0.0);

        Ok(Quote {
            ticker: ticker.to_uppercase(),
            price: last.close,
            change_pct,
            volume: last.volume,
            market_time: last.timestamp,
        })
    }

    async fn alpha_query(&self, params: &[(&str, String)]) -> Result<Value> {
        let mut query = Vec::with_capacity(params.len() + 1);
        query.push(("apikey", self.api_key.clone()));
        query.extend(params.iter().cloned());

        let json = self.get_json("/query", &query).await?;
        if let Some(note) = json.pointer("/Note").and_then(|v| v.as_str()) {
            return Err(FexterError::Validation(format!(
                "alpha vantage throttled request: {note}"
            )));
        }
        if let Some(error) = json.pointer("/Error Message").and_then(|v| v.as_str()) {
            return Err(FexterError::Validation(format!(
                "alpha vantage error: {error}"
            )));
        }
        if let Some(info) = json.pointer("/Information").and_then(|v| v.as_str()) {
            return Err(FexterError::Validation(format!(
                "alpha vantage info: {info}"
            )));
        }

        Ok(json)
    }

    async fn quote_alpha_vantage(&self, ticker: &str) -> Result<Quote> {
        let json = self
            .alpha_query(&[
                ("function", "GLOBAL_QUOTE".to_string()),
                ("symbol", ticker.to_uppercase()),
            ])
            .await?;

        let quote_obj = json.pointer("/Global Quote").unwrap_or(&json);
        let price = get_f64(
            quote_obj,
            &["/05. price", "/price", "/05_price", "/4. close", "/c"],
        );
        let Some(price) = price else {
            return self.quote_from_recent_bars(ticker).await;
        };

        let change_pct = get_percent_f64(
            quote_obj,
            &["/10. change percent", "/change percent", "/change_percent"],
        )
        .unwrap_or_else(|| {
            get_f64(
                quote_obj,
                &["/09. change", "/change", "/delta", "/percent_change"],
            )
            .unwrap_or(0.0)
        });

        let volume = get_f64(quote_obj, &["/06. volume", "/volume"]).unwrap_or(0.0);
        let market_time = get_datetime(
            quote_obj,
            &[
                "/07. latest trading day",
                "/latest_trading_day",
                "/timestamp",
                "/datetime",
            ],
        )
        .unwrap_or_else(Utc::now);

        Ok(Quote {
            ticker: ticker.to_uppercase(),
            price,
            change_pct,
            volume,
            market_time,
        })
    }

    async fn fundamentals_alpha_vantage(&self, ticker: &str) -> Result<Fundamentals> {
        let json = self
            .alpha_query(&[
                ("function", "OVERVIEW".to_string()),
                ("symbol", ticker.to_uppercase()),
            ])
            .await?;

        let market_cap = get_f64(&json, &["/MarketCapitalization"]);
        let free_cash_flow = get_f64(&json, &["/FreeCashFlow"]);
        let fcf_yield = match (free_cash_flow, market_cap) {
            (Some(fcf), Some(cap)) if cap > 0.0 => Some(fcf / cap),
            _ => None,
        };

        Ok(Fundamentals {
            ticker: ticker.to_uppercase(),
            pe: get_f64(&json, &["/PERatio", "/pe"]),
            pb: get_f64(&json, &["/PriceToBookRatio", "/pb"]),
            ev_ebitda: get_f64(&json, &["/EVToEBITDA", "/ev_ebitda"]),
            rev_growth: get_f64(
                &json,
                &[
                    "/QuarterlyRevenueGrowthYOY",
                    "/RevenueTTMGrowth",
                    "/rev_growth",
                ],
            ),
            eps_growth: get_f64(
                &json,
                &["/QuarterlyEarningsGrowthYOY", "/eps_growth", "/EPSGrowth"],
            ),
            roe: get_f64(&json, &["/ReturnOnEquityTTM", "/ROE"]),
            debt_to_equity: get_f64(&json, &["/DebtToEquity", "/debt_to_equity"]),
            fcf_yield,
        })
    }

    async fn historical_bars_alpha_vantage(
        &self,
        ticker: &str,
        range: &str,
        interval: &str,
    ) -> Result<Vec<OhlcvBar>> {
        let is_daily = interval == "1d";
        let mut json = if is_daily {
            self.alpha_query(&[
                ("function", "TIME_SERIES_DAILY_ADJUSTED".to_string()),
                ("symbol", ticker.to_uppercase()),
                ("outputsize", "full".to_string()),
            ])
            .await?
        } else {
            self.alpha_query(&[
                ("function", "TIME_SERIES_INTRADAY".to_string()),
                ("symbol", ticker.to_uppercase()),
                ("outputsize", "full".to_string()),
                ("interval", interval.to_string()),
            ])
            .await?
        };

        if is_daily && extract_alpha_series(&json, interval, true).is_none() {
            json = self
                .alpha_query(&[
                    ("function", "TIME_SERIES_DAILY".to_string()),
                    ("symbol", ticker.to_uppercase()),
                    ("outputsize", "full".to_string()),
                ])
                .await?;
        }

        let series = extract_alpha_series(&json, interval, is_daily).ok_or_else(|| {
            let keys = json
                .as_object()
                .map(|o| o.keys().cloned().collect::<Vec<_>>().join(", "))
                .unwrap_or_else(|| "<non-object-response>".to_string());
            FexterError::MissingData(format!(
                "alpha vantage bars missing for {ticker}; response keys: {keys}"
            ))
        })?;

        let mut bars = Vec::with_capacity(series.len());
        for (date_key, row) in series {
            let Some(item) = row.as_object() else {
                continue;
            };

            let timestamp =
                parse_datetime(date_key).unwrap_or_else(|| default_date_to_datetime(date_key));
            let open = get_f64_from_map(item, &["1. open", "open"]).unwrap_or(0.0);
            let high = get_f64_from_map(item, &["2. high", "high"]).unwrap_or(open);
            let low = get_f64_from_map(item, &["3. low", "low"]).unwrap_or(open);
            let close =
                get_f64_from_map(item, &["4. close", "5. adjusted close", "close"]).unwrap_or(open);
            let volume =
                get_f64_from_map(item, &["6. volume", "5. volume", "volume"]).unwrap_or(0.0);

            bars.push(OhlcvBar {
                timestamp,
                open,
                high,
                low,
                close,
                volume,
            });
        }

        bars.sort_by_key(|b| b.timestamp);
        Ok(trim_bars_by_range(bars, range))
    }

    async fn news_alpha_vantage(&self, ticker: &str, limit: usize) -> Result<Vec<NewsItem>> {
        let json = self
            .alpha_query(&[
                ("function", "NEWS_SENTIMENT".to_string()),
                ("tickers", ticker.to_uppercase()),
                ("limit", limit.to_string()),
            ])
            .await?;

        let items = json
            .pointer("/feed")
            .and_then(|v| v.as_array())
            .ok_or_else(|| FexterError::MissingData(format!("news not available for {ticker}")))?;

        let mut news = Vec::with_capacity(items.len());
        for item in items {
            let title = get_string(item, &["/title"]).unwrap_or_else(|| "Untitled".to_string());
            let source =
                get_string(item, &["/source"]).unwrap_or_else(|| "Alpha Vantage".to_string());
            let published_at = get_datetime(item, &["/time_published"]).unwrap_or_else(Utc::now);
            let sentiment = get_f64(item, &["/overall_sentiment_score"])
                .unwrap_or(0.0)
                .clamp(-1.0, 1.0);
            let relevance = get_f64(item, &["/relevance_score"])
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            let url = get_string(item, &["/url"]);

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

    async fn massive_query(&self, path: &str, params: &[(&str, String)]) -> Result<Value> {
        let mut query = Vec::with_capacity(params.len() + 1);
        query.extend(params.iter().cloned());
        query.push(("apiKey", self.api_key.clone()));

        let json = self.get_json(path, &query).await?;

        if let Some(status) = json.pointer("/status").and_then(|v| v.as_str()) {
            if status.eq_ignore_ascii_case("ERROR") {
                let message = json
                    .pointer("/error")
                    .and_then(|v| v.as_str())
                    .unwrap_or("unknown massive API error");
                return Err(FexterError::Validation(format!(
                    "massive API error: {message}"
                )));
            }
        }

        if let Some(message) = json.pointer("/error").and_then(|v| v.as_str()) {
            return Err(FexterError::Validation(format!(
                "massive API error: {message}"
            )));
        }

        Ok(json)
    }

    async fn quote_massive(&self, ticker: &str) -> Result<Quote> {
        let ticker_upper = ticker.to_uppercase();

        if let Ok(json) = self
            .massive_query(&format!("/v2/last/trade/{ticker_upper}"), &[])
            .await
        {
            let last = json.pointer("/results").unwrap_or(&json);

            if let Some(price) = get_f64(last, &["/p", "/price", "/last/price"]) {
                let change_pct = if let Some(v) = get_f64(
                    &json,
                    &[
                        "/results/change_percent",
                        "/results/todaysChangePerc",
                        "/change_percent",
                    ],
                ) {
                    v
                } else {
                    // Massive last-trade payload does not always include percent change.
                    let bars = self.historical_bars_massive(ticker, "5d", "1d").await?;
                    bars.iter()
                        .rev()
                        .nth(1)
                        .filter(|prev| prev.close.abs() > f64::EPSILON)
                        .map(|prev| ((price - prev.close) / prev.close) * 100.0)
                        .unwrap_or(0.0)
                };

                let volume = get_f64(last, &["/s", "/size", "/v", "/volume"]).unwrap_or(0.0);
                let market_time = get_datetime(
                    last,
                    &["/t", "/timestamp", "/sip_timestamp", "/trf_timestamp"],
                )
                .unwrap_or_else(Utc::now);

                return Ok(Quote {
                    ticker: ticker_upper,
                    price,
                    change_pct,
                    volume,
                    market_time,
                });
            }
        }

        if let Ok(json) = self
            .massive_query(
                &format!("/v2/aggs/ticker/{ticker_upper}/prev"),
                &[("adjusted", "true".to_string())],
            )
            .await
        {
            if let Some(prev) = json
                .pointer("/results")
                .and_then(|v| v.as_array())
                .and_then(|arr| arr.first())
            {
                if let Some(price) = get_f64(prev, &["/c", "/close"]) {
                    let market_time = get_datetime(prev, &["/t"]).unwrap_or_else(Utc::now);
                    let volume = get_f64(prev, &["/v", "/volume"]).unwrap_or(0.0);

                    return Ok(Quote {
                        ticker: ticker_upper,
                        price,
                        change_pct: 0.0,
                        volume,
                        market_time,
                    });
                }
            }
        }

        self.quote_from_recent_bars(ticker).await
    }

    async fn fundamentals_massive(&self, ticker: &str) -> Result<Fundamentals> {
        // Massive reference-ticker endpoint is broadly available; ratio coverage can vary by plan.
        let json = self
            .massive_query(
                &format!("/v3/reference/tickers/{}", ticker.to_uppercase()),
                &[],
            )
            .await
            .unwrap_or_else(|_| Value::Null);

        Ok(Fundamentals {
            ticker: ticker.to_uppercase(),
            pe: get_f64(
                &json,
                &[
                    "/results/pe_ratio",
                    "/results/metrics/pe_ratio",
                    "/pe_ratio",
                    "/results/peratio",
                ],
            ),
            pb: get_f64(
                &json,
                &[
                    "/results/pb_ratio",
                    "/results/metrics/pb_ratio",
                    "/price_to_book",
                    "/results/price_to_book",
                ],
            ),
            ev_ebitda: get_f64(
                &json,
                &[
                    "/results/ev_to_ebitda",
                    "/results/metrics/ev_to_ebitda",
                    "/ev_to_ebitda",
                ],
            ),
            rev_growth: get_f64(
                &json,
                &[
                    "/results/revenue_growth",
                    "/results/metrics/revenue_growth",
                    "/revenue_growth",
                ],
            ),
            eps_growth: get_f64(
                &json,
                &[
                    "/results/eps_growth",
                    "/results/metrics/eps_growth",
                    "/eps_growth",
                ],
            ),
            roe: get_f64(&json, &["/results/roe", "/results/metrics/roe", "/roe"]),
            debt_to_equity: get_f64(
                &json,
                &[
                    "/results/debt_to_equity",
                    "/results/metrics/debt_to_equity",
                    "/debt_to_equity",
                ],
            ),
            fcf_yield: get_f64(
                &json,
                &[
                    "/results/fcf_yield",
                    "/results/metrics/fcf_yield",
                    "/fcf_yield",
                ],
            ),
        })
    }

    async fn historical_bars_massive(
        &self,
        ticker: &str,
        range: &str,
        interval: &str,
    ) -> Result<Vec<OhlcvBar>> {
        let (multiplier, timespan) = interval_to_massive(interval);
        let to_date = Utc::now().date_naive();
        let from_date = to_date - ChronoDuration::days(range_to_days(range));

        let path = format!(
            "/v2/aggs/ticker/{}/range/{}/{}/{}/{}",
            ticker.to_uppercase(),
            multiplier,
            timespan,
            from_date.format("%Y-%m-%d"),
            to_date.format("%Y-%m-%d")
        );
        let json = self
            .massive_query(
                &path,
                &[
                    ("adjusted", "true".to_string()),
                    ("sort", "asc".to_string()),
                    ("limit", "50000".to_string()),
                ],
            )
            .await?;

        let bars_array = json
            .pointer("/results")
            .and_then(|v| v.as_array())
            .ok_or_else(|| {
                FexterError::MissingData(format!("massive bars missing for {ticker}"))
            })?;

        let mut bars = Vec::with_capacity(bars_array.len());
        for item in bars_array {
            let timestamp = get_datetime(item, &["/t"]).unwrap_or_else(Utc::now);
            let open = get_f64(item, &["/o", "/open"]).unwrap_or(0.0);
            let high = get_f64(item, &["/h", "/high"]).unwrap_or(open);
            let low = get_f64(item, &["/l", "/low"]).unwrap_or(open);
            let close = get_f64(item, &["/c", "/close"]).unwrap_or(open);
            let volume = get_f64(item, &["/v", "/volume"]).unwrap_or(0.0);

            bars.push(OhlcvBar {
                timestamp,
                open,
                high,
                low,
                close,
                volume,
            });
        }

        bars.sort_by_key(|b| b.timestamp);
        Ok(trim_bars_by_range(bars, range))
    }

    async fn news_massive(&self, ticker: &str, limit: usize) -> Result<Vec<NewsItem>> {
        let json = self
            .massive_query(
                "/v2/reference/news",
                &[
                    ("ticker", ticker.to_uppercase()),
                    ("limit", limit.to_string()),
                    ("order", "desc".to_string()),
                    ("sort", "published_utc".to_string()),
                ],
            )
            .await?;

        let items = json
            .pointer("/results")
            .and_then(|v| v.as_array())
            .ok_or_else(|| FexterError::MissingData(format!("news not available for {ticker}")))?;

        let mut news = Vec::with_capacity(items.len());
        for item in items {
            let title = get_string(item, &["/title"]).unwrap_or_else(|| "Untitled".to_string());
            let source = get_string(item, &["/publisher/name", "/publisher", "/source"])
                .unwrap_or_else(|| "Massive".to_string());
            let published_at = get_datetime(item, &["/published_utc"]).unwrap_or_else(Utc::now);
            let relevance = get_f64(item, &["/relevance_score"])
                .unwrap_or(0.6)
                .clamp(0.0, 1.0);
            let sentiment = get_f64(item, &["/insights/0/sentiment_score"])
                .or_else(|| {
                    get_string(item, &["/insights/0/sentiment"])
                        .as_deref()
                        .map(sentiment_label_to_score)
                })
                .unwrap_or_else(|| sentiment_from_text(&title))
                .clamp(-1.0, 1.0);
            let url = get_string(item, &["/article_url", "/url"]);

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

    async fn throttle(&self) {
        let mut last = self.last_request.lock().await;
        let elapsed = last.elapsed();
        if elapsed < self.min_request_interval {
            tokio::time::sleep(self.min_request_interval - elapsed).await;
        }
        *last = Instant::now();
    }

    async fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<Value> {
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            build_url(&self.base_url, path)?
        };

        for attempt in 0..=self.max_retries {
            self.throttle().await;

            let mut request = self.client.get(&url).header("accept", "application/json");

            if self.provider_kind == ProviderKind::FinancialDatasets {
                request = request
                    .header("Authorization", format!("Bearer {}", self.api_key))
                    .header("x-api-key", &self.api_key);
            }

            if !query.is_empty() {
                request = request.query(query);
            }

            let response = request.send().await;

            match response {
                Ok(resp) if resp.status().is_success() => {
                    return resp.json::<Value>().await.map_err(FexterError::Http)
                }
                Ok(resp) => {
                    let status = resp.status();
                    let body = resp
                        .text()
                        .await
                        .unwrap_or_else(|_| "<unreadable>".to_string());
                    if attempt == self.max_retries {
                        return Err(FexterError::Validation(format!(
                            "market data API returned {status}: {body}"
                        )));
                    }
                }
                Err(err) => {
                    if attempt == self.max_retries {
                        return Err(FexterError::Http(err));
                    }
                }
            }

            let backoff = 150_u64.saturating_mul(2_u64.pow(attempt));
            tokio::time::sleep(Duration::from_millis(backoff)).await;
        }

        Err(FexterError::Validation(
            "market data API request failed after retries".to_string(),
        ))
    }
}

fn detect_provider_kind(raw_base_url: &str) -> ProviderKind {
    let value = raw_base_url.to_ascii_lowercase();
    if value.contains("massive.com")
        || value.contains("polygon.io")
        || value.contains("/v2/aggs/")
        || value.contains("/v2/last/trade/")
        || value.contains("/v2/reference/news")
    {
        return ProviderKind::Massive;
    }

    if value.contains("alphavantage")
        || value.contains("global_quote")
        || value.contains("time_series_")
    {
        ProviderKind::AlphaVantage
    } else {
        ProviderKind::FinancialDatasets
    }
}

fn normalize_base_url(input: String, provider_kind: ProviderKind) -> String {
    if let Ok(mut url) = Url::parse(input.trim()) {
        let had_query = url.query().is_some();
        url.set_query(None);
        url.set_fragment(None);
        if matches!(
            provider_kind,
            ProviderKind::AlphaVantage | ProviderKind::Massive
        ) || had_query
        {
            url.set_path("/");
        }
        return url.to_string().trim_end_matches('/').to_string();
    }

    input.trim().trim_end_matches('/').to_string()
}

fn build_url(base_url: &str, path: &str) -> Result<String> {
    let clean_path = path.trim_start_matches('/');
    let base = if base_url.ends_with('/') {
        base_url.to_string()
    } else {
        format!("{base_url}/")
    };

    Url::parse(&base)
        .and_then(|url| url.join(clean_path))
        .map(|url| url.to_string())
        .map_err(|err| FexterError::Validation(format!("invalid base url '{base_url}': {err}")))
}

fn value_at<'a>(json: &'a Value, pointers: &[&str]) -> Option<&'a Value> {
    for pointer in pointers {
        if let Some(value) = json.pointer(pointer) {
            return Some(value);
        }
    }
    None
}

fn get_f64(json: &Value, pointers: &[&str]) -> Option<f64> {
    let value = value_at(json, pointers)?;
    if let Some(number) = value.as_f64() {
        return Some(number);
    }

    value.as_str().and_then(|s| s.parse::<f64>().ok())
}

fn get_percent_f64(json: &Value, pointers: &[&str]) -> Option<f64> {
    let value = value_at(json, pointers)?;
    if let Some(number) = value.as_f64() {
        return Some(number);
    }

    value.as_str().and_then(|s| {
        let cleaned = s.trim().trim_end_matches('%');
        cleaned.parse::<f64>().ok()
    })
}

fn get_f64_from_map(map: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(value) = map.get(*key) {
            if let Some(number) = value.as_f64() {
                return Some(number);
            }
            if let Some(s) = value.as_str() {
                if let Ok(parsed) = s.parse::<f64>() {
                    return Some(parsed);
                }
            }
        }
    }
    None
}

fn get_string(json: &Value, pointers: &[&str]) -> Option<String> {
    value_at(json, pointers)
        .and_then(|v| v.as_str())
        .map(ToString::to_string)
}

fn parse_datetime(value: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(value)
        .map(|dt| dt.with_timezone(&Utc))
        .ok()
        .or_else(|| {
            DateTime::parse_from_str(value, "%Y%m%dT%H%M%S")
                .map(|dt| dt.with_timezone(&Utc))
                .ok()
        })
        .or_else(|| {
            DateTime::parse_from_str(value, "%Y%m%dT%H%M")
                .map(|dt| dt.with_timezone(&Utc))
                .ok()
        })
        .or_else(|| {
            NaiveDate::parse_from_str(value, "%Y-%m-%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|naive| DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc))
        })
        .or_else(|| {
            NaiveDate::parse_from_str(value, "%Y%m%d")
                .ok()
                .and_then(|d| d.and_hms_opt(0, 0, 0))
                .map(|naive| DateTime::<Utc>::from_naive_utc_and_offset(naive, Utc))
        })
}

fn default_date_to_datetime(value: &str) -> DateTime<Utc> {
    parse_datetime(value).unwrap_or_else(Utc::now)
}

fn range_to_max_points(range: &str) -> Option<usize> {
    match range.to_ascii_lowercase().as_str() {
        "1d" => Some(1),
        "5d" => Some(5),
        "1mo" => Some(22),
        "3mo" => Some(66),
        "6mo" => Some(132),
        "1y" => Some(252),
        "2y" => Some(504),
        "5y" => Some(1260),
        "10y" => Some(2520),
        "max" | "all" => None,
        _ => None,
    }
}

fn range_to_days(range: &str) -> i64 {
    match range.to_ascii_lowercase().as_str() {
        "1d" => 1,
        "5d" => 5,
        "1mo" => 31,
        "3mo" => 92,
        "6mo" => 183,
        "1y" => 366,
        "2y" => 732,
        "5y" => 1828,
        "10y" => 3655,
        "max" | "all" => 7300,
        _ => 366,
    }
}

fn interval_to_massive(interval: &str) -> (usize, &'static str) {
    let lower = interval.to_ascii_lowercase();
    if lower == "1d" {
        return (1, "day");
    }
    if lower.ends_with("mo") {
        let n = lower
            .strip_suffix("mo")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        return (n.max(1), "month");
    }
    if lower.ends_with('w') {
        let n = lower
            .strip_suffix('w')
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        return (n.max(1), "week");
    }
    if lower.ends_with('h') {
        let n = lower
            .strip_suffix('h')
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        return (n.max(1), "hour");
    }
    if lower.ends_with('m') {
        let n = lower
            .strip_suffix('m')
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        return (n.max(1), "minute");
    }

    (1, "day")
}

fn sentiment_label_to_score(label: &str) -> f64 {
    match label.to_ascii_lowercase().as_str() {
        "positive" | "bullish" => 0.6,
        "negative" | "bearish" => -0.6,
        "neutral" => 0.0,
        _ => 0.0,
    }
}

fn trim_bars_by_range(mut bars: Vec<OhlcvBar>, range: &str) -> Vec<OhlcvBar> {
    if let Some(max_points) = range_to_max_points(range) {
        if bars.len() > max_points {
            let start = bars.len() - max_points;
            bars = bars.split_off(start);
        }
    }
    bars
}

fn get_datetime(json: &Value, pointers: &[&str]) -> Option<DateTime<Utc>> {
    let value = value_at(json, pointers)?;
    if let Some(s) = value.as_str() {
        return parse_datetime(s);
    }
    value.as_i64().and_then(datetime_from_epoch_guess)
}

fn datetime_from_epoch_guess(ts: i64) -> Option<DateTime<Utc>> {
    if ts > 1_000_000_000_000_000_000 {
        return DateTime::<Utc>::from_timestamp(ts / 1_000_000_000, (ts % 1_000_000_000) as u32);
    }
    if ts > 1_000_000_000_000_000 {
        return DateTime::<Utc>::from_timestamp(ts / 1_000_000, ((ts % 1_000_000) * 1_000) as u32);
    }
    if ts > 1_000_000_000_000 {
        return DateTime::<Utc>::from_timestamp_millis(ts);
    }
    if ts > 10_000_000_000 {
        return DateTime::<Utc>::from_timestamp(ts / 1_000, ((ts % 1_000) * 1_000_000) as u32);
    }
    DateTime::<Utc>::from_timestamp(ts, 0)
}

fn extract_alpha_series<'a>(
    json: &'a Value,
    interval: &str,
    is_daily: bool,
) -> Option<&'a serde_json::Map<String, Value>> {
    let series_key = if is_daily {
        "Time Series (Daily)".to_string()
    } else {
        format!("Time Series ({interval})")
    };

    json.get(&series_key)
        .or_else(|| json.get("Time Series (5min)"))
        .or_else(|| json.get("Time Series (15min)"))
        .or_else(|| json.get("Time Series (30min)"))
        .or_else(|| json.get("Time Series (60min)"))
        .and_then(|v| v.as_object())
}

fn default_universe() -> Vec<String> {
    const TICKERS: &[&str] = &[
        "AAPL", "MSFT", "NVDA", "AMZN", "GOOGL", "META", "BRK.B", "LLY", "AVGO", "TSLA", "JPM",
        "WMT", "XOM", "UNH", "V", "MA", "COST", "PG", "HD", "JNJ", "ABBV", "BAC", "KO", "MRK",
        "PEP", "CVX", "ORCL", "CSCO", "ADBE", "CRM", "NFLX", "AMD", "TMO", "ACN", "MCD", "LIN",
        "ABT", "DHR", "TXN", "WFC", "QCOM", "PM", "IBM", "CAT", "GE", "INTU", "AMGN", "DIS", "NOW",
        "VZ", "MS", "SPGI", "ISRG", "UBER", "RTX", "BLK", "GS", "BKNG", "LOW", "LRCX", "TJX", "DE",
        "AMAT", "SYK", "ADP", "PGR", "ETN", "C", "SCHW", "MU", "PANW", "MDT", "ADI", "SO", "PLD",
        "AXP", "TMUS", "CB", "ELV", "MMC", "GILD", "VRTX", "REGN", "CI", "ZTS", "NKE", "MDLZ",
        "SNPS", "FDX", "SHW", "INTC", "KLAC", "DUK", "MO", "T", "AON", "PYPL", "CDNS", "CME",
        "ICE", "EQIX", "HUM", "USB",
    ];

    TICKERS.iter().map(|t| t.to_string()).collect()
}

#[async_trait(?Send)]
impl MarketDataProvider for FinancialDatasetsClient {
    async fn quote(&self, ticker: &str) -> Result<Quote> {
        if self.provider_kind == ProviderKind::AlphaVantage {
            return self.quote_alpha_vantage(ticker).await;
        }
        if self.provider_kind == ProviderKind::Massive {
            return self.quote_massive(ticker).await;
        }

        let json = match self.get_json(&format!("/v1/quotes/{ticker}"), &[]).await {
            Ok(json) => json,
            Err(_) => {
                self.get_json("/v1/quote", &[("ticker", ticker.to_string())])
                    .await?
            }
        };

        let price = get_f64(
            &json,
            &[
                "/price",
                "/last_price",
                "/lastPrice",
                "/close",
                "/data/price",
                "/data/last_price",
                "/data/lastPrice",
                "/data/close",
                "/quote/price",
                "/quote/last_price",
                "/quote/close",
                "/snapshot/price",
                "/snapshot/lastPrice",
                "/results/0/price",
                "/results/0/close",
                "/data/0/price",
                "/data/0/close",
            ],
        );

        let Some(price) = price else {
            return self.quote_from_recent_bars(ticker).await;
        };

        let change_pct = get_f64(
            &json,
            &[
                "/change_pct",
                "/change_percent",
                "/data/change_pct",
                "/data/change_percent",
                "/percent_change",
            ],
        )
        .unwrap_or(0.0);

        let volume = get_f64(
            &json,
            &[
                "/volume",
                "/data/volume",
                "/avg_volume",
                "/data/0/volume",
                "/snapshot/volume",
            ],
        )
        .unwrap_or(0.0);
        let market_time = get_datetime(
            &json,
            &[
                "/market_time",
                "/timestamp",
                "/datetime",
                "/data/market_time",
                "/data/timestamp",
                "/data/0/timestamp",
                "/data/0/datetime",
            ],
        )
        .unwrap_or_else(Utc::now);

        Ok(Quote {
            ticker: ticker.to_uppercase(),
            price,
            change_pct,
            volume,
            market_time,
        })
    }

    async fn fundamentals(&self, ticker: &str) -> Result<Fundamentals> {
        if self.provider_kind == ProviderKind::AlphaVantage {
            return self.fundamentals_alpha_vantage(ticker).await;
        }
        if self.provider_kind == ProviderKind::Massive {
            return self.fundamentals_massive(ticker).await;
        }

        let json = match self
            .get_json(&format!("/v1/fundamentals/{ticker}"), &[])
            .await
        {
            Ok(json) => json,
            Err(_) => {
                self.get_json("/v1/fundamentals", &[("ticker", ticker.to_string())])
                    .await?
            }
        };

        Ok(Fundamentals {
            ticker: ticker.to_uppercase(),
            pe: get_f64(&json, &["/pe", "/data/pe", "/metrics/pe"]),
            pb: get_f64(&json, &["/pb", "/data/pb", "/metrics/pb"]),
            ev_ebitda: get_f64(
                &json,
                &["/ev_ebitda", "/data/ev_ebitda", "/metrics/ev_ebitda"],
            ),
            rev_growth: get_f64(
                &json,
                &["/rev_growth", "/data/rev_growth", "/metrics/rev_growth"],
            ),
            eps_growth: get_f64(
                &json,
                &["/eps_growth", "/data/eps_growth", "/metrics/eps_growth"],
            ),
            roe: get_f64(&json, &["/roe", "/data/roe", "/metrics/roe"]),
            debt_to_equity: get_f64(
                &json,
                &[
                    "/debt_to_equity",
                    "/data/debt_to_equity",
                    "/metrics/debt_to_equity",
                ],
            ),
            fcf_yield: get_f64(
                &json,
                &["/fcf_yield", "/data/fcf_yield", "/metrics/fcf_yield"],
            ),
        })
    }

    async fn historical_bars(
        &self,
        ticker: &str,
        range: &str,
        interval: &str,
    ) -> Result<Vec<OhlcvBar>> {
        if self.provider_kind == ProviderKind::AlphaVantage {
            return self
                .historical_bars_alpha_vantage(ticker, range, interval)
                .await;
        }
        if self.provider_kind == ProviderKind::Massive {
            return self.historical_bars_massive(ticker, range, interval).await;
        }

        let query = vec![
            ("ticker", ticker.to_string()),
            ("range", range.to_string()),
            ("interval", interval.to_string()),
        ];
        let primary = self
            .get_json(
                &format!("/v1/prices/{ticker}"),
                &[
                    ("range", range.to_string()),
                    ("interval", interval.to_string()),
                ],
            )
            .await;
        let json = match primary {
            Ok(json) => json,
            Err(_) => self.get_json("/v1/prices", &query).await?,
        };

        let bars_value = json
            .pointer("/bars")
            .or_else(|| json.pointer("/data/bars"))
            .or_else(|| json.pointer("/data"))
            .unwrap_or(&json);

        let bars_array = bars_value.as_array().ok_or_else(|| {
            FexterError::MissingData(format!("historical bars missing for {ticker}"))
        })?;

        let mut bars = Vec::with_capacity(bars_array.len());
        for item in bars_array {
            let timestamp =
                get_datetime(item, &["/timestamp", "/datetime", "/date"]).unwrap_or_else(Utc::now);
            let open = get_f64(item, &["/open", "/o"]).unwrap_or(0.0);
            let high = get_f64(item, &["/high", "/h"]).unwrap_or(open);
            let low = get_f64(item, &["/low", "/l"]).unwrap_or(open);
            let close = get_f64(item, &["/close", "/c"]).unwrap_or(open);
            let volume = get_f64(item, &["/volume", "/v"]).unwrap_or(0.0);

            bars.push(OhlcvBar {
                timestamp,
                open,
                high,
                low,
                close,
                volume,
            });
        }

        bars.sort_by_key(|b| b.timestamp);
        Ok(bars)
    }

    async fn top_liquid_universe(&self, universe: &str) -> Result<Vec<String>> {
        if matches!(
            self.provider_kind,
            ProviderKind::AlphaVantage | ProviderKind::Massive
        ) {
            return Ok(default_universe());
        }

        let attempt = self
            .get_json(
                "/v1/universes/top-liquid",
                &[("name", universe.to_string()), ("limit", "500".to_string())],
            )
            .await;

        let mut tickers = match attempt {
            Ok(json) => {
                let arr = json
                    .pointer("/tickers")
                    .or_else(|| json.pointer("/data/tickers"))
                    .or_else(|| json.pointer("/data"))
                    .and_then(|v| v.as_array());

                if let Some(items) = arr {
                    items
                        .iter()
                        .filter_map(|item| {
                            if let Some(symbol) = item.as_str() {
                                return Some(symbol.to_uppercase());
                            }
                            item.pointer("/ticker")
                                .or_else(|| item.pointer("/symbol"))
                                .and_then(|v| v.as_str())
                                .map(|s| s.to_uppercase())
                        })
                        .collect::<Vec<_>>()
                } else {
                    Vec::new()
                }
            }
            Err(_) => Vec::new(),
        };

        if tickers.is_empty() {
            tickers = default_universe();
        }

        Ok(tickers)
    }

    async fn news(&self, ticker: &str, limit: usize) -> Result<Vec<NewsItem>> {
        if self.provider_kind == ProviderKind::AlphaVantage {
            return self.news_alpha_vantage(ticker, limit).await;
        }
        if self.provider_kind == ProviderKind::Massive {
            return self.news_massive(ticker, limit).await;
        }

        let query = vec![("ticker", ticker.to_string()), ("limit", limit.to_string())];

        let primary = self
            .get_json(
                &format!("/v1/news/{ticker}"),
                &[("limit", limit.to_string())],
            )
            .await;
        let json = match primary {
            Ok(json) => json,
            Err(_) => self.get_json("/v1/news", &query).await?,
        };

        let items = json
            .pointer("/items")
            .or_else(|| json.pointer("/data/items"))
            .or_else(|| json.pointer("/data"))
            .or_else(|| json.pointer("/news"))
            .and_then(|v| v.as_array())
            .ok_or_else(|| FexterError::MissingData(format!("news not available for {ticker}")))?;

        let mut result = Vec::with_capacity(items.len());
        for item in items {
            let title = get_string(item, &["/title", "/headline"])
                .unwrap_or_else(|| "Untitled".to_string());
            let published_at = get_datetime(
                item,
                &["/published_at", "/published", "/timestamp", "/date"],
            )
            .unwrap_or_else(Utc::now);
            let source = get_string(item, &["/source", "/publisher", "/site"])
                .unwrap_or_else(|| "Unknown".to_string());
            let relevance = get_f64(item, &["/relevance", "/score"])
                .unwrap_or(0.5)
                .clamp(0.0, 1.0);
            let sentiment = get_f64(item, &["/sentiment", "/sentiment_score"])
                .unwrap_or(0.0)
                .clamp(-1.0, 1.0);
            let url = get_string(item, &["/url", "/link"]);

            result.push(NewsItem {
                source,
                title,
                published_at,
                sentiment,
                relevance,
                url,
            });
        }

        Ok(result)
    }
}
