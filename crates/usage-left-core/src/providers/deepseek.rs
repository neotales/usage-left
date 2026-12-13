use reqwest::Client;
use serde_json::Value;

use crate::credentials::discover_deepseek_credentials;
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{BalanceInfo, FetchConfig, ProviderId, ProviderReport};

const DEFAULT_DEEPSEEK_BALANCE_URL: &str = "https://api.deepseek.com/user/balance";

/// Fetch DeepSeek API prepaid balance from `/user/balance`.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let creds = discover_deepseek_credentials(config);
    if creds.is_empty() {
        return ProviderReport::not_configured(
            ProviderId::DeepSeek,
            "No DeepSeek API key found (set DEEPSEEK_API_KEY)",
        );
    }
    let url = config
        .deepseek_balance_url_override
        .as_deref()
        .unwrap_or(DEFAULT_DEEPSEEK_BALANCE_URL);
    let mut saw_expired = false;
    let mut last_source: Option<String> = None;
    let mut last_error: Option<String> = None;
    for cred in creds {
        let resp_res = client
            .get(url)
            .bearer_auth(cred.token.expose())
            .header("Accept", "application/json")
            .send()
            .await;
        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    match parse_deepseek_balance_json(&body, &cred.source) {
                        Ok(mut report) => {
                            if config.include_raw
                                && let Ok(val) = serde_json::from_str(&body)
                            {
                                report.raw = Some(sanitize_raw_json(val));
                            }
                            return report;
                        }
                        Err(err) => {
                            last_source = Some(cred.source);
                            last_error = Some(err);
                        }
                    }
                } else if status.as_u16() == 401 {
                    saw_expired = true;
                    last_source = Some(cred.source);
                    last_error = Some(format!(
                        "HTTP 401 unauthorized: {}",
                        summarize_error_body(&body)
                    ));
                } else {
                    last_source = Some(cred.source);
                    last_error = Some(format!(
                        "HTTP {}: {}",
                        status.as_u16(),
                        summarize_error_body(&body)
                    ));
                }
            }
            Err(err) => {
                last_source = Some(cred.source);
                last_error = Some(format!("request failed: {err}"));
            }
        }
    }
    if saw_expired {
        ProviderReport::token_expired(
            ProviderId::DeepSeek,
            last_source,
            last_error.unwrap_or_else(|| "DeepSeek API key rejected".to_owned()),
        )
    } else {
        ProviderReport::error(
            ProviderId::DeepSeek,
            last_source,
            last_error.unwrap_or_else(|| "failed to fetch DeepSeek balance".to_owned()),
        )
    }
}

/// Parse JSON from `GET https://api.deepseek.com/user/balance`.
pub fn parse_deepseek_balance_json(body: &str, source: &str) -> Result<ProviderReport, String> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse DeepSeek balance JSON: {e}"))?;
    let is_available = val
        .get("is_available")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let infos = val
        .get("balance_infos")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if infos.is_empty() {
        return Err("missing `balance_infos` in DeepSeek balance response".to_owned());
    }

    // Pick USD entry if present, else first entry.
    let picked = infos
        .iter()
        .find(|info| {
            info.get("currency")
                .and_then(Value::as_str)
                .is_some_and(|c| c.eq_ignore_ascii_case("USD"))
        })
        .unwrap_or(&infos[0]);
    let currency = picked
        .get("currency")
        .and_then(Value::as_str)
        .unwrap_or("USD")
        .to_owned();
    let total = num_field(picked, "total_balance").unwrap_or(0.0);
    let granted = num_field(picked, "granted_balance").unwrap_or(0.0);
    let topped_up = num_field(picked, "topped_up_balance").unwrap_or(0.0);

    let mut report = ProviderReport::ok(ProviderId::DeepSeek, source);
    report.plan = Some("API Prepaid".to_owned());
    report.balance = Some(BalanceInfo {
        mode: format!("prepaid ({currency})"),
        balance_usd: total,
        available_usd: Some(total),
        credit_limit_usd: None,
    });

    let mut parts: Vec<String> = Vec::new();
    if granted > 0.0 || topped_up > 0.0 {
        parts.push(format!("granted ${granted:.2}, topped-up ${topped_up:.2}"));
    }
    for info in &infos {
        if info.get("currency").and_then(Value::as_str) == Some(currency.as_str()) {
            continue;
        }
        if let (Some(cur), Some(tot)) = (
            info.get("currency").and_then(Value::as_str),
            num_field(info, "total_balance"),
        ) {
            parts.push(format!("{cur} ${tot:.2}"));
        }
    }
    if !parts.is_empty() {
        report.notes.push(parts.join("; "));
    }
    if !is_available {
        report.notes.push("Balance exhausted".to_owned());
    }
    Ok(report)
}

fn num_field(value: &Value, key: &str) -> Option<f64> {
    match value.get(key)? {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}
