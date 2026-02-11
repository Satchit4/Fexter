use std::{collections::HashSet, future::Future, time::Duration};

use chrono::NaiveDate;
use clap::Parser;
use reqwest::Client;
use serde::{de::DeserializeOwned, Serialize};

use fexter::{
    analytics::{
        indicators::compute_technical_set, scoring::score_analysis,
        sentiment::aggregate_news_sentiment,
    },
    backtest::engine::BacktestEngine,
    cli::{Cli, Commands, ReportFormat, WatchlistCommands},
    config::Config,
    error::{FexterError, Result},
    models::{AnalysisResult, CompareResult, NewsItem, ScanRow},
    output::{
        json::to_pretty_json,
        table::{
            analysis_markdown_report, analysis_table, backtest_table, compare_table, quote_table,
            scan_table, watchlists_table,
        },
    },
    providers::{
        exa::ExaNewsClient, financial_datasets::FinancialDatasetsClient, llm::LlmNarrativeClient,
        MarketDataProvider, NarrativeProvider, NewsProvider,
    },
    storage::sqlite::Storage,
};

#[tokio::main(flavor = "current_thread")]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("error: {err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    let config = Config::load()?;

    let storage = Storage::new(&config.db_path)?;
    storage.init()?;

    let http_client = Client::builder()
        .timeout(Duration::from_secs(config.request_timeout_secs))
        .build()?;

    match cli.command {
        Commands::Watchlist { command } => {
            handle_watchlist(command, &storage).await?;
            return Ok(());
        }
        _ => {}
    }

    let financial_key = config.require_financial_api_key()?.to_string();
    let market_provider = FinancialDatasetsClient::new(
        http_client.clone(),
        config.financial_base_url.clone(),
        financial_key,
        config.max_retries,
        config.min_request_interval_ms,
    );

    let exa_provider = config.exa_api_key.as_ref().map(|key| {
        ExaNewsClient::new(
            http_client.clone(),
            key.clone(),
            config.exa_base_url.clone(),
            config.max_retries,
            config.min_request_interval_ms,
        )
    });

    let llm_provider = LlmNarrativeClient::new(
        http_client,
        config.openai_api_key.clone(),
        config.openrouter_api_key.clone(),
        config.openrouter_base_url.clone(),
    );

    match cli.command {
        Commands::Quote {
            ticker,
            range,
            interval,
            json,
        } => {
            let quote = cached_call(
                &storage,
                &format!("quote:{}", ticker.to_uppercase()),
                config.cache_ttl_secs,
                || market_provider.quote(&ticker),
            )
            .await?;

            if json {
                println!("{}", to_pretty_json(&quote)?);
            } else {
                println!("{}", quote_table(&quote));

                let bars = cached_call(
                    &storage,
                    &format!("bars:{}:{range}:{interval}", ticker.to_uppercase()),
                    config.cache_ttl_secs,
                    || market_provider.historical_bars(&ticker, &range, &interval),
                )
                .await?;

                if let (Some(first), Some(last)) = (bars.first(), bars.last()) {
                    let pct = if first.close.abs() > f64::EPSILON {
                        ((last.close - first.close) / first.close) * 100.0
                    } else {
                        0.0
                    };
                    println!(
                        "\nRange {} / interval {}: {} bars, period return {:.2}%",
                        range,
                        interval,
                        bars.len(),
                        pct
                    );
                }
            }
        }
        Commands::Analyze {
            ticker,
            with_llm,
            json,
        } => {
            config.require_exa_api_key()?;
            let mut result = build_analysis(
                &ticker,
                &market_provider,
                exa_provider.as_ref(),
                &storage,
                config.cache_ttl_secs,
            )
            .await?;

            if with_llm {
                result.commentary = llm_provider.generate_commentary(&result).await?;
            }

            storage.save_analysis_run(&result)?;

            if json {
                println!("{}", to_pretty_json(&result)?);
            } else {
                println!("{}", analysis_table(&result));
            }
        }
        Commands::Compare {
            ticker_a,
            ticker_b,
            json,
        } => {
            config.require_exa_api_key()?;
            let left = build_analysis(
                &ticker_a,
                &market_provider,
                exa_provider.as_ref(),
                &storage,
                config.cache_ttl_secs,
            )
            .await?;
            let right = build_analysis(
                &ticker_b,
                &market_provider,
                exa_provider.as_ref(),
                &storage,
                config.cache_ttl_secs,
            )
            .await?;

            let winner = if left.score.total >= right.score.total {
                left.ticker.clone()
            } else {
                right.ticker.clone()
            };

            let result = CompareResult {
                left,
                right,
                winner,
            };

            if json {
                println!("{}", to_pretty_json(&result)?);
            } else {
                println!("{}", compare_table(&result));
            }
        }
        Commands::Scan {
            universe,
            limit,
            min_score,
            json,
        } => {
            config.require_exa_api_key()?;
            let rows = scan_universe(
                &universe,
                limit,
                min_score,
                &market_provider,
                exa_provider.as_ref(),
                &storage,
                config.cache_ttl_secs,
            )
            .await?;

            if json {
                println!("{}", to_pretty_json(&rows)?);
            } else {
                println!("{}", scan_table(&rows));
            }
        }
        Commands::Backtest {
            ticker,
            universe,
            from,
            to,
            fee_bps,
            slippage_bps,
            sweep,
            json,
        } => {
            let from = parse_optional_date(from.as_deref())?;
            let to = parse_optional_date(to.as_deref())?;
            let sweep = BacktestEngine::parse_sweep(sweep.as_deref())?;
            let engine = BacktestEngine::new(fee_bps, slippage_bps);

            let result = if let Some(ticker) = ticker {
                let bars = cached_call(
                    &storage,
                    &format!("bars:{}:5y:1d", ticker.to_uppercase()),
                    config.cache_ttl_secs,
                    || market_provider.historical_bars(&ticker, "5y", "1d"),
                )
                .await?;

                engine.run_ticker(&ticker.to_uppercase(), &bars, from, to, &sweep)?
            } else {
                let universe_name = universe.unwrap_or_else(|| "top500".to_string());
                let tickers = cached_call(
                    &storage,
                    &format!("universe:{universe_name}"),
                    86_400,
                    || market_provider.top_liquid_universe(&universe_name),
                )
                .await?;

                let mut bars_by_ticker = Vec::new();
                for symbol in &tickers {
                    if let Ok(bars) = cached_call(
                        &storage,
                        &format!("bars:{}:5y:1d", symbol),
                        config.cache_ttl_secs,
                        || market_provider.historical_bars(symbol, "5y", "1d"),
                    )
                    .await
                    {
                        bars_by_ticker.push((symbol.clone(), bars));
                    }
                }

                engine.run_universe(&tickers, &bars_by_ticker, from, to, &sweep)?
            };

            storage.save_backtest_run(&result)?;

            if json {
                println!("{}", to_pretty_json(&result)?);
            } else {
                println!("{}", backtest_table(&result));
            }
        }
        Commands::Report {
            ticker,
            with_llm,
            format,
        } => {
            config.require_exa_api_key()?;
            let mut result = build_analysis(
                &ticker,
                &market_provider,
                exa_provider.as_ref(),
                &storage,
                config.cache_ttl_secs,
            )
            .await?;

            if with_llm {
                result.commentary = llm_provider.generate_commentary(&result).await?;
            }

            storage.save_analysis_run(&result)?;

            match format {
                ReportFormat::Md => println!("{}", analysis_markdown_report(&result)),
                ReportFormat::Json => println!("{}", to_pretty_json(&result)?),
            }
        }
        Commands::Watchlist { .. } => unreachable!(),
    }

    Ok(())
}

async fn handle_watchlist(command: WatchlistCommands, storage: &Storage) -> Result<()> {
    match command {
        WatchlistCommands::Create { name } => {
            storage.create_watchlist(&name)?;
            println!("created watchlist {name}");
        }
        WatchlistCommands::Add { name, ticker } => {
            storage.add_watchlist_item(&name, &ticker)?;
            println!("added {} to {}", ticker.to_uppercase(), name);
        }
        WatchlistCommands::Remove { name, ticker } => {
            storage.remove_watchlist_item(&name, &ticker)?;
            println!("removed {} from {}", ticker.to_uppercase(), name);
        }
        WatchlistCommands::List { json } => {
            let watchlists = storage.list_watchlists()?;
            if json {
                println!("{}", to_pretty_json(&watchlists)?);
            } else {
                println!("{}", watchlists_table(&watchlists));
            }
        }
    }

    Ok(())
}

async fn build_analysis<M: MarketDataProvider, N: NewsProvider>(
    ticker: &str,
    market_provider: &M,
    exa_provider: Option<&N>,
    storage: &Storage,
    cache_ttl_secs: i64,
) -> Result<AnalysisResult> {
    let ticker = ticker.to_uppercase();

    let quote = cached_call(storage, &format!("quote:{ticker}"), cache_ttl_secs, || {
        market_provider.quote(&ticker)
    })
    .await?;

    let fundamentals = cached_call(
        storage,
        &format!("fundamentals:{ticker}"),
        cache_ttl_secs,
        || market_provider.fundamentals(&ticker),
    )
    .await?;

    let bars = cached_call(
        storage,
        &format!("bars:{ticker}:1y:1d"),
        cache_ttl_secs,
        || market_provider.historical_bars(&ticker, "1y", "1d"),
    )
    .await?;

    let technical = compute_technical_set(&bars)?;

    let mut combined_news = cached_call(
        storage,
        &format!("news:{ticker}:market"),
        cache_ttl_secs,
        || market_provider.news(&ticker, 20),
    )
    .await
    .unwrap_or_default();

    if let Some(exa) = exa_provider {
        let exa_news = cached_call(
            storage,
            &format!("news:{ticker}:exa"),
            cache_ttl_secs,
            || exa.enrich_news(&ticker, 12),
        )
        .await
        .unwrap_or_default();

        combined_news.extend(exa_news);
    }

    let news = dedupe_news(combined_news);
    let sentiment = aggregate_news_sentiment(&news);
    let (score, explanations) = score_analysis(&quote, &fundamentals, &technical, sentiment);

    Ok(AnalysisResult {
        ticker,
        quote,
        fundamentals,
        technical,
        news,
        score,
        explanations,
        commentary: None,
    })
}

async fn scan_universe<M: MarketDataProvider, N: NewsProvider>(
    universe: &str,
    limit: usize,
    min_score: f64,
    market_provider: &M,
    exa_provider: Option<&N>,
    storage: &Storage,
    cache_ttl_secs: i64,
) -> Result<Vec<ScanRow>> {
    let tickers = cached_call(storage, &format!("universe:{universe}"), 86_400, || {
        market_provider.top_liquid_universe(universe)
    })
    .await?;

    let mut rows = Vec::new();
    for ticker in tickers {
        let analysis = match build_analysis(
            &ticker,
            market_provider,
            exa_provider,
            storage,
            cache_ttl_secs,
        )
        .await
        {
            Ok(a) => a,
            Err(err) => {
                eprintln!("warning: scan skipped {ticker}: {err}");
                continue;
            }
        };

        if analysis.score.total < min_score {
            continue;
        }

        rows.push(ScanRow {
            ticker: analysis.ticker,
            price: analysis.quote.price,
            change_pct: analysis.quote.change_pct,
            total_score: analysis.score.total,
            sentiment: analysis.score.sentiment,
        });
    }

    rows.sort_by(|a, b| b.total_score.total_cmp(&a.total_score));
    rows.truncate(limit);
    Ok(rows)
}

fn dedupe_news(items: Vec<NewsItem>) -> Vec<NewsItem> {
    let mut seen = HashSet::new();
    let mut unique = Vec::new();

    let mut sorted = items;
    sorted.sort_by(|a, b| b.published_at.cmp(&a.published_at));

    for item in sorted {
        let key = format!(
            "{}:{}",
            item.source.to_lowercase(),
            item.title.to_lowercase()
        );
        if seen.insert(key) {
            unique.push(item);
        }
    }

    unique
}

fn parse_optional_date(value: Option<&str>) -> Result<Option<NaiveDate>> {
    value
        .map(|v| NaiveDate::parse_from_str(v, "%Y-%m-%d").map_err(FexterError::DateParse))
        .transpose()
}

async fn cached_call<T, F, Fut>(
    storage: &Storage,
    key: &str,
    ttl_seconds: i64,
    fetcher: F,
) -> Result<T>
where
    T: Serialize + DeserializeOwned,
    F: FnOnce() -> Fut,
    Fut: Future<Output = Result<T>>,
{
    if let Some(cached) = storage.cache_get::<T>(key)? {
        return Ok(cached);
    }

    let value = fetcher().await?;
    storage.cache_set(key, &value, ttl_seconds)?;
    Ok(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone, Utc};

    #[test]
    fn dedupe_news_keeps_latest_distinct_titles() {
        let now = Utc::now();
        let items = vec![
            NewsItem {
                source: "x".to_string(),
                title: "AAPL beats estimates".to_string(),
                published_at: now,
                sentiment: 0.5,
                relevance: 1.0,
                url: None,
            },
            NewsItem {
                source: "x".to_string(),
                title: "AAPL beats estimates".to_string(),
                published_at: now - Duration::hours(1),
                sentiment: 0.3,
                relevance: 0.8,
                url: None,
            },
        ];

        let deduped = dedupe_news(items);
        assert_eq!(deduped.len(), 1);
    }

    #[test]
    fn date_parser_handles_none_and_value() {
        assert_eq!(parse_optional_date(None).expect("none should parse"), None);
        let date = parse_optional_date(Some("2025-01-02")).expect("date should parse");
        assert_eq!(
            date,
            Some(
                Utc.with_ymd_and_hms(2025, 1, 2, 0, 0, 0)
                    .unwrap()
                    .date_naive()
            )
        );
    }
}
