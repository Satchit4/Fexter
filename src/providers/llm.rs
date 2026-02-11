use async_trait::async_trait;
use reqwest::Client;
use serde_json::{json, Value};

use crate::{
    error::{FexterError, Result},
    models::AnalysisResult,
    providers::NarrativeProvider,
};

pub struct LlmNarrativeClient {
    client: Client,
    openai_api_key: Option<String>,
    openrouter_api_key: Option<String>,
    openrouter_base_url: String,
    openai_model: String,
    openrouter_model: String,
}

impl LlmNarrativeClient {
    pub fn new(
        client: Client,
        openai_api_key: Option<String>,
        openrouter_api_key: Option<String>,
        openrouter_base_url: impl Into<String>,
    ) -> Self {
        Self {
            client,
            openai_api_key,
            openrouter_api_key,
            openrouter_base_url: openrouter_base_url.into().trim_end_matches('/').to_string(),
            openai_model: "gpt-4o-mini".to_string(),
            openrouter_model: "openai/gpt-4o-mini".to_string(),
        }
    }

    fn build_prompt(analysis: &AnalysisResult) -> String {
        format!(
            "You are a concise equity analyst. Summarize the stock in 5-7 sentences using this deterministic input. \
Do not provide investment advice. Mention risk factors and signal conflicts. \
Ticker: {}\nPrice: {:.2}\nDaily Change: {:.2}%\nScore: {:.1}/100\n\
Valuation: {:?}\nQuality: {:?}\nMomentum: {:?}\nRisk: {:?}\nTechnical: {:?}\nSentiment: {:?}\n\
RSI14: {:.2}, MACD: {:.3}, SMA20: {:.2}, SMA50: {:.2}, SMA200: {:.2}\n\
Top headlines:\n{}",
            analysis.ticker,
            analysis.quote.price,
            analysis.quote.change_pct,
            analysis.score.total,
            analysis.score.valuation,
            analysis.score.quality,
            analysis.score.momentum,
            analysis.score.risk,
            analysis.score.technical,
            analysis.score.sentiment,
            analysis.technical.rsi14,
            analysis.technical.macd,
            analysis.technical.sma20,
            analysis.technical.sma50,
            analysis.technical.sma200,
            analysis
                .news
                .iter()
                .take(5)
                .map(|n| format!("- {} ({})", n.title, n.source))
                .collect::<Vec<_>>()
                .join("\n")
        )
    }

    async fn call_openai(&self, prompt: &str, api_key: &str) -> Result<Option<String>> {
        let body = json!({
            "model": self.openai_model,
            "messages": [
                { "role": "system", "content": "You are a financial analysis assistant." },
                { "role": "user", "content": prompt }
            ],
            "temperature": 0.2
        });

        let resp = self
            .client
            .post("https://api.openai.com/v1/chat/completions")
            .bearer_auth(api_key)
            .json(&body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp
                .text()
                .await
                .unwrap_or_else(|_| "<unreadable>".to_string());
            return Err(FexterError::Validation(format!(
                "openai returned {status}: {body}"
            )));
        }

        let json = resp.json::<Value>().await?;
        Ok(json
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string()))
    }

    async fn call_openrouter(&self, prompt: &str, api_key: &str) -> Result<Option<String>> {
        let body = json!({
            "model": self.openrouter_model,
            "messages": [
                { "role": "system", "content": "You are a financial analysis assistant." },
                { "role": "user", "content": prompt }
            ],
            "temperature": 0.2
        });

        let resp = self
            .client
            .post(format!("{}/chat/completions", self.openrouter_base_url))
            .bearer_auth(api_key)
            .header("HTTP-Referer", "https://fexter.local")
            .json(&body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let body = resp
                .text()
                .await
                .unwrap_or_else(|_| "<unreadable>".to_string());
            return Err(FexterError::Validation(format!(
                "openrouter returned {status}: {body}"
            )));
        }

        let json = resp.json::<Value>().await?;
        Ok(json
            .pointer("/choices/0/message/content")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string()))
    }
}

#[async_trait(?Send)]
impl NarrativeProvider for LlmNarrativeClient {
    async fn generate_commentary(&self, analysis: &AnalysisResult) -> Result<Option<String>> {
        let prompt = Self::build_prompt(analysis);

        if let Some(api_key) = &self.openai_api_key {
            match self.call_openai(&prompt, api_key).await {
                Ok(commentary) => return Ok(commentary),
                Err(err) => eprintln!("warning: OpenAI commentary failed: {err}"),
            }
        }

        if let Some(api_key) = &self.openrouter_api_key {
            match self.call_openrouter(&prompt, api_key).await {
                Ok(commentary) => return Ok(commentary),
                Err(err) => eprintln!("warning: OpenRouter commentary failed: {err}"),
            }
        }

        Ok(None)
    }
}
