use chrono::{Duration, Utc};
use fexter::providers::{financial_datasets::FinancialDatasetsClient, MarketDataProvider};
use reqwest::Client;
use serde_json::json;
use wiremock::{
    matchers::{method, path, path_regex, query_param},
    Mock, MockServer, ResponseTemplate,
};

fn bars_payload(count: usize) -> serde_json::Value {
    let start = Utc::now() - Duration::days(count as i64);
    let bars = (0..count)
        .map(|i| {
            let close = 100.0 + i as f64 * 0.2;
            json!({
                "timestamp": (start + Duration::days(i as i64)).to_rfc3339(),
                "open": close - 0.3,
                "high": close + 0.5,
                "low": close - 0.6,
                "close": close,
                "volume": 1_000_000.0,
            })
        })
        .collect::<Vec<_>>();

    json!({ "bars": bars })
}

#[tokio::test(flavor = "current_thread")]
async fn financial_provider_parses_quote_and_bars() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/quotes/AAPL"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "price": 191.22,
            "change_pct": 1.34,
            "volume": 28400000,
            "market_time": "2025-02-10T20:00:00Z"
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/fundamentals/AAPL"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "pe": 25.1,
            "pb": 8.1,
            "ev_ebitda": 18.2,
            "rev_growth": 0.11,
            "eps_growth": 0.14,
            "roe": 0.24,
            "debt_to_equity": 1.2,
            "fcf_yield": 0.04
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/prices/AAPL"))
        .respond_with(ResponseTemplate::new(200).set_body_json(bars_payload(260)))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/news/AAPL"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "items": [
                {
                    "source": "Reuters",
                    "title": "Apple beats expectations",
                    "published_at": "2025-02-10T20:00:00Z",
                    "sentiment": 0.7,
                    "relevance": 0.9
                }
            ]
        })))
        .mount(&server)
        .await;

    let provider = FinancialDatasetsClient::new(Client::new(), server.uri(), "test_key", 0, 0);

    let quote = provider.quote("AAPL").await.expect("quote should parse");
    assert_eq!(quote.ticker, "AAPL");
    assert!(quote.price > 0.0);

    let fundamentals = provider
        .fundamentals("AAPL")
        .await
        .expect("fundamentals should parse");
    assert!(fundamentals.pe.is_some());

    let bars = provider
        .historical_bars("AAPL", "1y", "1d")
        .await
        .expect("bars should parse");
    assert_eq!(bars.len(), 260);

    let news = provider.news("AAPL", 5).await.expect("news should parse");
    assert_eq!(news.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn financial_provider_falls_back_to_recent_bars_when_quote_price_missing() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v1/quotes/AAPL"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "ok",
            "data": [{"symbol": "AAPL"}]
        })))
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v1/prices/AAPL"))
        .respond_with(ResponseTemplate::new(200).set_body_json(bars_payload(5)))
        .mount(&server)
        .await;

    let provider = FinancialDatasetsClient::new(
        Client::new(),
        format!("{}/query?apikey=placeholder", server.uri()),
        "test_key",
        0,
        0,
    );

    let quote = provider
        .quote("AAPL")
        .await
        .expect("fallback quote should parse");
    assert_eq!(quote.ticker, "AAPL");
    assert!(quote.price > 0.0);
    assert!(quote.volume > 0.0);
}

#[tokio::test(flavor = "current_thread")]
async fn alpha_vantage_mode_parses_quote_fundamentals_bars_and_news() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/query"))
        .and(query_param("function", "GLOBAL_QUOTE"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Global Quote": {
                "01. symbol": "AAPL",
                "05. price": "191.22",
                "06. volume": "28400000",
                "10. change percent": "1.34%",
                "07. latest trading day": "2025-02-10"
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/query"))
        .and(query_param("function", "OVERVIEW"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Symbol": "AAPL",
            "PERatio": "25.1",
            "PriceToBookRatio": "8.1",
            "EVToEBITDA": "18.2",
            "QuarterlyRevenueGrowthYOY": "0.11",
            "QuarterlyEarningsGrowthYOY": "0.14",
            "ReturnOnEquityTTM": "0.24",
            "DebtToEquity": "1.2",
            "FreeCashFlow": "100000000",
            "MarketCapitalization": "2000000000"
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/query"))
        .and(query_param("function", "TIME_SERIES_DAILY_ADJUSTED"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "Time Series (Daily)": {
                "2025-02-10": {
                    "1. open": "190.0",
                    "2. high": "192.0",
                    "3. low": "189.0",
                    "4. close": "191.0",
                    "6. volume": "1000000"
                },
                "2025-02-11": {
                    "1. open": "191.0",
                    "2. high": "193.0",
                    "3. low": "190.0",
                    "4. close": "192.0",
                    "6. volume": "1100000"
                }
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/query"))
        .and(query_param("function", "NEWS_SENTIMENT"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "feed": [
                {
                    "title": "Apple posts strong growth",
                    "source": "Reuters",
                    "time_published": "20250211T130000",
                    "overall_sentiment_score": "0.61",
                    "relevance_score": "0.88",
                    "url": "https://example.com/news/apple"
                }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = FinancialDatasetsClient::new(
        Client::new(),
        format!("{}/alphavantage.co", server.uri()),
        "test_key",
        0,
        0,
    );

    let quote = provider.quote("AAPL").await.expect("quote should parse");
    assert_eq!(quote.ticker, "AAPL");
    assert!(quote.price > 0.0);

    let fundamentals = provider
        .fundamentals("AAPL")
        .await
        .expect("fundamentals should parse");
    assert!(fundamentals.pe.is_some());
    assert!(fundamentals.fcf_yield.is_some());

    let bars = provider
        .historical_bars("AAPL", "1mo", "1d")
        .await
        .expect("bars should parse");
    assert_eq!(bars.len(), 2);

    let news = provider.news("AAPL", 5).await.expect("news should parse");
    assert_eq!(news.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn massive_mode_parses_quote_fundamentals_bars_and_news() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/last/trade/AAPL"))
        .and(query_param("apiKey", "test_key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
        "status": "OK",
            "results": {
                "T": "AAPL",
                "p": 191.22,
                "s": 28400000,
                "t": 1739236800000i64,
                "change_percent": 1.34
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v3/reference/tickers/AAPL"))
        .and(query_param("apiKey", "test_key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "OK",
            "results": {
                "ticker": "AAPL",
                "pe_ratio": 25.1,
                "pb_ratio": 8.1,
                "ev_to_ebitda": 18.2
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path_regex(r"/v2/aggs/ticker/AAPL/range/1/day/[^/]+/[^/]+"))
        .and(query_param("apiKey", "test_key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "OK",
            "results": [
                { "t": 1739145600000i64, "o": 190.0, "h": 192.0, "l": 189.0, "c": 191.0, "v": 1000000 },
                { "t": 1739232000000i64, "o": 191.0, "h": 193.0, "l": 190.0, "c": 192.0, "v": 1100000 }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v2/reference/news"))
        .and(query_param("apiKey", "test_key"))
        .and(query_param("ticker", "AAPL"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "OK",
            "results": [
                {
                    "title": "Apple posts strong growth",
                    "published_utc": "2025-02-11T13:00:00Z",
                    "publisher": { "name": "Reuters" },
                    "article_url": "https://example.com/news/apple",
                    "insights": [{ "sentiment": "positive" }]
                }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = FinancialDatasetsClient::new(
        Client::new(),
        format!(
            "{}/massive.com/v3/reference/dividends?apiKey=test_key",
            server.uri()
        ),
        "test_key",
        0,
        0,
    );

    let quote = provider.quote("AAPL").await.expect("quote should parse");
    assert_eq!(quote.ticker, "AAPL");
    assert!(quote.price > 0.0);

    let fundamentals = provider
        .fundamentals("AAPL")
        .await
        .expect("fundamentals should parse");
    assert!(fundamentals.pe.is_some());

    let bars = provider
        .historical_bars("AAPL", "1mo", "1d")
        .await
        .expect("bars should parse");
    assert_eq!(bars.len(), 2);

    let news = provider.news("AAPL", 5).await.expect("news should parse");
    assert_eq!(news.len(), 1);
}

#[tokio::test(flavor = "current_thread")]
async fn massive_mode_quote_falls_back_when_last_trade_fails() {
    let server = MockServer::start().await;

    Mock::given(method("GET"))
        .and(path("/v2/last/trade/AAPL"))
        .respond_with(ResponseTemplate::new(404).set_body_string("not found"))
        .expect(1)
        .mount(&server)
        .await;

    Mock::given(method("GET"))
        .and(path("/v2/aggs/ticker/AAPL/prev"))
        .and(query_param("apiKey", "test_key"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "status": "OK",
            "results": [
                { "t": 1739232000000i64, "o": 191.0, "h": 193.0, "l": 190.0, "c": 192.0, "v": 1100000 }
            ]
        })))
        .expect(1)
        .mount(&server)
        .await;

    let provider = FinancialDatasetsClient::new(
        Client::new(),
        format!("{}/massive.com", server.uri()),
        "test_key",
        0,
        0,
    );

    let quote = provider
        .quote("AAPL")
        .await
        .expect("fallback quote should parse");
    assert_eq!(quote.ticker, "AAPL");
    assert_eq!(quote.price, 192.0);
}
