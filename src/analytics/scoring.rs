use crate::models::{Fundamentals, Quote, ScoreBreakdown, ScoreExplanation, TechnicalSet};

fn clamp_score(value: f64) -> f64 {
    value.clamp(0.0, 100.0)
}

fn normalize(value: f64, min: f64, max: f64) -> f64 {
    if (max - min).abs() < f64::EPSILON {
        return 50.0;
    }
    ((value - min) / (max - min) * 100.0).clamp(0.0, 100.0)
}

fn normalize_inverse(value: f64, min: f64, max: f64) -> f64 {
    100.0 - normalize(value, min, max)
}

pub fn score_analysis(
    quote: &Quote,
    fundamentals: &Fundamentals,
    technical: &TechnicalSet,
    news_sentiment: Option<f64>,
) -> (ScoreBreakdown, Vec<ScoreExplanation>) {
    let valuation = {
        let mut components = Vec::new();
        if let Some(pe) = fundamentals.pe {
            components.push(normalize_inverse(pe, 5.0, 45.0));
        }
        if let Some(pb) = fundamentals.pb {
            components.push(normalize_inverse(pb, 0.5, 12.0));
        }
        if let Some(ev_ebitda) = fundamentals.ev_ebitda {
            components.push(normalize_inverse(ev_ebitda, 4.0, 35.0));
        }
        if let Some(fcf_yield) = fundamentals.fcf_yield {
            components.push(normalize(fcf_yield, -5.0, 15.0));
        }

        if components.is_empty() {
            None
        } else {
            Some(clamp_score(
                components.iter().sum::<f64>() / components.len() as f64,
            ))
        }
    };

    let quality = {
        let mut components = Vec::new();
        if let Some(rev_growth) = fundamentals.rev_growth {
            components.push(normalize(rev_growth, -0.2, 0.4));
        }
        if let Some(eps_growth) = fundamentals.eps_growth {
            components.push(normalize(eps_growth, -0.3, 0.5));
        }
        if let Some(roe) = fundamentals.roe {
            components.push(normalize(roe, 0.0, 0.35));
        }
        if let Some(de) = fundamentals.debt_to_equity {
            components.push(normalize_inverse(de, 0.0, 3.0));
        }

        if components.is_empty() {
            None
        } else {
            Some(clamp_score(
                components.iter().sum::<f64>() / components.len() as f64,
            ))
        }
    };

    let momentum = {
        let trend_ratio = if technical.sma200.abs() > f64::EPSILON {
            technical.sma50 / technical.sma200
        } else {
            1.0
        };

        let m1 = normalize(quote.change_pct, -8.0, 8.0);
        let m2 = normalize(technical.macd, -4.0, 4.0);
        let m3 = normalize(trend_ratio, 0.9, 1.15);
        Some(clamp_score((m1 + m2 + m3) / 3.0))
    };

    let risk = {
        let atr_pct = if quote.price.abs() > f64::EPSILON {
            technical.atr14 / quote.price
        } else {
            0.05
        };
        let volatility_score = normalize_inverse(atr_pct, 0.005, 0.08);
        let rsi_balance = 100.0 - ((technical.rsi14 - 50.0).abs() * 2.0).clamp(0.0, 100.0);
        Some(clamp_score((volatility_score + rsi_balance) / 2.0))
    };

    let technical_pillar = {
        let trend = normalize(technical.sma20 / technical.sma50, 0.92, 1.1);
        let regime = normalize(technical.sma50 / technical.sma200, 0.9, 1.15);
        let band = normalize(technical.bb_pos, 0.0, 1.0);
        Some(clamp_score((trend + regime + band) / 3.0))
    };

    let sentiment = news_sentiment.map(|s| clamp_score((s + 1.0) * 50.0));

    let weighted = vec![
        ("valuation", valuation, 0.20_f64),
        ("quality", quality, 0.20_f64),
        ("momentum", momentum, 0.20_f64),
        ("risk", risk, 0.15_f64),
        ("technical", technical_pillar, 0.15_f64),
        ("sentiment", sentiment, 0.10_f64),
    ];

    let total_weight: f64 = weighted
        .iter()
        .filter_map(|(_, value, weight)| value.map(|_| *weight))
        .sum();

    let total = if total_weight > 0.0 {
        weighted
            .iter()
            .filter_map(|(_, value, weight)| value.map(|v| v * (*weight / total_weight)))
            .sum()
    } else {
        0.0
    };

    let mut explanations = Vec::with_capacity(weighted.len());
    for (pillar, value, weight) in weighted {
        let note = if let Some(v) = value {
            format!(
                "{} score {:.1} normalized under {:.0}% effective weighting",
                pillar,
                v,
                if total_weight > 0.0 {
                    (weight / total_weight * 100.0).round()
                } else {
                    0.0
                }
            )
        } else {
            format!("{} unavailable and excluded from total weighting", pillar)
        };

        explanations.push(ScoreExplanation {
            pillar: pillar.to_string(),
            score: value,
            note,
        });
    }

    (
        ScoreBreakdown {
            valuation,
            quality,
            momentum,
            risk,
            technical: technical_pillar,
            sentiment,
            total: clamp_score(total),
        },
        explanations,
    )
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::models::{Fundamentals, Quote, TechnicalSet};

    fn sample_quote() -> Quote {
        Quote {
            ticker: "AAPL".to_string(),
            price: 190.0,
            change_pct: 1.2,
            volume: 23_000_000.0,
            market_time: Utc::now(),
        }
    }

    fn sample_fundamentals() -> Fundamentals {
        Fundamentals {
            ticker: "AAPL".to_string(),
            pe: Some(25.0),
            pb: Some(8.0),
            ev_ebitda: Some(18.0),
            rev_growth: Some(0.11),
            eps_growth: Some(0.14),
            roe: Some(0.24),
            debt_to_equity: Some(1.2),
            fcf_yield: Some(0.04),
        }
    }

    fn sample_technical() -> TechnicalSet {
        TechnicalSet {
            rsi14: 54.0,
            macd: 0.8,
            sma20: 188.0,
            sma50: 183.0,
            sma200: 171.0,
            atr14: 3.1,
            bb_pos: 0.58,
        }
    }

    #[test]
    fn computes_composite_score() {
        let (score, _) = score_analysis(
            &sample_quote(),
            &sample_fundamentals(),
            &sample_technical(),
            Some(0.35),
        );
        assert!((0.0..=100.0).contains(&score.total));
        assert!(score.total > 40.0);
    }

    #[test]
    fn missing_pillar_reweights_total() {
        let (with_sentiment, _) = score_analysis(
            &sample_quote(),
            &sample_fundamentals(),
            &sample_technical(),
            Some(0.4),
        );
        let (without_sentiment, explanations) = score_analysis(
            &sample_quote(),
            &sample_fundamentals(),
            &sample_technical(),
            None,
        );

        assert!(without_sentiment.sentiment.is_none());
        assert!((0.0..=100.0).contains(&without_sentiment.total));
        assert!(explanations
            .iter()
            .any(|e| e.pillar == "sentiment" && e.score.is_none()));
        assert!(with_sentiment.total > 0.0);
    }
}
