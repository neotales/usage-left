use chrono::{DateTime, Duration as ChronoDuration, Utc};
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use crate::credentials::discover_openai_credentials;
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{BalanceInfo, FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind};
use crate::time::parse_timestamp_value;

const DEFAULT_OPENAI_USAGE_URL: &str = "https://chatgpt.com/backend-api/wham/usage";

#[derive(Debug, Deserialize)]
struct WhamUsageResponse {
    plan_type: Option<String>,
    rate_limit: Option<WhamRateLimit>,
    code_review_rate_limit: Option<WhamRateLimit>,
    additional_rate_limits: Option<Value>,
    credits: Option<WhamCredits>,
    rate_limit_reset_credits: Option<WhamResetCredits>,
}

#[derive(Debug, Deserialize)]
struct WhamRateLimit {
    #[serde(default = "default_true")]
    allowed: bool,
    #[serde(default)]
    limit_reached: bool,
    primary_window: Option<WhamWindow>,
    secondary_window: Option<WhamWindow>,
}

#[derive(Debug, Deserialize)]
struct WhamWindow {
    used_percent: f64,
    limit_window_seconds: u64,
    reset_after_seconds: Option<i64>,
    reset_at: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct WhamCredits {
    #[serde(default)]
    has_credits: bool,
    #[serde(default)]
    unlimited: bool,
    balance: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct WhamResetCredits {
    #[serde(default)]
    available_count: u64,
    #[serde(default)]
    applicable_available_count: u64,
}

const fn default_true() -> bool {
    true
}

/// Fetch OpenAI / ChatGPT subscription quota windows from `chatgpt.com/backend-api/wham/usage`.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let now = Utc::now();
    let creds = discover_openai_credentials(config);

    if creds.is_empty() {
        return ProviderReport::not_configured(
            ProviderId::OpenAi,
            "No OpenAI subscription token found (sign in via `codex login` or `opencode auth login`, or set OPENAI_CHATGPT_TOKEN)",
        );
    }

    let url = config
        .openai_usage_url_override
        .as_deref()
        .unwrap_or(DEFAULT_OPENAI_USAGE_URL);

    let mut saw_expired = false;
    let mut last_source: Option<String> = None;
    let mut last_error: Option<String> = None;

    for cred in creds {
        if cred.is_expired(now) {
            saw_expired = true;
            last_source = Some(cred.source);
            continue;
        }

        let mut req = client
            .get(url)
            .bearer_auth(cred.token.expose())
            .header("Accept", "application/json");
        if let Some(acct) = &cred.account_id {
            req = req.header("ChatGPT-Account-Id", acct);
        }

        match req.send().await {
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    match parse_wham_usage_json(&body, &cred.source, now) {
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
            ProviderId::OpenAi,
            last_source,
            last_error.unwrap_or_else(|| {
                "OpenAI OAuth token expired — sign in via `codex login` or `opencode auth login`"
                    .to_owned()
            }),
        )
    } else {
        ProviderReport::error(
            ProviderId::OpenAi,
            last_source,
            last_error.unwrap_or_else(|| "failed to fetch OpenAI subscription usage".to_owned()),
        )
    }
}

/// Parse the JSON payload returned by `GET https://chatgpt.com/backend-api/wham/usage`.
pub fn parse_wham_usage_json(
    body: &str,
    source: &str,
    now: DateTime<Utc>,
) -> Result<ProviderReport, String> {
    let parsed: WhamUsageResponse = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse OpenAI wham/usage JSON: {e}"))?;

    let mut report = ProviderReport::ok(ProviderId::OpenAi, source);
    report.plan = parsed.plan_type;

    if let Some(rl) = parsed.rate_limit {
        push_rate_limit_windows(&mut report.windows, None, "primary", &rl, now);
    }

    if let Some(cr) = parsed.code_review_rate_limit {
        push_rate_limit_windows(
            &mut report.windows,
            Some("Code Review"),
            "code-review",
            &cr,
            now,
        );
    }

    if let Some(extra) = parsed.additional_rate_limits {
        parse_additional_rate_limits(&mut report.windows, &extra, now);
    }

    // Sort primary windows from shortest duration (e.g. 5h) to longest (weekly).
    report.windows.sort_by_key(|w| {
        let group_rank = u8::from(w.group.is_some());
        let kind_rank = match w.kind {
            WindowKind::Hourly => 0,
            WindowKind::FiveHour => 1,
            WindowKind::Daily => 2,
            WindowKind::Weekly => 3,
            WindowKind::Monthly => 4,
            WindowKind::Budget => 5,
            WindowKind::Custom(_) => 6,
        };
        (group_rank, kind_rank)
    });

    if let Some(credits) = parsed.credits {
        if credits.unlimited {
            report.notes.push("Unlimited credits".to_owned());
        } else if credits.has_credits
            && let Some(bal) = credits.balance.as_ref().and_then(parse_balance_value)
            && bal > 0.0
        {
            report.balance = Some(BalanceInfo {
                mode: "credits".to_owned(),
                balance_usd: bal,
                available_usd: Some(bal),
                credit_limit_usd: None,
            });
        }
    }

    if let Some(rc) = parsed.rate_limit_reset_credits
        && rc.available_count > 0
    {
        if rc.applicable_available_count > 0 {
            report.notes.push(format!(
                "{} reset credit(s) available ({} applicable now)",
                rc.available_count, rc.applicable_available_count
            ));
        } else {
            report
                .notes
                .push(format!("{} reset credit(s) banked", rc.available_count));
        }
    }

    Ok(report)
}

fn push_rate_limit_windows(
    out: &mut Vec<UsageWindow>,
    group: Option<&str>,
    id_prefix: &str,
    rl: &WhamRateLimit,
    now: DateTime<Utc>,
) {
    let limited = rl.limit_reached || !rl.allowed;
    for (slot, maybe_win) in [
        ("primary", rl.primary_window.as_ref()),
        ("secondary", rl.secondary_window.as_ref()),
    ] {
        let Some(win) = maybe_win else { continue };
        let kind = WindowKind::from_duration_seconds(win.limit_window_seconds);
        let resets_at = win
            .reset_at
            .as_ref()
            .and_then(parse_timestamp_value)
            .or_else(|| {
                win.reset_after_seconds
                    .filter(|&s| s > 0)
                    .map(|s| now + ChronoDuration::seconds(s))
            });
        let label = match group {
            Some(g) => format!("{g} · {}", kind.short_label()),
            None => match kind {
                WindowKind::FiveHour => "5h rolling".to_owned(),
                WindowKind::Hourly => "1h rolling".to_owned(),
                _ => kind.short_label(),
            },
        };
        let mut usage = UsageWindow::from_used_percent(
            format!("{id_prefix}-{slot}"),
            label,
            kind,
            win.used_percent,
            limited || win.used_percent >= 100.0,
            resets_at,
        );
        usage.group = group.map(ToOwned::to_owned);
        out.push(usage);
    }
}

fn parse_additional_rate_limits(out: &mut Vec<UsageWindow>, extra: &Value, now: DateTime<Utc>) {
    match extra {
        Value::Array(items) => {
            for (idx, item) in items.iter().enumerate() {
                let name = item
                    .get("limit_name")
                    .or_else(|| item.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or("Additional");
                let rl_val = item.get("rate_limit").unwrap_or(item);
                if let Ok(rl) = serde_json::from_value::<WhamRateLimit>(rl_val.clone()) {
                    push_rate_limit_windows(out, Some(name), &format!("extra-{idx}"), &rl, now);
                }
            }
        }
        Value::Object(map) => {
            for (name, val) in map {
                let rl_val = val.get("rate_limit").unwrap_or(val);
                if let Ok(rl) = serde_json::from_value::<WhamRateLimit>(rl_val.clone()) {
                    push_rate_limit_windows(out, Some(name), name, &rl, now);
                }
            }
        }
        _ => {}
    }
}

fn parse_balance_value(val: &Value) -> Option<f64> {
    match val {
        Value::String(s) => s.trim().parse().ok(),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}
