use chrono::NaiveDate;

use crate::{
    analytics::indicators::sma,
    backtest::strategy_blend_v1::{evaluate_entry, should_exit, EntrySignal, StrategyParams},
    error::{FexterError, Result},
    models::{BacktestMetrics, BacktestResult, BacktestTrade, OhlcvBar, ParameterRun},
};

#[derive(Debug, Clone)]
pub struct BacktestEngine {
    pub fee_bps: f64,
    pub slippage_bps: f64,
}

impl BacktestEngine {
    pub fn new(fee_bps: f64, slippage_bps: f64) -> Self {
        Self {
            fee_bps,
            slippage_bps,
        }
    }

    pub fn parse_sweep(sweep: Option<&str>) -> Result<Vec<(usize, usize)>> {
        let Some(sweep) = sweep else {
            return Ok(vec![(20, 200)]);
        };

        let mut fast_values: Vec<usize> = vec![20];
        let mut slow_values: Vec<usize> = vec![200];

        for token in sweep.split_whitespace() {
            let mut parts = token.split('=');
            let key = parts.next().unwrap_or_default().trim().to_lowercase();
            let value = parts.next().unwrap_or_default();
            if value.is_empty() {
                continue;
            }

            let parsed: Vec<usize> = value
                .split(',')
                .filter_map(|v| v.trim().parse::<usize>().ok())
                .collect();

            if parsed.is_empty() {
                continue;
            }

            match key.as_str() {
                "fast" => fast_values = parsed,
                "slow" => slow_values = parsed,
                _ => {}
            }
        }

        let mut combos = Vec::new();
        for fast in fast_values {
            for slow in &slow_values {
                if fast < *slow {
                    combos.push((fast, *slow));
                }
            }
        }

        if combos.is_empty() {
            return Err(FexterError::Validation(
                "invalid sweep parameters; expected fast < slow".to_string(),
            ));
        }

        Ok(combos)
    }

    pub fn run_ticker(
        &self,
        ticker: &str,
        bars: &[OhlcvBar],
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
        sweep: &[(usize, usize)],
    ) -> Result<BacktestResult> {
        let filtered = filter_bars_by_date(bars, from, to);
        if filtered.len() < 220 {
            return Err(FexterError::MissingData(format!(
                "not enough bars for backtest on {ticker}; need at least 220"
            )));
        }

        let mut leaderboard = Vec::new();
        let mut best: Option<(BacktestMetrics, Vec<(NaiveDate, f64)>, Vec<BacktestTrade>)> = None;

        for (fast, slow) in sweep {
            let params = StrategyParams {
                fast: *fast,
                slow: *slow,
                ..StrategyParams::default()
            };

            let (metrics, equity_curve, trades) =
                self.run_single_params(ticker, &filtered, params)?;
            leaderboard.push(ParameterRun {
                fast: *fast,
                slow: *slow,
                metrics: metrics.clone(),
            });

            match &best {
                Some((best_metrics, _, _)) if best_metrics.sharpe >= metrics.sharpe => {}
                _ => best = Some((metrics, equity_curve, trades)),
            }
        }

        leaderboard.sort_by(|a, b| b.metrics.sharpe.total_cmp(&a.metrics.sharpe));

        let (metrics, equity_curve, trades) = best.ok_or_else(|| {
            FexterError::Validation("no valid parameter runs were produced".to_string())
        })?;

        Ok(BacktestResult {
            name: ticker.to_string(),
            metrics,
            equity_curve,
            trades,
            leaderboard,
        })
    }

    pub fn run_universe(
        &self,
        tickers: &[String],
        bars_by_ticker: &[(String, Vec<OhlcvBar>)],
        from: Option<NaiveDate>,
        to: Option<NaiveDate>,
        sweep: &[(usize, usize)],
    ) -> Result<BacktestResult> {
        let mut results = Vec::new();
        let mut all_trades = Vec::new();

        for ticker in tickers {
            if let Some((_, bars)) = bars_by_ticker.iter().find(|(name, _)| name == ticker) {
                if let Ok(result) = self.run_ticker(ticker, bars, from, to, sweep) {
                    all_trades.extend(result.trades.clone());
                    results.push(result.metrics);
                }
            }
        }

        if results.is_empty() {
            return Err(FexterError::MissingData(
                "no valid ticker results were produced for universe backtest".to_string(),
            ));
        }

        let avg = |f: fn(&BacktestMetrics) -> f64| -> f64 {
            results.iter().map(f).sum::<f64>() / results.len() as f64
        };

        let metrics = BacktestMetrics {
            cagr: avg(|m| m.cagr),
            sharpe: avg(|m| m.sharpe),
            sortino: avg(|m| m.sortino),
            max_drawdown: avg(|m| m.max_drawdown),
            win_rate: avg(|m| m.win_rate),
            turnover: avg(|m| m.turnover),
        };

        Ok(BacktestResult {
            name: "universe_top500".to_string(),
            metrics,
            equity_curve: Vec::new(),
            trades: all_trades,
            leaderboard: Vec::new(),
        })
    }

    fn run_single_params(
        &self,
        ticker: &str,
        bars: &[OhlcvBar],
        params: StrategyParams,
    ) -> Result<(BacktestMetrics, Vec<(NaiveDate, f64)>, Vec<BacktestTrade>)> {
        let mut equity = 1.0;
        let mut equity_curve = Vec::new();
        let mut trades = Vec::new();

        let mut in_position = false;
        let mut entry_price = 0.0;
        let mut entry_date = NaiveDate::MIN;

        let cost = (self.fee_bps + self.slippage_bps) / 10_000.0;

        for i in params.slow..bars.len() {
            let close = bars[i].close;
            let date = bars[i].timestamp.date_naive();
            let closes: Vec<f64> = bars[..=i].iter().map(|b| b.close).collect();
            let slow_sma = sma(&closes, params.slow).unwrap_or(close);

            if !in_position {
                let signal = evaluate_entry(i, bars, params);
                if signal != EntrySignal::None {
                    in_position = true;
                    entry_price = close * (1.0 + cost);
                    entry_date = date;
                }
                equity_curve.push((date, equity));
                continue;
            }

            let marked_equity = equity * (close / entry_price);
            equity_curve.push((date, marked_equity));

            let exit_reason = should_exit(
                entry_price,
                close,
                slow_sma,
                params.stop_loss,
                params.take_profit,
            );
            if let Some(reason) = exit_reason {
                let exit_price = close * (1.0 - cost);
                let pnl_pct = (exit_price - entry_price) / entry_price;
                equity *= 1.0 + pnl_pct;

                trades.push(BacktestTrade {
                    ticker: ticker.to_string(),
                    entry_date,
                    exit_date: date,
                    entry_price,
                    exit_price,
                    pnl_pct,
                    reason: reason.to_string(),
                });

                in_position = false;
                entry_price = 0.0;
            }
        }

        if in_position {
            if let Some(last) = bars.last() {
                let exit_price = last.close * (1.0 - cost);
                let pnl_pct = (exit_price - entry_price) / entry_price;
                trades.push(BacktestTrade {
                    ticker: ticker.to_string(),
                    entry_date,
                    exit_date: last.timestamp.date_naive(),
                    entry_price,
                    exit_price,
                    pnl_pct,
                    reason: "end_of_period".to_string(),
                });
            }
        }

        let metrics = compute_metrics(&equity_curve, &trades)?;
        Ok((metrics, equity_curve, trades))
    }
}

fn filter_bars_by_date(
    bars: &[OhlcvBar],
    from: Option<NaiveDate>,
    to: Option<NaiveDate>,
) -> Vec<OhlcvBar> {
    bars.iter()
        .filter(|bar| {
            let date = bar.timestamp.date_naive();
            let from_ok = from.map(|f| date >= f).unwrap_or(true);
            let to_ok = to.map(|t| date <= t).unwrap_or(true);
            from_ok && to_ok
        })
        .cloned()
        .collect()
}

fn compute_metrics(
    equity_curve: &[(NaiveDate, f64)],
    trades: &[BacktestTrade],
) -> Result<BacktestMetrics> {
    if equity_curve.len() < 2 {
        return Ok(BacktestMetrics {
            cagr: 0.0,
            sharpe: 0.0,
            sortino: 0.0,
            max_drawdown: 0.0,
            win_rate: 0.0,
            turnover: 0.0,
        });
    }

    let start = equity_curve.first().map(|(_, e)| *e).unwrap_or(1.0);
    let end = equity_curve.last().map(|(_, e)| *e).unwrap_or(1.0);

    let trading_days = equity_curve.len() as f64;
    let years = (trading_days / 252.0).max(1.0 / 252.0);
    let cagr = (end / start).powf(1.0 / years) - 1.0;

    let mut returns = Vec::new();
    for i in 1..equity_curve.len() {
        let prev = equity_curve[i - 1].1;
        let curr = equity_curve[i].1;
        if prev.abs() > f64::EPSILON {
            returns.push((curr - prev) / prev);
        }
    }

    let mean = if returns.is_empty() {
        0.0
    } else {
        returns.iter().sum::<f64>() / returns.len() as f64
    };

    let variance = if returns.len() > 1 {
        returns.iter().map(|r| (r - mean).powi(2)).sum::<f64>() / (returns.len() as f64 - 1.0)
    } else {
        0.0
    };

    let std_dev = variance.sqrt();
    let sharpe = if std_dev > 0.0 {
        (mean / std_dev) * 252.0_f64.sqrt()
    } else {
        0.0
    };

    let downside: Vec<f64> = returns.iter().copied().filter(|r| *r < 0.0).collect();
    let downside_dev = if downside.len() > 1 {
        let d_mean = downside.iter().sum::<f64>() / downside.len() as f64;
        (downside.iter().map(|r| (r - d_mean).powi(2)).sum::<f64>() / (downside.len() as f64 - 1.0))
            .sqrt()
    } else {
        0.0
    };
    let sortino = if downside_dev > 0.0 {
        (mean / downside_dev) * 252.0_f64.sqrt()
    } else {
        0.0
    };

    let mut peak = equity_curve[0].1;
    let mut max_drawdown = 0.0;
    for (_, value) in equity_curve {
        if *value > peak {
            peak = *value;
        }
        if peak > 0.0 {
            let dd = (peak - *value) / peak;
            if dd > max_drawdown {
                max_drawdown = dd;
            }
        }
    }

    let win_rate = if trades.is_empty() {
        0.0
    } else {
        trades.iter().filter(|t| t.pnl_pct > 0.0).count() as f64 / trades.len() as f64
    };

    let turnover = trades.len() as f64 / years;

    Ok(BacktestMetrics {
        cagr,
        sharpe,
        sortino,
        max_drawdown,
        win_rate,
        turnover,
    })
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};

    use super::*;

    fn bars() -> Vec<OhlcvBar> {
        let start = Utc::now() - Duration::days(300);
        (0..300)
            .map(|i| {
                let close = 100.0 + i as f64 * 0.4 + (i as f64 / 8.0).sin() * 2.0;
                OhlcvBar {
                    timestamp: start + Duration::days(i as i64),
                    open: close - 0.4,
                    high: close + 0.9,
                    low: close - 0.9,
                    close,
                    volume: 1_000_000.0,
                }
            })
            .collect()
    }

    #[test]
    fn parse_sweep_combinations() {
        let combos =
            BacktestEngine::parse_sweep(Some("fast=10,20 slow=50,100")).expect("valid sweep");
        assert_eq!(combos.len(), 4);
    }

    #[test]
    fn runs_backtest_for_single_ticker() {
        let engine = BacktestEngine::new(5.0, 2.0);
        let result = engine
            .run_ticker("SPY", &bars(), None, None, &[(20, 200)])
            .expect("backtest should run");

        assert!(result.metrics.turnover >= 0.0);
        assert!(!result.leaderboard.is_empty());
    }
}
