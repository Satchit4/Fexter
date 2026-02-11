use crate::{
    analytics::indicators::{macd, rsi, sma},
    models::OhlcvBar,
};

#[derive(Debug, Clone, Copy)]
pub struct StrategyParams {
    pub fast: usize,
    pub slow: usize,
    pub rsi_entry: f64,
    pub stop_loss: f64,
    pub take_profit: f64,
}

impl Default for StrategyParams {
    fn default() -> Self {
        Self {
            fast: 20,
            slow: 200,
            rsi_entry: 35.0,
            stop_loss: 0.08,
            take_profit: 0.20,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntrySignal {
    Trend,
    MeanReversion,
    None,
}

pub fn evaluate_entry(index: usize, bars: &[OhlcvBar], params: StrategyParams) -> EntrySignal {
    if bars.len() <= index || index + 1 < params.slow {
        return EntrySignal::None;
    }

    let closes: Vec<f64> = bars[..=index].iter().map(|b| b.close).collect();
    let close = *closes.last().unwrap_or(&0.0);

    let sma_fast = match sma(&closes, params.fast) {
        Some(v) => v,
        None => return EntrySignal::None,
    };
    let sma_slow = match sma(&closes, params.slow) {
        Some(v) => v,
        None => return EntrySignal::None,
    };
    let macd_value = macd(&closes).unwrap_or(0.0);
    let rsi_value = rsi(&closes, 14).unwrap_or(50.0);

    let trend_ok = close > sma_slow && sma_fast > sma_slow && macd_value > 0.0;
    if trend_ok {
        return EntrySignal::Trend;
    }

    let mean_reversion_ok = close > sma_slow && rsi_value < params.rsi_entry;
    if mean_reversion_ok {
        return EntrySignal::MeanReversion;
    }

    EntrySignal::None
}

pub fn should_exit(
    entry_price: f64,
    current_price: f64,
    sma_slow: f64,
    stop_loss: f64,
    take_profit: f64,
) -> Option<&'static str> {
    if current_price <= entry_price * (1.0 - stop_loss) {
        return Some("stop_loss");
    }
    if current_price >= entry_price * (1.0 + take_profit) {
        return Some("take_profit");
    }
    if current_price < sma_slow {
        return Some("trend_break");
    }

    None
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};

    use super::*;

    fn bars_from_series(series: &[f64]) -> Vec<OhlcvBar> {
        let start = Utc::now() - Duration::days(series.len() as i64);
        series
            .iter()
            .enumerate()
            .map(|(i, close)| OhlcvBar {
                timestamp: start + Duration::days(i as i64),
                open: close - 0.3,
                high: close + 0.5,
                low: close - 0.5,
                close: *close,
                volume: 1_000_000.0,
            })
            .collect()
    }

    #[test]
    fn detects_trend_entry() {
        let mut prices = Vec::new();
        for i in 0..260 {
            prices.push(100.0 + i as f64 * 0.6);
        }

        let bars = bars_from_series(&prices);
        let signal = evaluate_entry(259, &bars, StrategyParams::default());
        assert_eq!(signal, EntrySignal::Trend);
    }

    #[test]
    fn exit_rules_trigger() {
        let exit = should_exit(100.0, 91.0, 95.0, 0.08, 0.20);
        assert_eq!(exit, Some("stop_loss"));

        let exit = should_exit(100.0, 123.0, 95.0, 0.08, 0.20);
        assert_eq!(exit, Some("take_profit"));

        let exit = should_exit(100.0, 97.0, 98.0, 0.08, 0.20);
        assert_eq!(exit, Some("trend_break"));
    }
}
