use chrono::Utc;
use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use crate::credentials::{
    discover_xai_management_credential, discover_xai_subscription_credentials,
};
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{
    BalanceInfo, BudgetInfo, FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind,
};
use crate::time::parse_timestamp_value;

const DEFAULT_XAI_BILLING_URL: &str = "https://cli-chat-proxy.grok.com/v1/billing?format=credits";
const DEFAULT_XAI_MANAGEMENT_BASE: &str = "https://management-api.x.ai";
const GROK_CLIENT_USER_AGENT: &str = "xai-grok-cli";
const GROK_CLIENT_IDENTIFIER: &str = "grok-shell";
const GROK_CLIENT_VERSION: &str = "0.2.103";

#[derive(Debug, Deserialize)]
struct XaiBillingResponse {
    config: Option<XaiBillingConfig>,
}

#[derive(Debug, Deserialize)]
struct XaiBillingConfig {
    #[serde(rename = "creditUsagePercent", default)]
    credit_usage_percent: Option<f64>,
    #[serde(rename = "productUsage", default)]
    product_usage: Vec<XaiProductUsage>,
    #[serde(rename = "currentPeriod")]
    current_period: Option<XaiPeriod>,
    #[serde(rename = "billingPeriodEnd")]
    billing_period_end: Option<Value>,
    used: Option<CentsWrapper>,
    #[serde(rename = "monthlyLimit")]
    monthly_limit: Option<CentsWrapper>,
    #[serde(rename = "onDemandUsed")]
    on_demand_used: Option<CentsWrapper>,
    #[serde(rename = "onDemandCap")]
    on_demand_cap: Option<CentsWrapper>,
    #[serde(rename = "prepaidBalance")]
    prepaid_balance: Option<CentsWrapper>,
    #[serde(rename = "isUnifiedBillingUser", default)]
    is_unified_billing_user: bool,
}

#[derive(Debug, Deserialize)]
struct XaiProductUsage {
    product: String,
    #[serde(rename = "usagePercent", default)]
    usage_percent: f64,
}

#[derive(Debug, Deserialize)]
struct XaiPeriod {
    #[serde(rename = "type", default)]
    kind: String,
    end: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct CentsWrapper {
    #[serde(default)]
    val: f64,
}

/// Fetch xAI / SuperGrok subscription usage, falling back to xAI Management API prepaid balance.
pub async fn fetch(client: &Client, config: &FetchConfig) -> ProviderReport {
    let now = Utc::now();
    let sub_creds = discover_xai_subscription_credentials(config);

    let billing_url = config
        .xai_billing_url_override
        .as_deref()
        .unwrap_or(DEFAULT_XAI_BILLING_URL);

    let mut saw_expired = false;
    let mut last_source: Option<String> = None;
    let mut last_error: Option<String> = None;

    for cred in sub_creds {
        if cred.is_expired(now) {
            saw_expired = true;
            last_source = Some(cred.source);
            continue;
        }

        let resp_res = client
            .get(billing_url)
            .bearer_auth(cred.token.expose())
            .header("Accept", "application/json")
            .header("User-Agent", GROK_CLIENT_USER_AGENT)
            .header("x-grok-client-identifier", GROK_CLIENT_IDENTIFIER)
            .header("x-grok-client-version", GROK_CLIENT_VERSION)
            .send()
            .await;

        match resp_res {
            Ok(resp) => {
                let status = resp.status();
                let body = resp.text().await.unwrap_or_default();
                if status.is_success() {
                    match parse_xai_billing_json(&body, &cred.source) {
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

    // Optional Management API fallback (`XAI_MANAGEMENT_API_KEY` + `XAI_TEAM_ID`).
    if let Some(mgmt) = discover_xai_management_credential(config) {
        match fetch_management_balance(client, config, &mgmt).await {
            Ok(report) => return report,
            Err(err) => {
                last_source = Some(mgmt.source);
                last_error = Some(err);
            }
        }
    }

    if saw_expired {
        ProviderReport::token_expired(
            ProviderId::Xai,
            last_source,
            "xAI OAuth token expired — refresh via `opencode auth login` (xAI), or set XAI_ACCESS_TOKEN or XAI_MANAGEMENT_API_KEY + XAI_TEAM_ID",
        )
    } else if let Some(err) = last_error {
        ProviderReport::error(ProviderId::Xai, last_source, err)
    } else {
        ProviderReport::not_configured(
            ProviderId::Xai,
            "No xAI credentials found (sign in via `opencode auth login` / Grok CLI, or set XAI_ACCESS_TOKEN or XAI_MANAGEMENT_API_KEY + XAI_TEAM_ID)",
        )
    }
}

async fn fetch_management_balance(
    client: &Client,
    config: &FetchConfig,
    mgmt: &crate::credentials::XaiManagementCredential,
) -> Result<ProviderReport, String> {
    let base = config
        .xai_management_base_override
        .as_deref()
        .unwrap_or(DEFAULT_XAI_MANAGEMENT_BASE)
        .trim_end_matches('/');
    let url = format!("{base}/v1/billing/teams/{}/prepaid/balance", mgmt.team_id);

    let resp = client
        .get(&url)
        .bearer_auth(mgmt.api_key.expose())
        .header("Accept", "application/json")
        .send()
        .await
        .map_err(|err| format!("management API request failed: {err}"))?;

    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    if status.is_success() {
        let mut report = parse_xai_management_balance_json(&body, &mgmt.source)?;
        if config.include_raw
            && let Ok(val) = serde_json::from_str(&body)
        {
            report.raw = Some(sanitize_raw_json(val));
        }
        Ok(report)
    } else {
        Err(format!(
            "management API HTTP {}: {}",
            status.as_u16(),
            summarize_error_body(&body)
        ))
    }
}

/// Parse JSON from `GET https://cli-chat-proxy.grok.com/v1/billing?format=credits`.
pub fn parse_xai_billing_json(body: &str, source: &str) -> Result<ProviderReport, String> {
    let parsed: XaiBillingResponse =
        serde_json::from_str(body).map_err(|e| format!("failed to parse xAI billing JSON: {e}"))?;
    let cfg = parsed
        .config
        .ok_or_else(|| "missing `config` object in xAI billing response".to_owned())?;

    let mut report = ProviderReport::ok(ProviderId::Xai, source);
    if cfg.is_unified_billing_user {
        report.plan = Some("SuperGrok".to_owned());
    }

    let (kind, label) = cfg
        .current_period
        .as_ref()
        .map_or((WindowKind::Weekly, "Weekly"), |p| {
            parse_xai_period(&p.kind)
        });

    let resets_at = cfg
        .current_period
        .as_ref()
        .and_then(|p| p.end.as_ref())
        .or(cfg.billing_period_end.as_ref())
        .and_then(parse_timestamp_value);

    // Protobuf omits `creditUsagePercent` when usage is 0% right after a reset.
    let used_pct = cfg.credit_usage_percent.unwrap_or(0.0);
    let mut main_window = UsageWindow::from_used_percent(
        "subscription-period",
        label,
        kind,
        used_pct,
        used_pct >= 100.0,
        resets_at,
    );

    if !cfg.product_usage.is_empty() {
        let breakdown = cfg
            .product_usage
            .iter()
            .filter(|p| p.usage_percent > 0.0)
            .map(|p| format!("{} {:.1}%", p.product, p.usage_percent))
            .collect::<Vec<_>>()
            .join(", ");
        if !breakdown.is_empty() {
            main_window.detail = Some(breakdown);
        }
    }
    report.windows.push(main_window);

    if let Some(limit_cents) = cfg.monthly_limit.map(|w| w.val).filter(|&v| v > 0.0) {
        let used_cents = cfg.used.map_or(0.0, |w| w.val);
        let limit_usd = limit_cents / 100.0;
        let spent_usd = used_cents / 100.0;
        let remaining_usd = (limit_usd - spent_usd).max(0.0);
        let budget_pct = (spent_usd / limit_usd * 100.0).clamp(0.0, 100.0);

        let mut bwin = UsageWindow::from_used_percent(
            "monthly-limit",
            "Monthly limit",
            WindowKind::Monthly,
            budget_pct,
            spent_usd >= limit_usd,
            resets_at,
        );
        bwin.detail = Some(format!("${spent_usd:.2} / ${limit_usd:.2} spent"));
        report.windows.push(bwin);

        report.budgets.push(BudgetInfo {
            id: "monthly-limit".to_owned(),
            label: "Monthly limit".to_owned(),
            spent_usd,
            limit_usd,
            remaining_usd,
            resets_at,
        });
    }

    if let Some(cap_cents) = cfg.on_demand_cap.map(|w| w.val).filter(|&v| v > 0.0) {
        let used_cents = cfg.on_demand_used.map_or(0.0, |w| w.val);
        report.notes.push(format!(
            "On-demand: ${:.2} / ${:.2}",
            used_cents / 100.0,
            cap_cents / 100.0
        ));
    }

    if let Some(bal_cents) = cfg.prepaid_balance.map(|w| w.val).filter(|&v| v > 0.0) {
        let bal_usd = bal_cents / 100.0;
        report.balance = Some(BalanceInfo {
            mode: "prepaid".to_owned(),
            balance_usd: bal_usd,
            available_usd: Some(bal_usd),
            credit_limit_usd: None,
        });
    }

    Ok(report)
}

/// Parse prepaid balance JSON returned by `management-api.x.ai/v1/billing/teams/{id}/prepaid/balance`.
pub fn parse_xai_management_balance_json(
    body: &str,
    source: &str,
) -> Result<ProviderReport, String> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse xAI management balance JSON: {e}"))?;

    // Management API returns `{ "total": { "val": -1234 } }` (cents; sometimes signed) or
    // `{ "prepaidBalance": { "val": ... } }` or `{ "balance": ... }`.
    let balance_usd = extract_cents_field(&val, "total")
        .or_else(|| extract_cents_field(&val, "prepaidBalance"))
        .or_else(|| extract_cents_field(&val, "balance"))
        .ok_or_else(|| {
            "could not locate prepaid balance value in xAI management response".to_owned()
        })?;

    let mut report = ProviderReport::ok(ProviderId::Xai, source);
    report.plan = Some("API Prepaid".to_owned());
    report.balance = Some(BalanceInfo {
        mode: "prepaid".to_owned(),
        balance_usd,
        available_usd: Some(balance_usd),
        credit_limit_usd: None,
    });
    Ok(report)
}

fn extract_cents_field(root: &Value, key: &str) -> Option<f64> {
    let field = root.get(key)?;
    if let Some(obj) = field.as_object() {
        let raw = obj.get("val").and_then(|v| match v {
            Value::Number(n) => n.as_f64(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        })?;
        return Some(raw.abs() / 100.0);
    }
    match field {
        Value::Number(n) => n.as_f64().map(|v| v / 100.0),
        Value::String(s) => s.trim().parse::<f64>().ok().map(|v| v / 100.0),
        _ => None,
    }
}

fn parse_xai_period(raw: &str) -> (WindowKind, &'static str) {
    let upper = raw.to_ascii_uppercase();
    if upper.contains("HOURLY") || upper.contains("HOUR") {
        (WindowKind::Hourly, "Hourly")
    } else if upper.contains("DAILY") || upper.contains("DAY") {
        (WindowKind::Daily, "Daily")
    } else if upper.contains("MONTHLY") || upper.contains("MONTH") {
        (WindowKind::Monthly, "Monthly")
    } else {
        (WindowKind::Weekly, "Weekly")
    }
}
