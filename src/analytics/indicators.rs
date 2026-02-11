use crate::{
    error::{FexterError, Result},
    models::{OhlcvBar, TechnicalSet},
};

pub fn sma(values: &[f64], period: usize) -> Option<f64> {
    if period == 0 || values.len() < period {
        return None;
    }
    let slice = &values[values.len() - period..];
    Some(slice.iter().sum::<f64>() / period as f64)
}

pub fn ema(values: &[f64], period: usize) -> Option<f64> {
    if period == 0 || values.len() < period {
        return None;
    }

    let k = 2.0 / (period as f64 + 1.0);
    let mut ema_value = values[..period].iter().sum::<f64>() / period as f64;
    for value in &values[period..] {
        ema_value = *value * k + ema_value * (1.0 - k);
    }
    Some(ema_value)
}

pub fn rsi(values: &[f64], period: usize) -> Option<f64> {
    if period == 0 || values.len() <= period {
        return None;
    }

    let mut gains = 0.0;
    let mut losses = 0.0;

    for i in 1..=period {
        let delta = values[i] - values[i - 1];
        if delta >= 0.0 {
            gains += delta;
        } else {
            losses += -delta;
        }
    }

    let mut avg_gain = gains / period as f64;
    let mut avg_loss = losses / period as f64;

    for i in period + 1..values.len() {
        let delta = values[i] - values[i - 1];
        let gain = if delta > 0.0 { delta } else { 0.0 };
        let loss = if delta < 0.0 { -delta } else { 0.0 };

        avg_gain = (avg_gain * (period as f64 - 1.0) + gain) / period as f64;
        avg_loss = (avg_loss * (period as f64 - 1.0) + loss) / period as f64;
    }

    if avg_loss == 0.0 {
        return Some(100.0);
    }

    let rs = avg_gain / avg_loss;
    Some(100.0 - (100.0 / (1.0 + rs)))
}

pub fn macd(values: &[f64]) -> Option<f64> {
    if values.len() < 35 {
        return None;
    }
    let ema12 = ema(values, 12)?;
    let ema26 = ema(values, 26)?;
    Some(ema12 - ema26)
}

pub fn atr(bars: &[OhlcvBar], period: usize) -> Option<f64> {
    if period == 0 || bars.len() <= period {
        return None;
    }

    let mut true_ranges = Vec::with_capacity(bars.len() - 1);
    for i in 1..bars.len() {
        let current = &bars[i];
        let prev_close = bars[i - 1].close;
        let tr1 = current.high - current.low;
        let tr2 = (current.high - prev_close).abs();
        let tr3 = (current.low - prev_close).abs();
        true_ranges.push(tr1.max(tr2).max(tr3));
    }

    ema(&true_ranges, period)
}

pub fn bollinger_position(values: &[f64], period: usize) -> Option<f64> {
    if period == 0 || values.len() < period {
        return None;
    }

    let slice = &values[values.len() - period..];
    let mean = slice.iter().sum::<f64>() / period as f64;
    let variance = slice.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / period as f64;
    let std_dev = variance.sqrt();

    if std_dev == 0.0 {
        return Some(0.5);
    }

    let upper = mean + 2.0 * std_dev;
    let lower = mean - 2.0 * std_dev;
    let close = *values.last()?;

    Some(((close - lower) / (upper - lower)).clamp(0.0, 1.0))
}

pub fn compute_technical_set(bars: &[OhlcvBar]) -> Result<TechnicalSet> {
    if bars.len() < 200 {
        return Err(FexterError::MissingData(
            "at least 200 bars are required for technical calculations".to_string(),
        ));
    }

    let closes: Vec<f64> = bars.iter().map(|b| b.close).collect();

    Ok(TechnicalSet {
        rsi14: rsi(&closes, 14)
            .ok_or_else(|| FexterError::MissingData("failed to compute RSI14".to_string()))?,
        macd: macd(&closes)
            .ok_or_else(|| FexterError::MissingData("failed to compute MACD".to_string()))?,
        sma20: sma(&closes, 20)
            .ok_or_else(|| FexterError::MissingData("failed to compute SMA20".to_string()))?,
        sma50: sma(&closes, 50)
            .ok_or_else(|| FexterError::MissingData("failed to compute SMA50".to_string()))?,
        sma200: sma(&closes, 200)
            .ok_or_else(|| FexterError::MissingData("failed to compute SMA200".to_string()))?,
        atr14: atr(bars, 14)
            .ok_or_else(|| FexterError::MissingData("failed to compute ATR14".to_string()))?,
        bb_pos: bollinger_position(&closes, 20).ok_or_else(|| {
            FexterError::MissingData("failed to compute Bollinger position".to_string())
        })?,
    })
}

#[cfg(test)]
mod tests {
    use chrono::{Duration, Utc};

    use super::*;

    fn sample_bars(count: usize) -> Vec<OhlcvBar> {
        let start = Utc::now() - Duration::days(count as i64);
        (0..count)
            .map(|i| {
                let close = 100.0 + i as f64 * 0.3 + (i as f64).sin() * 0.5;
                OhlcvBar {
                    timestamp: start + Duration::days(i as i64),
                    open: close - 0.4,
                    high: close + 0.8,
                    low: close - 0.8,
                    close,
                    volume: 1_000_000.0 + i as f64 * 1_000.0,
                }
            })
            .collect()
    }

    #[test]
    fn sma_matches_expected() {
        let values = [1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(sma(&values, 5), Some(3.0));
        assert_eq!(sma(&values, 3), Some(4.0));
    }

    #[test]
    fn computes_technical_set() {
        let bars = sample_bars(260);
        let technical = compute_technical_set(&bars).expect("technical set should compute");

        assert!(technical.sma20 > technical.sma50 - 5.0);
        assert!((0.0..=100.0).contains(&technical.rsi14));
        assert!((0.0..=1.0).contains(&technical.bb_pos));
        assert!(technical.atr14 > 0.0);
    }
}
