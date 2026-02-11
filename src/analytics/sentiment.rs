use crate::models::NewsItem;

const POSITIVE_WORDS: &[&str] = &[
    "beat",
    "beats",
    "growth",
    "surge",
    "strong",
    "upgrade",
    "outperform",
    "record",
    "profit",
    "bullish",
];

const NEGATIVE_WORDS: &[&str] = &[
    "miss",
    "cuts",
    "downgrade",
    "weak",
    "decline",
    "lawsuit",
    "bearish",
    "loss",
    "fraud",
    "probe",
];

pub fn sentiment_from_text(text: &str) -> f64 {
    let lc = text.to_lowercase();
    let positive = POSITIVE_WORDS.iter().filter(|w| lc.contains(**w)).count() as f64;
    let negative = NEGATIVE_WORDS.iter().filter(|w| lc.contains(**w)).count() as f64;

    if positive == 0.0 && negative == 0.0 {
        0.0
    } else {
        ((positive - negative) / (positive + negative)).clamp(-1.0, 1.0)
    }
}

pub fn aggregate_news_sentiment(news: &[NewsItem]) -> Option<f64> {
    if news.is_empty() {
        return None;
    }

    let mut weighted_sum = 0.0;
    let mut total_weight = 0.0;

    for item in news {
        let weight = item.relevance.max(0.1);
        weighted_sum += item.sentiment * weight;
        total_weight += weight;
    }

    if total_weight == 0.0 {
        None
    } else {
        Some((weighted_sum / total_weight).clamp(-1.0, 1.0))
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;
    use crate::models::NewsItem;

    #[test]
    fn sentiment_detects_positive_and_negative() {
        let pos = sentiment_from_text("Company beats revenue estimates with record growth");
        let neg = sentiment_from_text("Company misses estimates and gets downgrade");
        assert!(pos > 0.0);
        assert!(neg < 0.0);
    }

    #[test]
    fn aggregate_sentiment_works() {
        let news = vec![
            NewsItem {
                source: "x".to_string(),
                title: "good".to_string(),
                published_at: Utc::now(),
                sentiment: 0.8,
                relevance: 1.0,
                url: None,
            },
            NewsItem {
                source: "y".to_string(),
                title: "bad".to_string(),
                published_at: Utc::now(),
                sentiment: -0.2,
                relevance: 0.5,
                url: None,
            },
        ];

        let agg = aggregate_news_sentiment(&news).expect("aggregated sentiment should exist");
        assert!(agg > 0.0);
    }
}
