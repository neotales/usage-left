use std::path::PathBuf;

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use reqwest::Client;
use serde_json::Value;
use tokio::process::Command;
use tokio::time::timeout;

use crate::credentials::{CopilotCredential, SecretString, discover_copilot_credentials};
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind};
use crate::time::parse_timestamp_str;

const DEFAULT_COPILOT_USAGE_URL: &str = "https://api.github.com/copilot_internal/user";

/// Fetch GitHub Copilot quota from `copilot_internal/user`.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let mut creds = discover_copilot_credentials(config);
    let mut gh_tried = false;
    if creds.is_empty() && !config.skip_gh_cli_fallback {
        gh_tried = true;
        if let Some(cred) = fetch_gh_token(config).await {
            creds.push(cred);
        }
    }
    if creds.is_empty() {
        return ProviderReport::not_configured(
            ProviderId::Copilot,
            "No GitHub Copilot token found (sign in to VS Code / `gh auth login`, or set GITHUB_COPILOT_TOKEN)",
        );
    }
    let url = config
        .copilot_usage_url_override
        .as_deref()
        .unwrap_or(DEFAULT_COPILOT_USAGE_URL);
    let mut expired_source: Option<String> = None;
    let mut expired_error: Option<String> = None;
    let mut last_source: Option<String> = None;
    let mut last_error: Option<String> = None;
    let mut idx = 0;
    while idx < creds.len() {
        let cred = &creds[idx];
        idx += 1;
        let resp_res = client
            .get(url)
            .bearer_auth(cred.token.expose())
            .header("Editor-Version", "vscode/1.107.0")
            .header("Editor-Plugin-Version", "copilot-chat/0.35.0")
            .header("Copilot-Integration-Id", "vscode-chat")
            .header("Accept", "application/json")
            .send()
            .await;
        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    match parse_copilot_usage_json(&body, &cred.source) {
                        Ok(mut report) => {
                            if config.include_raw
                                && let Ok(val) = serde_json::from_str(&body)
                            {
                                report.raw = Some(sanitize_raw_json(val));
                            }
                            return report;
                        }
                        Err(err) => {
                            last_source = Some(cred.source.clone());
                            last_error = Some(err);
                        }
                    }
                } else if status.as_u16() == 401 {
                    let err = format!("HTTP 401 unauthorized: {}", summarize_error_body(&body));
                    expired_source = Some(cred.source.clone());
                    expired_error = Some(err.clone());
                    last_source = Some(cred.source.clone());
                    last_error = Some(err);
                } else {
                    last_source = Some(cred.source.clone());
                    last_error = Some(format!(
                        "HTTP {}: {}",
                        status.as_u16(),
                        summarize_error_body(&body)
                    ));
                }
            }
            Err(err) => {
                last_source = Some(cred.source.clone());
                last_error = Some(format!("request failed: {err}"));
            }
        }
        // All stored credentials failed (including 401/403): try `gh` once.
        if idx >= creds.len() && !gh_tried && !config.skip_gh_cli_fallback {
            gh_tried = true;
            if let Some(gh_cred) = fetch_gh_token(config).await
                && !creds.iter().any(|c| c.token == gh_cred.token)
            {
                creds.push(gh_cred);
            }
        }
    }
    // TokenExpired only if the last failure was that 401, not a later non-401.
    if expired_error.is_some() && last_error == expired_error {
        ProviderReport::token_expired(
            ProviderId::Copilot,
            expired_source,
            expired_error.unwrap_or_else(|| "GitHub Copilot token expired".to_owned()),
        )
    } else {
        ProviderReport::error(
            ProviderId::Copilot,
            last_source,
            last_error.unwrap_or_else(|| "failed to fetch GitHub Copilot usage".to_owned()),
        )
    }
}

async fn fetch_gh_token(config: &FetchConfig) -> Option<CopilotCredential> {
    let bin = config.gh_bin.clone().unwrap_or_else(|| PathBuf::from("gh"));
    let output = timeout(
        config.timeout,
        Command::new(&bin).args(["auth", "token"]).output(),
    )
    .await
    .ok()?
    .ok()?;
    if !output.status.success() {
        return None;
    }
    let token_str = String::from_utf8_lossy(&output.stdout);
    SecretString::new(token_str.trim()).map(|token| CopilotCredential {
        token,
        source: "gh auth token".to_owned(),
    })
}

/// Parse JSON from `GET https://api.github.com/copilot_internal/user`.
pub fn parse_copilot_usage_json(body: &str, source: &str) -> Result<ProviderReport, String> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse GitHub Copilot usage JSON: {e}"))?;
    let mut report = ProviderReport::ok(ProviderId::Copilot, source);

    let plan = val
        .get("copilot_plan")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty());
    let sku = val
        .get("access_type_sku")
        .and_then(Value::as_str)
        .unwrap_or_default();
    report.plan = match plan {
        Some(p) if sku.to_ascii_lowercase().contains("free") => {
            if p.eq_ignore_ascii_case("free") {
                Some("free".to_owned())
            } else {
                Some(format!("{p} (free)"))
            }
        }
        Some(p) => Some(p.to_owned()),
        None if sku.to_ascii_lowercase().contains("free") => Some("free".to_owned()),
        None => None,
    };

    let resets_at = parse_reset(&val);

    if let Some(snapshots) = val.get("quota_snapshots") {
        for (key, id, label) in [
            ("premium_interactions", "premium", "Premium"),
            ("chat", "chat", "Chat"),
            ("completions", "completions", "Completions"),
        ] {
            let Some(snap) = snapshots.get(key) else {
                continue;
            };
            if !snap.is_object() {
                continue;
            }
            let unlimited = snap
                .get("unlimited")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let has_quota = snap.get("has_quota").and_then(Value::as_bool);
            let entitlement = snap
                .get("entitlement")
                .and_then(crate::http::json_f64)
                .unwrap_or(0.0);
            if has_quota == Some(false) && entitlement == 0.0 && !unlimited {
                continue;
            }
            if unlimited {
                report.notes.push(format!("{label}: unlimited"));
                continue;
            }
            let percent_remaining = snap
                .get("percent_remaining")
                .and_then(crate::http::json_f64)
                .filter(|v| v.is_finite())
                .or_else(|| {
                    let remaining = snap
                        .get("remaining")
                        .and_then(crate::http::json_f64)
                        .filter(|v| v.is_finite())?;
                    (entitlement > 0.0).then_some(remaining / entitlement * 100.0)
                });
            let Some(percent_remaining) = percent_remaining.filter(|v| v.is_finite()) else {
                continue;
            };
            let mut window = UsageWindow::from_remaining_percent(
                id,
                label,
                WindowKind::Monthly,
                percent_remaining,
                percent_remaining <= 0.0,
                resets_at,
            );
            if entitlement > 0.0 {
                let remaining = snap
                    .get("remaining")
                    .and_then(crate::http::json_f64)
                    .unwrap_or(0.0);
                window.detail = Some(format!(
                    "{} / {} left",
                    format_number(remaining),
                    format_number(entitlement)
                ));
            }
            report.windows.push(window);
        }
    }
    Ok(report)
}

fn parse_reset(val: &Value) -> Option<DateTime<Utc>> {
    if let Some(s) = val.get("quota_reset_date_utc").and_then(Value::as_str)
        && let Some(dt) = parse_timestamp_str(s)
    {
        return Some(dt);
    }
    if let Some(s) = val.get("quota_reset_date").and_then(Value::as_str) {
        if let Some(dt) = parse_timestamp_str(s) {
            return Some(dt);
        }
        if let Ok(date) = NaiveDate::parse_from_str(s.trim(), "%Y-%m-%d")
            && let Some(dt) = date.and_hms_opt(0, 0, 0)
        {
            return Some(Utc.from_utc_datetime(&dt));
        }
    }
    None
}

fn format_number(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e15 {
        format!("{v:.0}")
    } else {
        let s = format!("{v:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}
