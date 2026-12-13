use chrono::Utc;
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use crate::credentials::discover_claude_credentials;
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{BudgetInfo, FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind};
use crate::time::parse_timestamp_value;

const DEFAULT_CLAUDE_USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";

#[derive(Debug, Deserialize)]
struct ClaudeUsageResponse {
    five_hour: Option<ClaudeWindow>,
    seven_day: Option<ClaudeWindow>,
    seven_day_opus: Option<ClaudeWindow>,
    seven_day_sonnet: Option<ClaudeWindow>,
    extra_usage: Option<ClaudeExtraUsage>,
}

#[derive(Debug, Deserialize)]
struct ClaudeWindow {
    utilization: Option<f64>,
    resets_at: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct ClaudeExtraUsage {
    #[serde(default)]
    is_enabled: bool,
    monthly_limit: Option<f64>,
    used_credits: Option<f64>,
    utilization: Option<f64>,
}

/// Fetch Claude subscription usage from `api.anthropic.com/api/oauth/usage`.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let now = Utc::now();
    let creds = discover_claude_credentials(config);
    if creds.is_empty() {
        return ProviderReport::not_configured(
            ProviderId::Claude,
            "No Claude OAuth token found (sign in via Claude Code, or set CLAUDE_CODE_OAUTH_TOKEN)",
        );
    }
    let url = config
        .claude_usage_url_override
        .as_deref()
        .unwrap_or(DEFAULT_CLAUDE_USAGE_URL);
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
            .get(url)
            .bearer_auth(cred.token.expose())
            .header("anthropic-beta", "oauth-2025-04-20")
            .header("User-Agent", "claude-code/2.0")
            .header("Accept", "application/json")
            .send()
            .await;
        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    match parse_claude_usage_json(&body, &cred.source) {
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
            ProviderId::Claude,
            last_source,
            last_error.unwrap_or_else(|| "Claude OAuth token expired".to_owned()),
        )
    } else {
        ProviderReport::error(
            ProviderId::Claude,
            last_source,
            last_error.unwrap_or_else(|| "failed to fetch Claude usage".to_owned()),
        )
    }
}

/// Parse JSON from `GET https://api.anthropic.com/api/oauth/usage`.
pub fn parse_claude_usage_json(body: &str, source: &str) -> Result<ProviderReport, String> {
    let parsed: ClaudeUsageResponse = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse Claude usage JSON: {e}"))?;
    let mut report = ProviderReport::ok(ProviderId::Claude, source);
    push_window(
        &mut report,
        "five-hour",
        "5h rolling",
        WindowKind::FiveHour,
        parsed.five_hour.as_ref(),
    );
    push_window(
        &mut report,
        "seven-day",
        "Weekly",
        WindowKind::Weekly,
        parsed.seven_day.as_ref(),
    );
    push_window(
        &mut report,
        "seven-day-opus",
        "Weekly (Opus)",
        WindowKind::Weekly,
        parsed.seven_day_opus.as_ref(),
    );
    push_window(
        &mut report,
        "seven-day-sonnet",
        "Weekly (Sonnet)",
        WindowKind::Weekly,
        parsed.seven_day_sonnet.as_ref(),
    );

    if let Some(extra) = parsed.extra_usage
        && extra.is_enabled
        && let Some(monthly_limit) = extra.monthly_limit.filter(|v| *v > 0.0)
    {
        // Anthropic reports `monthly_limit` / `used_credits` in cents for large
        // values; smaller values are already in dollars.
        let divisor = if monthly_limit >= 100.0 { 100.0 } else { 1.0 };
        let limit_usd = monthly_limit / divisor;
        let used_usd = extra.used_credits.unwrap_or(0.0) / divisor;
        let used_pct = extra
            .utilization
            .unwrap_or_else(|| used_usd / limit_usd * 100.0)
            .clamp(0.0, 100.0);
        let mut window = UsageWindow::from_used_percent(
            "extra-usage",
            "Extra usage",
            WindowKind::Budget,
            used_pct,
            used_pct >= 100.0 || used_usd >= limit_usd,
            None,
        );
        window.detail = Some(format!("${used_usd:.2} / ${limit_usd:.2} spent"));
        report.windows.push(window);
        report.budgets.push(BudgetInfo {
            id: "extra-usage".to_owned(),
            label: "Extra usage".to_owned(),
            spent_usd: used_usd,
            limit_usd,
            remaining_usd: (limit_usd - used_usd).max(0.0),
            resets_at: None,
        });
    }
    Ok(report)
}

fn push_window(
    report: &mut ProviderReport,
    id: &str,
    label: &str,
    kind: WindowKind,
    window: Option<&ClaudeWindow>,
) {
    let Some(win) = window else { return };
    let Some(used) = win.utilization else { return };
    let resets_at = win.resets_at.as_ref().and_then(parse_timestamp_value);
    report.windows.push(UsageWindow::from_used_percent(
        id,
        label,
        kind,
        used,
        used >= 100.0,
        resets_at,
    ));
}
