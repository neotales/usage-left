use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use crate::credentials::{SecretString, env_var, read_opencode_credential};
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind};
use crate::providers::opencode_cli;
use crate::time::parse_timestamp_value;

const DEFAULT_OPENCODE_ORIGIN: &str = "https://opencode.ai";

#[derive(Debug, Deserialize)]
struct GoUsageResponse {
    usage: GoUsageWindows,
}

#[derive(Debug, Deserialize)]
struct GoUsageWindows {
    rolling: Option<GoWindow>,
    weekly: Option<GoWindow>,
    monthly: Option<GoWindow>,
}

#[derive(Debug, Deserialize)]
struct GoWindow {
    #[serde(default)]
    status: String,
    #[serde(default)]
    percent: f64,
    #[serde(rename = "resetsAt")]
    resets_at: Option<Value>,
}

struct GoCandidate {
    token: SecretString,
    origin: String,
    org_id: Option<String>,
    source: String,
    expired: bool,
}

/// Fetch OpenCode Go quota windows (5h rolling, weekly, monthly) and reset times.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let now = chrono::Utc::now();
    let candidates = collect_candidates(config, now);

    let mut saw_expired = false;
    let mut last_source: Option<String> = None;
    let mut last_error: Option<String> = None;

    for cand in candidates {
        if cand.expired {
            saw_expired = true;
            last_source = Some(cand.source);
            continue;
        }

        let url = format!("{}/zen/go/v1/usage", cand.origin.trim_end_matches('/'));
        let mut req = client
            .get(&url)
            .bearer_auth(cand.token.expose())
            .header("Accept", "application/json");
        if let Some(org_id) = &cand.org_id {
            req = req.header("x-opencode-org-id", org_id);
        }

        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    match parse_go_usage_json(&body, &cand.source) {
                        Ok(mut report) => {
                            if config.include_raw
                                && let Ok(val) = serde_json::from_str(&body)
                            {
                                report.raw = Some(sanitize_raw_json(val));
                            }
                            return report;
                        }
                        Err(err) => {
                            last_source = Some(cand.source);
                            last_error = Some(err);
                        }
                    }
                } else if status.as_u16() == 401 {
                    saw_expired = true;
                    last_source = Some(cand.source);
                    last_error = Some(format!(
                        "HTTP 401 unauthorized: {}",
                        summarize_error_body(&body)
                    ));
                } else if status.as_u16() == 403 {
                    last_source = Some(cand.source);
                    last_error = Some(format!(
                        "HTTP 403 forbidden (no OpenCode Go entitlement on this credential): {}",
                        summarize_error_body(&body)
                    ));
                } else {
                    last_source = Some(cand.source);
                    last_error = Some(format!(
                        "HTTP {}: {}",
                        status.as_u16(),
                        summarize_error_body(&body)
                    ));
                }
            }
            Err(err) => {
                last_source = Some(cand.source);
                last_error = Some(format!("request failed: {err}"));
            }
        }
    }

    // Fallback to local `opencode api GET /api/experimental/usage/limits` which refreshes OAuth.
    if !config.skip_opencode_cli_fallback
        && let Ok(limits) = opencode_cli::fetch_usage_limits(config, config.timeout).await
        && let Some(go) = limits.go
    {
        return build_report_from_cli_go(&go, limits.workspace_name);
    }

    if saw_expired {
        return ProviderReport::token_expired(
            ProviderId::OpenCodeGo,
            last_source,
            last_error.unwrap_or_else(|| {
                "OpenCode Go credential expired — sign in via `opencode auth login` or set OPENCODE_GO_API_KEY".to_owned()
            }),
        );
    }

    if let Some(err) = last_error {
        ProviderReport::error(ProviderId::OpenCodeGo, last_source, err)
    } else {
        ProviderReport::not_configured(
            ProviderId::OpenCodeGo,
            "No OpenCode Go credentials found (set OPENCODE_GO_API_KEY or sign in with `opencode auth login`)",
        )
    }
}

fn collect_candidates(
    config: &FetchConfig,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<GoCandidate> {
    let mut out = Vec::new();
    let default_origin = config
        .opencode_origin_override
        .clone()
        .unwrap_or_else(|| DEFAULT_OPENCODE_ORIGIN.to_owned());

    if let Some(raw_key) = env_var(config, "OPENCODE_GO_API_KEY")
        && let Some(token) = SecretString::new(raw_key)
    {
        out.push(GoCandidate {
            token,
            origin: default_origin.clone(),
            org_id: env_var(config, "OPENCODE_ORG_ID"),
            source: "env (OPENCODE_GO_API_KEY)".to_owned(),
            expired: false,
        });
    }

    // Prefer OpenCode OAuth workspace credential before standalone opencode-go key because
    // workspace OAuth tokens remain refreshed even when legacy static API keys expire.
    if let Some(cred) = read_opencode_credential(config, "opencode") {
        let origin = config
            .opencode_origin_override
            .clone()
            .or_else(|| cred.server.as_deref().and_then(extract_origin))
            .unwrap_or_else(|| default_origin.clone());
        let expired = cred.is_expired(now);
        out.push(GoCandidate {
            token: cred.token,
            origin,
            org_id: cred.org_id,
            source: format!("opencode.db (opencode {})", cred.kind),
            expired,
        });
    }

    if let Some(cred) = read_opencode_credential(config, "opencode-go") {
        let expired = cred.is_expired(now);
        out.push(GoCandidate {
            token: cred.token,
            origin: default_origin,
            org_id: cred.org_id,
            source: format!("opencode.db (opencode-go {})", cred.kind),
            expired,
        });
    }

    out
}

/// Extract `scheme://host[:port]` from a URL string.
pub(crate) fn extract_origin(url: &str) -> Option<String> {
    let normalized = normalize_console_server(url);
    let parsed = reqwest::Url::parse(&normalized).ok()?;
    let host = parsed.host_str()?;
    let origin = match parsed.port() {
        Some(port) => format!("{}://{host}:{port}", parsed.scheme()),
        None => format!("{}://{host}", parsed.scheme()),
    };
    Some(origin)
}

/// Mirror OpenCode's own server normalization (`console.opencode.ai` -> `opencode.ai/console`).
pub(crate) fn normalize_console_server(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if let Some(rest) = trimmed.strip_prefix("https://console.opencode.ai")
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return format!("https://opencode.ai/console{rest}");
    }
    trimmed.to_owned()
}

/// Parse the JSON payload returned by `GET /zen/go/v1/usage`.
pub fn parse_go_usage_json(body: &str, source: &str) -> Result<ProviderReport, String> {
    let parsed: GoUsageResponse = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse OpenCode Go usage JSON: {e}"))?;

    let mut report = ProviderReport::ok(ProviderId::OpenCodeGo, source);
    if let Some(w) = parsed.usage.rolling {
        report.windows.push(UsageWindow::from_used_percent(
            "rolling",
            "5h rolling",
            WindowKind::FiveHour,
            w.percent,
            w.status.eq_ignore_ascii_case("rate-limited"),
            w.resets_at.as_ref().and_then(parse_timestamp_value),
        ));
    }
    if let Some(w) = parsed.usage.weekly {
        report.windows.push(UsageWindow::from_used_percent(
            "weekly",
            "Weekly",
            WindowKind::Weekly,
            w.percent,
            w.status.eq_ignore_ascii_case("rate-limited"),
            w.resets_at.as_ref().and_then(parse_timestamp_value),
        ));
    }
    if let Some(w) = parsed.usage.monthly {
        report.windows.push(UsageWindow::from_used_percent(
            "monthly",
            "Monthly",
            WindowKind::Monthly,
            w.percent,
            w.status.eq_ignore_ascii_case("rate-limited"),
            w.resets_at.as_ref().and_then(parse_timestamp_value),
        ));
    }
    Ok(report)
}

fn build_report_from_cli_go(
    go: &opencode_cli::CliGoUsage,
    workspace_name: Option<String>,
) -> ProviderReport {
    let mut report = ProviderReport::ok(ProviderId::OpenCodeGo, "opencode api");
    report.plan = workspace_name;
    if let Some(w) = &go.rolling {
        report.windows.push(UsageWindow::from_used_percent(
            "rolling",
            "5h rolling",
            WindowKind::FiveHour,
            w.percent,
            w.limited,
            w.resets_at.as_ref().and_then(parse_timestamp_value),
        ));
    }
    if let Some(w) = &go.weekly {
        report.windows.push(UsageWindow::from_used_percent(
            "weekly",
            "Weekly",
            WindowKind::Weekly,
            w.percent,
            w.limited,
            w.resets_at.as_ref().and_then(parse_timestamp_value),
        ));
    }
    if let Some(w) = &go.monthly {
        report.windows.push(UsageWindow::from_used_percent(
            "monthly",
            "Monthly",
            WindowKind::Monthly,
            w.percent,
            w.limited,
            w.resets_at.as_ref().and_then(parse_timestamp_value),
        ));
    }
    report
}

#[allow(dead_code)]
const _DEFAULT_TIMEOUT: Duration = Duration::from_secs(15);
