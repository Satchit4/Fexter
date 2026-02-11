use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Quote {
    pub ticker: String,
    pub price: f64,
    pub change_pct: f64,
    pub volume: f64,
    pub market_time: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Fundamentals {
    pub ticker: String,
    pub pe: Option<f64>,
    pub pb: Option<f64>,
    pub ev_ebitda: Option<f64>,
    pub rev_growth: Option<f64>,
    pub eps_growth: Option<f64>,
    pub roe: Option<f64>,
    pub debt_to_equity: Option<f64>,
    pub fcf_yield: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OhlcvBar {
    pub timestamp: DateTime<Utc>,
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TechnicalSet {
    pub rsi14: f64,
    pub macd: f64,
    pub sma20: f64,
    pub sma50: f64,
    pub sma200: f64,
    pub atr14: f64,
    pub bb_pos: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewsItem {
    pub source: String,
    pub title: String,
    pub published_at: DateTime<Utc>,
    pub sentiment: f64,
    pub relevance: f64,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub valuation: Option<f64>,
    pub quality: Option<f64>,
    pub momentum: Option<f64>,
    pub risk: Option<f64>,
    pub technical: Option<f64>,
    pub sentiment: Option<f64>,
    pub total: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoreExplanation {
    pub pillar: String,
    pub score: Option<f64>,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AnalysisResult {
    pub ticker: String,
    pub quote: Quote,
    pub fundamentals: Fundamentals,
    pub technical: TechnicalSet,
    pub news: Vec<NewsItem>,
    pub score: ScoreBreakdown,
    pub explanations: Vec<ScoreExplanation>,
    pub commentary: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CompareResult {
    pub left: AnalysisResult,
    pub right: AnalysisResult,
    pub winner: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScanRow {
    pub ticker: String,
    pub price: f64,
    pub change_pct: f64,
    pub total_score: f64,
    pub sentiment: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Watchlist {
    pub name: String,
    pub tickers: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestTrade {
    pub ticker: String,
    pub entry_date: NaiveDate,
    pub exit_date: NaiveDate,
    pub entry_price: f64,
    pub exit_price: f64,
    pub pnl_pct: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestMetrics {
    pub cagr: f64,
    pub sharpe: f64,
    pub sortino: f64,
    pub max_drawdown: f64,
    pub win_rate: f64,
    pub turnover: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParameterRun {
    pub fast: usize,
    pub slow: usize,
    pub metrics: BacktestMetrics,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BacktestResult {
    pub name: String,
    pub metrics: BacktestMetrics,
    pub equity_curve: Vec<(NaiveDate, f64)>,
    pub trades: Vec<BacktestTrade>,
    pub leaderboard: Vec<ParameterRun>,
}
