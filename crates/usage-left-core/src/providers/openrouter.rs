use reqwest::Client;
use serde_json::Value;

use crate::credentials::discover_openrouter_credentials;
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{
    BalanceInfo, BudgetInfo, FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind,
};

const DEFAULT_OPENROUTER_KEY_URL: &str = "https://openrouter.ai/api/v1/key";

/// Fetch OpenRouter key usage and credit limit from `/api/v1/key`.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let creds = discover_openrouter_credentials(config);
    if creds.is_empty() {
        return ProviderReport::not_configured(
            ProviderId::OpenRouter,
            "No OpenRouter API key found (set OPENROUTER_API_KEY)",
        );
    }
    let url = config
        .openrouter_key_url_override
        .as_deref()
        .unwrap_or(DEFAULT_OPENROUTER_KEY_URL);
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
                    match parse_openrouter_key_json(&body, &cred.source) {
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
            ProviderId::OpenRouter,
            last_source,
            last_error.unwrap_or_else(|| "OpenRouter API key rejected".to_owned()),
        )
    } else {
        ProviderReport::error(
            ProviderId::OpenRouter,
            last_source,
            last_error.unwrap_or_else(|| "failed to fetch OpenRouter key info".to_owned()),
        )
    }
}

/// Parse JSON from `GET https://openrouter.ai/api/v1/key`.
pub fn parse_openrouter_key_json(body: &str, source: &str) -> Result<ProviderReport, String> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse OpenRouter key JSON: {e}"))?;
    let data = val
        .get("data")
        .ok_or_else(|| "missing `data` object in OpenRouter key response".to_owned())?;
    let mut report = ProviderReport::ok(ProviderId::OpenRouter, source);

    let label = data
        .get("label")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let is_free = data
        .get("is_free_tier")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let disabled = data
        .get("disabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    report.plan = if is_free {
        Some("Free tier".to_owned())
    } else {
        label.map(ToOwned::to_owned)
    };

    let limit = data
        .get("limit")
        .and_then(crate::http::json_f64)
        .filter(|v| *v > 0.0);
    let limit_remaining = data.get("limit_remaining").and_then(crate::http::json_f64);
    let limit_reset = data
        .get("limit_reset")
        .and_then(Value::as_str)
        .unwrap_or_default();

    if let (Some(lim), Some(rem)) = (limit, limit_remaining) {
        let spent = (lim - rem).max(0.0);
        let used_pct = (spent / lim * 100.0).clamp(0.0, 100.0);
        let (kind, wlabel) = match limit_reset.to_ascii_lowercase().as_str() {
            "daily" => (WindowKind::Daily, "Daily key limit"),
            "weekly" => (WindowKind::Weekly, "Weekly key limit"),
            "monthly" => (WindowKind::Monthly, "Monthly key limit"),
            _ => (WindowKind::Budget, "Key limit"),
        };
        let mut window = UsageWindow::from_used_percent(
            "key-limit",
            wlabel,
            kind,
            used_pct,
            rem <= 0.0 || disabled,
            None,
        );
        window.detail = Some(format!("${spent:.2} / ${lim:.2} spent"));
        report.windows.push(window);
        report.budgets.push(BudgetInfo {
            id: "key-limit".to_owned(),
            label: wlabel.to_owned(),
            spent_usd: spent,
            limit_usd: lim,
            remaining_usd: rem.max(0.0),
            resets_at: None,
        });
    }

    if let Some(rem) = limit_remaining {
        report.balance = Some(BalanceInfo {
            mode: "credit limit".to_owned(),
            balance_usd: rem,
            available_usd: Some(rem),
            credit_limit_usd: limit,
        });
    }

    let daily = data
        .get("usage_daily")
        .and_then(crate::http::json_f64)
        .unwrap_or(0.0);
    let weekly = data
        .get("usage_weekly")
        .and_then(crate::http::json_f64)
        .unwrap_or(0.0);
    let monthly = data
        .get("usage_monthly")
        .and_then(crate::http::json_f64)
        .unwrap_or(0.0);
    if daily > 0.0 || weekly > 0.0 || monthly > 0.0 {
        report.notes.push(format!(
            "Usage: daily ${daily:.2}, weekly ${weekly:.2}, monthly ${monthly:.2}"
        ));
    }
    if disabled {
        report.notes.push("Key disabled".to_owned());
    }

    Ok(report)
}
