use chrono::{Duration, Utc};
use fexter::{
    analytics::{
        indicators::compute_technical_set, scoring::score_analysis,
        sentiment::aggregate_news_sentiment,
    },
    backtest::engine::BacktestEngine,
    models::{Fundamentals, NewsItem, OhlcvBar, Quote},
    providers::{llm::LlmNarrativeClient, NarrativeProvider},
};
use reqwest::Client;

fn sample_bars(count: usize) -> Vec<OhlcvBar> {
    let start = Utc::now() - Duration::days(count as i64);
    (0..count)
        .map(|i| {
            let close = 100.0 + i as f64 * 0.35 + (i as f64 / 10.0).sin();
            OhlcvBar {
                timestamp: start + Duration::days(i as i64),
                open: close - 0.4,
                high: close + 0.7,
                low: close - 0.8,
                close,
                volume: 1_000_000.0,
            }
        })
        .collect()
}

#[test]
fn scenario_analysis_yields_non_empty_score_and_technical() {
    let quote = Quote {
        ticker: "AAPL".to_string(),
        price: 192.0,
        change_pct: 1.5,
        volume: 25_000_000.0,
        market_time: Utc::now(),
    };

    let fundamentals = Fundamentals {
        ticker: "AAPL".to_string(),
        pe: Some(25.0),
        pb: Some(8.0),
        ev_ebitda: Some(17.0),
        rev_growth: Some(0.12),
        eps_growth: Some(0.14),
        roe: Some(0.21),
        debt_to_equity: Some(1.1),
        fcf_yield: Some(0.05),
    };

    let technical = compute_technical_set(&sample_bars(260)).expect("technical should compute");
    let news = vec![NewsItem {
        source: "Reuters".to_string(),
        title: "Apple beats expectations with strong growth".to_string(),
        published_at: Utc::now(),
        sentiment: 0.8,
        relevance: 0.9,
        url: None,
    }];

    let sentiment = aggregate_news_sentiment(&news);
    let (score, _) = score_analysis(&quote, &fundamentals, &technical, sentiment);

    assert!(score.total > 0.0);
    assert!(technical.sma200 > 0.0);
}

#[test]
fn scenario_backtest_is_deterministic_on_fixture() {
    let engine = BacktestEngine::new(5.0, 2.0);
    let bars = sample_bars(320);

    let first = engine
        .run_ticker("SPY", &bars, None, None, &[(20, 200)])
        .expect("first run should work");
    let second = engine
        .run_ticker("SPY", &bars, None, None, &[(20, 200)])
        .expect("second run should work");

    assert_eq!(first.trades.len(), second.trades.len());
    assert!((first.metrics.cagr - second.metrics.cagr).abs() < 1e-12);
}

#[tokio::test(flavor = "current_thread")]
async fn missing_llm_keys_returns_none_commentary() {
    let client = LlmNarrativeClient::new(Client::new(), None, None, "https://openrouter.ai/api/v1");

    let quote = Quote {
        ticker: "AAPL".to_string(),
        price: 190.0,
        change_pct: 1.0,
        volume: 10_000_000.0,
        market_time: Utc::now(),
    };

    let fundamentals = Fundamentals {
        ticker: "AAPL".to_string(),
        pe: Some(20.0),
        pb: Some(6.0),
        ev_ebitda: Some(15.0),
        rev_growth: Some(0.1),
        eps_growth: Some(0.12),
        roe: Some(0.2),
        debt_to_equity: Some(1.0),
        fcf_yield: Some(0.04),
    };

    let bars = sample_bars(260);
    let technical = compute_technical_set(&bars).expect("technical set");
    let (score, explanations) = score_analysis(&quote, &fundamentals, &technical, Some(0.2));

    let analysis = fexter::models::AnalysisResult {
        ticker: "AAPL".to_string(),
        quote,
        fundamentals,
        technical,
        news: vec![],
        score,
        explanations,
        commentary: None,
    };

    let commentary = client
        .generate_commentary(&analysis)
        .await
        .expect("commentary call should succeed without keys");

    assert!(commentary.is_none());
}
