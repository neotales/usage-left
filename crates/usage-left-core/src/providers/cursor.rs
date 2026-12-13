use chrono::Utc;
use reqwest::Client;
use serde_json::Value;

use crate::credentials::discover_cursor_credentials;
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{BudgetInfo, FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind};
use crate::time::parse_timestamp_value;

const DEFAULT_CURSOR_USAGE_URL: &str =
    "https://api2.cursor.sh/aiserver.v1.DashboardService/GetCurrentPeriodUsage";

/// Fetch Cursor subscription usage via `GetCurrentPeriodUsage`.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let now = Utc::now();
    let creds = discover_cursor_credentials(config);
    if creds.is_empty() {
        return ProviderReport::not_configured(
            ProviderId::Cursor,
            "No Cursor access token found (sign in to Cursor, or set CURSOR_ACCESS_TOKEN)",
        );
    }
    let url = config
        .cursor_usage_url_override
        .as_deref()
        .unwrap_or(DEFAULT_CURSOR_USAGE_URL);
    let mut saw_expired = false;
    let mut last_source: Option<String> = None;
    let mut last_error: Option<String> = None;
    for cred in creds {
        if cred.is_expired(now) {
            saw_expired = true;
            last_source = Some(cred.source);
            continue;
        }
        let resp_res = client
            .post(url)
            .bearer_auth(cred.token.expose())
            .header("Content-Type", "application/json")
            .header("Connect-Protocol-Version", "1")
            .header("Accept", "application/json")
            .body("{}")
            .send()
            .await;
        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    match parse_cursor_usage_json(&body, &cred.source) {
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
            ProviderId::Cursor,
            last_source,
            last_error.unwrap_or_else(|| "Cursor access token expired".to_owned()),
        )
    } else {
        ProviderReport::error(
            ProviderId::Cursor,
            last_source,
            last_error.unwrap_or_else(|| "failed to fetch Cursor usage".to_owned()),
        )
    }
}

/// Parse JSON from `GetCurrentPeriodUsage`.
pub fn parse_cursor_usage_json(body: &str, source: &str) -> Result<ProviderReport, String> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse Cursor usage JSON: {e}"))?;
    let mut report = ProviderReport::ok(ProviderId::Cursor, source);

    let (kind, end) = billing_cycle(&val);

    if let Some(plan) = val.get("planUsage") {
        let total = plan.get("totalPercentUsed").and_then(crate::http::json_f64);
        let auto = plan.get("autoPercentUsed").and_then(crate::http::json_f64);
        let api = plan.get("apiPercentUsed").and_then(crate::http::json_f64);
        let used_pct = total.or(auto);
        if let Some(used_pct) = used_pct {
            let mut window = UsageWindow::from_used_percent(
                "plan-usage",
                kind.short_label(),
                kind,
                used_pct,
                used_pct >= 100.0,
                end,
            );
            let mut details: Vec<String> = Vec::new();
            if let (Some(a), Some(b)) = (auto, api)
                && (a - b).abs() >= 0.5
            {
                details.push(format!("Auto {a:.1}%, API {b:.1}%"));
            }
            if let (Some(spent_cents), Some(limit_cents)) = (
                plan.get("includedSpend").and_then(crate::http::json_f64),
                plan.get("limit").and_then(crate::http::json_f64),
            ) && limit_cents > 0.0
            {
                let spent = spent_cents / 100.0;
                let limit = limit_cents / 100.0;
                details.push(format!("${spent:.2} / ${limit:.2}"));
                report.budgets.push(BudgetInfo {
                    id: "plan-usage".to_owned(),
                    label: "Plan usage".to_owned(),
                    spent_usd: spent,
                    limit_usd: limit,
                    remaining_usd: (limit - spent).max(0.0),
                    resets_at: end,
                });
            }
            if !details.is_empty() {
                window.detail = Some(details.join(", "));
            }
            report.windows.push(window);
        } else if let (Some(spent_cents), Some(limit_cents)) = (
            plan.get("includedSpend").and_then(crate::http::json_f64),
            plan.get("limit").and_then(crate::http::json_f64),
        ) && limit_cents > 0.0
        {
            let spent = spent_cents / 100.0;
            let limit = limit_cents / 100.0;
            let used_pct = (spent / limit * 100.0).clamp(0.0, 100.0);
            let mut window = UsageWindow::from_used_percent(
                "plan-usage",
                kind.short_label(),
                kind,
                used_pct,
                used_pct >= 100.0,
                end,
            );
            window.detail = Some(format!("${spent:.2} / ${limit:.2}"));
            report.windows.push(window);
            report.budgets.push(BudgetInfo {
                id: "plan-usage".to_owned(),
                label: "Plan usage".to_owned(),
                spent_usd: spent,
                limit_usd: limit,
                remaining_usd: (limit - spent).max(0.0),
                resets_at: end,
            });
        }
    }

    if let Some(spend) = val.get("spendLimitUsage")
        && let (Some(used), Some(limit)) = (
            spend.get("used").and_then(crate::http::json_f64),
            spend.get("limit").and_then(crate::http::json_f64),
        )
        && limit > 0.0
    {
        report.notes.push(format!(
            "On-demand: ${:.2} / ${:.2}",
            used / 100.0,
            limit / 100.0
        ));
    }

    Ok(report)
}

fn billing_cycle(val: &Value) -> (WindowKind, Option<chrono::DateTime<Utc>>) {
    let start_val = val
        .get("billingCycleStart")
        .or_else(|| val.get("billingCycle").and_then(|c| c.get("start")));
    let end_val = val
        .get("billingCycleEnd")
        .or_else(|| val.get("billingCycle").and_then(|c| c.get("end")));
    let start = start_val.and_then(parse_timestamp_value);
    let end = end_val.and_then(parse_timestamp_value);
    let kind = match (start, end) {
        (Some(s), Some(e)) if e > s => {
            let secs = u64::try_from((e - s).num_seconds()).unwrap_or(0);
            if secs > 0 {
                WindowKind::from_duration_seconds(secs)
            } else {
                WindowKind::Monthly
            }
        }
        _ => WindowKind::Monthly,
    };
    (kind, end)
}
