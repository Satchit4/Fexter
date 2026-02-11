use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(name = "fexter", version, about = "Bloomberg-style stock analysis CLI")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Debug, Subcommand)]
pub enum Commands {
    Quote {
        ticker: String,
        #[arg(long, default_value = "1mo")]
        range: String,
        #[arg(long, default_value = "1d")]
        interval: String,
        #[arg(long)]
        json: bool,
    },
    Analyze {
        ticker: String,
        #[arg(long)]
        with_llm: bool,
        #[arg(long)]
        json: bool,
    },
    Compare {
        ticker_a: String,
        ticker_b: String,
        #[arg(long)]
        json: bool,
    },
    Scan {
        #[arg(long, default_value = "top500")]
        universe: String,
        #[arg(long, default_value_t = 25)]
        limit: usize,
        #[arg(long, default_value_t = 70.0)]
        min_score: f64,
        #[arg(long)]
        json: bool,
    },
    Backtest {
        #[arg(long, conflicts_with = "universe")]
        ticker: Option<String>,
        #[arg(long)]
        universe: Option<String>,
        #[arg(long)]
        from: Option<String>,
        #[arg(long)]
        to: Option<String>,
        #[arg(long, default_value_t = 5.0)]
        fee_bps: f64,
        #[arg(long, default_value_t = 2.0)]
        slippage_bps: f64,
        #[arg(long)]
        sweep: Option<String>,
        #[arg(long)]
        json: bool,
    },
    Watchlist {
        #[command(subcommand)]
        command: WatchlistCommands,
    },
    Report {
        ticker: String,
        #[arg(long)]
        with_llm: bool,
        #[arg(long, value_enum, default_value_t = ReportFormat::Md)]
        format: ReportFormat,
    },
}

#[derive(Debug, Subcommand)]
pub enum WatchlistCommands {
    Create {
        name: String,
    },
    Add {
        name: String,
        ticker: String,
    },
    Remove {
        name: String,
        ticker: String,
    },
    List {
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Clone, ValueEnum)]
pub enum ReportFormat {
    Md,
    Json,
}
