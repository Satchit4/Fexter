use comfy_table::{presets::UTF8_FULL, Cell, ContentArrangement, Table};

use crate::models::{AnalysisResult, BacktestResult, CompareResult, Quote, ScanRow, Watchlist};

pub fn quote_table(quote: &Quote) -> String {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_content_arrangement(ContentArrangement::Dynamic)
        .set_header(vec!["Ticker", "Price", "Change %", "Volume", "Market Time"]);

    table.add_row(vec![
        Cell::new(&quote.ticker),
        Cell::new(format!("{:.2}", quote.price)),
        Cell::new(format!("{:.2}%", quote.change_pct)),
        Cell::new(format!("{:.0}", quote.volume)),
        Cell::new(quote.market_time.to_rfc3339()),
    ]);

    table.to_string()
}

pub fn analysis_table(result: &AnalysisResult) -> String {
    let mut summary = Table::new();
    summary
        .load_preset(UTF8_FULL)
        .set_header(vec!["Ticker", "Price", "Total Score", "RSI14", "MACD"])
        .add_row(vec![
            Cell::new(&result.ticker),
            Cell::new(format!("{:.2}", result.quote.price)),
            Cell::new(format!("{:.1}", result.score.total)),
            Cell::new(format!("{:.2}", result.technical.rsi14)),
            Cell::new(format!("{:.3}", result.technical.macd)),
        ]);

    let mut pillars = Table::new();
    pillars
        .load_preset(UTF8_FULL)
        .set_header(vec!["Pillar", "Score", "Note"]);

    for item in &result.explanations {
        pillars.add_row(vec![
            Cell::new(&item.pillar),
            Cell::new(
                item.score
                    .map(|s| format!("{s:.1}"))
                    .unwrap_or_else(|| "n/a".to_string()),
            ),
            Cell::new(&item.note),
        ]);
    }

    let mut news = Table::new();
    news.load_preset(UTF8_FULL)
        .set_header(vec!["Source", "Title", "Sentiment", "Relevance"]);
    for n in result.news.iter().take(5) {
        news.add_row(vec![
            Cell::new(&n.source),
            Cell::new(&n.title),
            Cell::new(format!("{:.2}", n.sentiment)),
            Cell::new(format!("{:.2}", n.relevance)),
        ]);
    }

    let mut output = String::new();
    output.push_str(&summary.to_string());
    output.push_str("\n\n");
    output.push_str(&pillars.to_string());

    if !result.news.is_empty() {
        output.push_str("\n\n");
        output.push_str(&news.to_string());
    }

    if let Some(commentary) = &result.commentary {
        output.push_str("\n\nCommentary:\n");
        output.push_str(commentary);
    }

    output
}

pub fn compare_table(result: &CompareResult) -> String {
    let mut table = Table::new();
    table.load_preset(UTF8_FULL).set_header(vec![
        "Metric",
        &result.left.ticker,
        &result.right.ticker,
    ]);

    table.add_row(vec![
        Cell::new("Price"),
        Cell::new(format!("{:.2}", result.left.quote.price)),
        Cell::new(format!("{:.2}", result.right.quote.price)),
    ]);
    table.add_row(vec![
        Cell::new("Score"),
        Cell::new(format!("{:.1}", result.left.score.total)),
        Cell::new(format!("{:.1}", result.right.score.total)),
    ]);
    table.add_row(vec![
        Cell::new("RSI14"),
        Cell::new(format!("{:.2}", result.left.technical.rsi14)),
        Cell::new(format!("{:.2}", result.right.technical.rsi14)),
    ]);
    table.add_row(vec![
        Cell::new("MACD"),
        Cell::new(format!("{:.3}", result.left.technical.macd)),
        Cell::new(format!("{:.3}", result.right.technical.macd)),
    ]);

    format!("{}\n\nWinner: {}", table, result.winner)
}

pub fn scan_table(rows: &[ScanRow]) -> String {
    let mut table = Table::new();
    table.load_preset(UTF8_FULL).set_header(vec![
        "Ticker",
        "Price",
        "Change %",
        "Score",
        "Sentiment",
    ]);

    for row in rows {
        table.add_row(vec![
            Cell::new(&row.ticker),
            Cell::new(format!("{:.2}", row.price)),
            Cell::new(format!("{:.2}%", row.change_pct)),
            Cell::new(format!("{:.1}", row.total_score)),
            Cell::new(
                row.sentiment
                    .map(|s| format!("{s:.2}"))
                    .unwrap_or_else(|| "n/a".to_string()),
            ),
        ]);
    }

    table.to_string()
}

pub fn backtest_table(result: &BacktestResult) -> String {
    let mut metrics = Table::new();
    metrics
        .load_preset(UTF8_FULL)
        .set_header(vec![
            "Name", "CAGR", "Sharpe", "Sortino", "Max DD", "Win Rate", "Turnover",
        ])
        .add_row(vec![
            Cell::new(&result.name),
            Cell::new(format!("{:.2}%", result.metrics.cagr * 100.0)),
            Cell::new(format!("{:.2}", result.metrics.sharpe)),
            Cell::new(format!("{:.2}", result.metrics.sortino)),
            Cell::new(format!("{:.2}%", result.metrics.max_drawdown * 100.0)),
            Cell::new(format!("{:.2}%", result.metrics.win_rate * 100.0)),
            Cell::new(format!("{:.2}", result.metrics.turnover)),
        ]);

    let mut output = metrics.to_string();

    if !result.leaderboard.is_empty() {
        let mut leaderboard = Table::new();
        leaderboard
            .load_preset(UTF8_FULL)
            .set_header(vec!["Fast", "Slow", "Sharpe", "CAGR", "Max DD"]);

        for run in result.leaderboard.iter().take(10) {
            leaderboard.add_row(vec![
                Cell::new(run.fast),
                Cell::new(run.slow),
                Cell::new(format!("{:.2}", run.metrics.sharpe)),
                Cell::new(format!("{:.2}%", run.metrics.cagr * 100.0)),
                Cell::new(format!("{:.2}%", run.metrics.max_drawdown * 100.0)),
            ]);
        }

        output.push_str("\n\nParameter Sweep Leaderboard\n");
        output.push_str(&leaderboard.to_string());
    }

    output
}

pub fn watchlists_table(watchlists: &[Watchlist]) -> String {
    let mut table = Table::new();
    table
        .load_preset(UTF8_FULL)
        .set_header(vec!["Watchlist", "Tickers"]);

    for watchlist in watchlists {
        table.add_row(vec![
            Cell::new(&watchlist.name),
            Cell::new(if watchlist.tickers.is_empty() {
                "-".to_string()
            } else {
                watchlist.tickers.join(", ")
            }),
        ]);
    }

    table.to_string()
}

pub fn analysis_markdown_report(result: &AnalysisResult) -> String {
    let mut md = String::new();
    md.push_str(&format!("# {} Analysis Report\n\n", result.ticker));
    md.push_str(&format!(
        "- Price: {:.2}\n- Daily Change: {:.2}%\n- Total Score: {:.1}/100\n\n",
        result.quote.price, result.quote.change_pct, result.score.total
    ));

    md.push_str("## Pillar Breakdown\n\n");
    for e in &result.explanations {
        if let Some(score) = e.score {
            md.push_str(&format!("- {}: {:.1} ({})\n", e.pillar, score, e.note));
        } else {
            md.push_str(&format!("- {}: n/a ({})\n", e.pillar, e.note));
        }
    }

    md.push_str("\n## Technical Snapshot\n\n");
    md.push_str(&format!(
        "- RSI14: {:.2}\n- MACD: {:.3}\n- SMA20: {:.2}\n- SMA50: {:.2}\n- SMA200: {:.2}\n- ATR14: {:.2}\n\n",
        result.technical.rsi14,
        result.technical.macd,
        result.technical.sma20,
        result.technical.sma50,
        result.technical.sma200,
        result.technical.atr14,
    ));

    md.push_str("## Recent News\n\n");
    for n in result.news.iter().take(10) {
        md.push_str(&format!(
            "- {} ({}) sentiment {:.2}\n",
            n.title, n.source, n.sentiment
        ));
    }

    if let Some(commentary) = &result.commentary {
        md.push_str("\n## LLM Commentary\n\n");
        md.push_str(commentary);
        md.push('\n');
    }

    md
}
