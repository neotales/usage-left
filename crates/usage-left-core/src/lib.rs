//! Core library for `usage-left`: fetches and normalizes remaining AI subscription quotas,
//! rolling/hourly/weekly/monthly limits, workspace budgets, prepaid balances, and reset times.

pub mod credentials;
pub mod http;
pub mod model;
pub mod providers;
pub mod time;

use futures_util::future::join_all;
use reqwest::Client;

pub use crate::model::{
    BalanceInfo, BudgetInfo, FetchConfig, ParseProviderError, ProviderId, ProviderReport,
    ProviderStatus, UsageWindow, WindowKind,
};

/// Fetch usage for a single provider using a shared HTTP client.
pub async fn fetch_provider(
    client: &Client,
    config: &FetchConfig,
    provider: ProviderId,
) -> ProviderReport {
    match provider {
        ProviderId::OpenCodeGo => providers::opencode_go::fetch(client, config).await,
        ProviderId::OpenCodeConsole => providers::opencode_console::fetch(client, config).await,
        ProviderId::Gemini => providers::gemini::fetch(config).await,
        ProviderId::OpenAi => providers::openai::fetch(client, config).await,
        ProviderId::Xai => providers::xai::fetch(client, config).await,
        ProviderId::Claude => providers::claude::fetch(client, config).await,
        ProviderId::Cursor => providers::cursor::fetch(client, config).await,
        ProviderId::Copilot => providers::copilot::fetch(client, config).await,
        ProviderId::OpenRouter => providers::openrouter::fetch(client, config).await,
        ProviderId::DeepSeek => providers::deepseek::fetch(client, config).await,
    }
}

/// Fetch usage for the requested providers concurrently, preserving the caller's ordering.
pub async fn fetch_all(config: &FetchConfig, providers: &[ProviderId]) -> Vec<ProviderReport> {
    let client = match http::build_client(config.timeout) {
        Ok(c) => c,
        Err(err) => {
            return providers
                .iter()
                .map(|&p| {
                    ProviderReport::error(
                        p,
                        None,
                        format!("failed to initialize HTTP client: {err}"),
                    )
                })
                .collect();
        }
    };

    let futs = providers
        .iter()
        .map(|&provider| fetch_provider(&client, config, provider));
    join_all(futs).await
}
