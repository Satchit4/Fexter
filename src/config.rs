use std::{env, path::PathBuf};

use crate::error::{FexterError, Result};

#[derive(Debug, Clone)]
pub struct Config {
    pub financial_api_key: Option<String>,
    pub financial_base_url: String,
    pub exa_api_key: Option<String>,
    pub exa_base_url: String,
    pub openai_api_key: Option<String>,
    pub openrouter_api_key: Option<String>,
    pub openrouter_base_url: String,
    pub ollama_base_url: Option<String>,
    pub db_path: PathBuf,
    pub cache_ttl_secs: i64,
    pub request_timeout_secs: u64,
    pub max_retries: u32,
    pub min_request_interval_ms: u64,
}

impl Config {
    pub fn load() -> Result<Self> {
        let _ = dotenvy::dotenv();

        let db_path = env::var("FEXTER_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from(".fexter/fexter.db"));

        let financial_api_key = env::var("FINANCIAL_DATASETS_API_KEY")
            .ok()
            .or_else(|| env::var("MASSIVE_API_KEY").ok())
            .or_else(|| env::var("POLYGON_API_KEY").ok())
            .or_else(|| env::var("ALPHAVANTAGE_API_KEY").ok());

        let financial_base_url = env::var("FINANCIAL_DATASETS_BASE_URL")
            .ok()
            .or_else(|| env::var("MASSIVE_BASE_URL").ok())
            .or_else(|| env::var("POLYGON_BASE_URL").ok())
            .or_else(|| env::var("ALPHAVANTAGE_BASE_URL").ok())
            .unwrap_or_else(|| {
                if env::var("MASSIVE_API_KEY").is_ok() || env::var("POLYGON_API_KEY").is_ok() {
                    return "https://api.massive.com".to_string();
                }
                if env::var("ALPHAVANTAGE_API_KEY").is_ok()
                    && env::var("FINANCIAL_DATASETS_API_KEY").is_err()
                {
                    "https://www.alphavantage.co".to_string()
                } else {
                    "https://api.financialdatasets.ai".to_string()
                }
            });

        Ok(Self {
            financial_api_key,
            financial_base_url,
            exa_api_key: env::var("EXASEARCH_API_KEY").ok(),
            exa_base_url: env::var("EXA_BASE_URL")
                .unwrap_or_else(|_| "https://api.exa.ai".to_string()),
            openai_api_key: env::var("OPENAI_API_KEY").ok(),
            openrouter_api_key: env::var("OPENROUTER_API_KEY").ok(),
            openrouter_base_url: env::var("OPENROUTER_BASE_URL")
                .unwrap_or_else(|_| "https://openrouter.ai/api/v1".to_string()),
            ollama_base_url: env::var("OLLAMA_BASE_URL").ok(),
            db_path,
            cache_ttl_secs: env::var("FEXTER_CACHE_TTL_SECS")
                .ok()
                .and_then(|v| v.parse::<i64>().ok())
                .unwrap_or(900),
            request_timeout_secs: env::var("FEXTER_TIMEOUT_SECS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(20),
            max_retries: env::var("FEXTER_MAX_RETRIES")
                .ok()
                .and_then(|v| v.parse::<u32>().ok())
                .unwrap_or(2),
            min_request_interval_ms: env::var("FEXTER_MIN_REQUEST_INTERVAL_MS")
                .ok()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(120),
        })
    }

    pub fn require_financial_api_key(&self) -> Result<&str> {
        self.financial_api_key.as_deref().ok_or_else(|| {
            FexterError::Config(
                "Set FINANCIAL_DATASETS_API_KEY, MASSIVE_API_KEY, POLYGON_API_KEY, or ALPHAVANTAGE_API_KEY for market data commands".to_string(),
            )
        })
    }

    pub fn require_exa_api_key(&self) -> Result<&str> {
        self.exa_api_key.as_deref().ok_or_else(|| {
            FexterError::Config(
                "EXASEARCH_API_KEY is required for analysis/news commands".to_string(),
            )
        })
    }
}
