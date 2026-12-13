use reqwest::Client;
use serde::Deserialize;
use serde_json::Value;

use crate::credentials::{SecretString, env_var, read_opencode_credential};
use crate::http::{sanitize_raw_json, summarize_error_body};
use crate::model::{
    BalanceInfo, BudgetInfo, FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind,
};
use crate::providers::opencode_cli;
use crate::providers::opencode_go::normalize_console_server;
use crate::time::parse_timestamp_value;

const DEFAULT_CONSOLE_BASE: &str = "https://opencode.ai/console";
const MICRO_CENTS_PER_DOLLAR: f64 = 100_000_000.0;

#[derive(Debug, Deserialize)]
struct RawBudgetRule {
    #[serde(rename = "ruleID", alias = "id")]
    rule_id: String,
    #[serde(rename = "limitDollars", alias = "limit")]
    limit_dollars: f64,
    #[serde(rename = "spentDollars", alias = "spent")]
    spent_dollars: f64,
    #[serde(default)]
    coverage: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(rename = "resetsAt")]
    resets_at: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct RawBillingStatus {
    #[serde(rename = "billingMode")]
    billing_mode: Option<String>,
    mode: Option<String>,
    #[serde(rename = "balanceMicroCents")]
    balance_micro_cents: Option<Value>,
    #[serde(rename = "availableMicroCents")]
    available_micro_cents: Option<Value>,
    #[serde(rename = "creditLimitMicroCents")]
    credit_limit_micro_cents: Option<Value>,
}

struct ConsoleCandidate {
    token: SecretString,
    console_base: String,
    org_id: Option<String>,
    org_name: Option<String>,
    source: String,
    expired: bool,
}

/// Fetch OpenCode Console workspace budgets and prepaid/PAYG credit balance.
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

        match fetch_candidate(client, &cand, config.include_raw).await {
            CandidateOutcome::Ok(report) => return *report,
            CandidateOutcome::Unauthorized => {
                saw_expired = true;
                last_source = Some(cand.source);
                last_error = Some("HTTP 401 unauthorized".to_owned());
            }
            CandidateOutcome::Failed(err) => {
                last_source = Some(cand.source);
                last_error = Some(err);
            }
        }
    }

    if !config.skip_opencode_cli_fallback
        && let Ok(limits) = opencode_cli::fetch_usage_limits(config, config.timeout).await
        && !limits.budgets.is_empty()
    {
        let mut report = ProviderReport::ok(ProviderId::OpenCodeConsole, "opencode api");
        report.plan = limits.workspace_name;
        let budgets = limits
            .budgets
            .into_iter()
            .map(|b| {
                let remaining = (b.limit - b.spent).max(0.0);
                BudgetInfo {
                    id: b.id,
                    label: format_budget_label(b.coverage.as_deref(), b.scope.as_deref()),
                    spent_usd: b.spent,
                    limit_usd: b.limit,
                    remaining_usd: remaining,
                    resets_at: b.resets_at.as_ref().and_then(parse_timestamp_value),
                }
            })
            .collect();
        attach_budgets(&mut report, budgets);
        return report;
    }

    if saw_expired {
        return ProviderReport::token_expired(
            ProviderId::OpenCodeConsole,
            last_source,
            "OpenCode Console token expired — sign in via `opencode auth login` or set OPENCODE_CONSOLE_TOKEN",
        );
    }

    if let Some(err) = last_error {
        ProviderReport::error(ProviderId::OpenCodeConsole, last_source, err)
    } else {
        ProviderReport::not_configured(
            ProviderId::OpenCodeConsole,
            "No OpenCode Console credentials found (set OPENCODE_CONSOLE_TOKEN / OPENCODE_API_KEY or sign in with `opencode auth login`)",
        )
    }
}

enum CandidateOutcome {
    Ok(Box<ProviderReport>),
    Unauthorized,
    Failed(String),
}

async fn fetch_candidate(
    client: &Client,
    cand: &ConsoleCandidate,
    include_raw: bool,
) -> CandidateOutcome {
    let base = cand.console_base.trim_end_matches('/');
    let budgets_url = format!("{base}/api/policies/current-budgets");
    let billing_url = format!("{base}/api/billing/status");

    let (budgets_res, billing_res) = tokio::join!(
        fetch_raw(client, &budgets_url, &cand.token, cand.org_id.as_deref()),
        fetch_raw(client, &billing_url, &cand.token, cand.org_id.as_deref()),
    );

    let mut report = ProviderReport::ok(ProviderId::OpenCodeConsole, cand.source.clone());
    report.plan.clone_from(&cand.org_name);

    let mut any_success = false;
    let mut unauthorized = false;
    let mut errors = Vec::new();
    let mut budgets_val: Option<Value> = None;
    let mut billing_val: Option<Value> = None;

    match budgets_res {
        Ok((status, body)) if status.is_success() => match parse_budgets_json(&body) {
            Ok(budgets) => {
                any_success = true;
                budgets_val = serde_json::from_str(&body).ok();
                attach_budgets(&mut report, budgets);
            }
            Err(err) => errors.push(err),
        },
        Ok((status, _)) if status.as_u16() == 401 => unauthorized = true,
        Ok((status, _)) if status.as_u16() == 403 => {}
        Ok((status, body)) => errors.push(format!(
            "budgets HTTP {}: {}",
            status.as_u16(),
            summarize_error_body(&body)
        )),
        Err(err) => errors.push(format!("budgets request failed: {err}")),
    }

    match billing_res {
        Ok((status, body)) if status.is_success() => match parse_billing_status_json(&body) {
            Ok(balance) => {
                any_success = true;
                billing_val = serde_json::from_str(&body).ok();
                report.balance = Some(balance);
            }
            Err(err) => errors.push(err),
        },
        Ok((status, _)) if status.as_u16() == 401 => unauthorized = true,
        Ok((status, _)) if status.as_u16() == 403 => {}
        Ok((status, body)) => errors.push(format!(
            "billing HTTP {}: {}",
            status.as_u16(),
            summarize_error_body(&body)
        )),
        Err(err) => errors.push(format!("billing request failed: {err}")),
    }

    if include_raw && any_success {
        let mut raw_map = serde_json::Map::new();
        raw_map.insert("budgets".to_owned(), budgets_val.unwrap_or(Value::Null));
        raw_map.insert("billing".to_owned(), billing_val.unwrap_or(Value::Null));
        report.raw = Some(sanitize_raw_json(Value::Object(raw_map)));
    }

    if any_success {
        CandidateOutcome::Ok(Box::new(report))
    } else if unauthorized {
        CandidateOutcome::Unauthorized
    } else if !errors.is_empty() {
        CandidateOutcome::Failed(errors.join("; "))
    } else {
        CandidateOutcome::Failed(
            "HTTP 403 forbidden on both console budgets and billing status endpoints".to_owned(),
        )
    }
}

async fn fetch_raw(
    client: &Client,
    url: &str,
    token: &SecretString,
    org_id: Option<&str>,
) -> Result<(reqwest::StatusCode, String), reqwest::Error> {
    let mut req = client
        .get(url)
        .bearer_auth(token.expose())
        .header("Accept", "application/json");
    if let Some(org) = org_id {
        req = req.header("x-org-id", org);
    }
    let resp = req.send().await?;
    let status = resp.status();
    let body = resp.text().await.unwrap_or_default();
    Ok((status, body))
}

fn collect_candidates(
    config: &FetchConfig,
    now: chrono::DateTime<chrono::Utc>,
) -> Vec<ConsoleCandidate> {
    let mut out = Vec::new();
    let env_base = config
        .opencode_console_base_override
        .clone()
        .or_else(|| env_var(config, "OPENCODE_CONSOLE_URL"))
        .map_or_else(
            || DEFAULT_CONSOLE_BASE.to_owned(),
            |s| normalize_console_server(&s),
        );

    if let Some(raw_tok) =
        env_var(config, "OPENCODE_CONSOLE_TOKEN").or_else(|| env_var(config, "OPENCODE_API_KEY"))
        && let Some(token) = SecretString::new(raw_tok)
    {
        let src = if env_var(config, "OPENCODE_CONSOLE_TOKEN").is_some() {
            "env (OPENCODE_CONSOLE_TOKEN)"
        } else {
            "env (OPENCODE_API_KEY)"
        };
        out.push(ConsoleCandidate {
            token,
            console_base: env_base.clone(),
            org_id: env_var(config, "OPENCODE_ORG_ID"),
            org_name: None,
            source: src.to_owned(),
            expired: false,
        });
    }

    if let Some(cred) = read_opencode_credential(config, "opencode") {
        let base = config
            .opencode_console_base_override
            .clone()
            .or_else(|| cred.server.as_deref().map(normalize_console_server))
            .unwrap_or(env_base);
        let expired = cred.is_expired(now);
        out.push(ConsoleCandidate {
            token: cred.token,
            console_base: base,
            org_id: cred.org_id,
            org_name: cred.org_name,
            source: format!("opencode.db (opencode {})", cred.kind),
            expired,
        });
    }

    out
}

/// Parse OpenCode Console `GET /api/policies/current-budgets` JSON array.
pub fn parse_budgets_json(body: &str) -> Result<Vec<BudgetInfo>, String> {
    let rules: Vec<RawBudgetRule> = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse OpenCode Console budgets JSON: {e}"))?;

    Ok(rules
        .into_iter()
        .map(|r| {
            let remaining = (r.limit_dollars - r.spent_dollars).max(0.0);
            BudgetInfo {
                id: r.rule_id,
                label: format_budget_label(r.coverage.as_deref(), r.scope.as_deref()),
                spent_usd: r.spent_dollars,
                limit_usd: r.limit_dollars,
                remaining_usd: remaining,
                resets_at: r.resets_at.as_ref().and_then(parse_timestamp_value),
            }
        })
        .collect())
}

/// Parse OpenCode Console `GET /api/billing/status` JSON payload.
pub fn parse_billing_status_json(body: &str) -> Result<BalanceInfo, String> {
    let raw: RawBillingStatus = serde_json::from_str(body)
        .map_err(|e| format!("failed to parse OpenCode Console billing status JSON: {e}"))?;

    let balance_usd = raw
        .balance_micro_cents
        .as_ref()
        .and_then(parse_micro_cents_to_usd)
        .ok_or_else(|| "missing balanceMicroCents in billing status".to_owned())?;
    let available_usd = raw
        .available_micro_cents
        .as_ref()
        .and_then(parse_micro_cents_to_usd);
    let credit_limit_usd = raw
        .credit_limit_micro_cents
        .as_ref()
        .and_then(parse_micro_cents_to_usd);

    let mode = match (raw.billing_mode.as_deref(), raw.mode.as_deref()) {
        (Some(bm), Some(m)) if !bm.eq_ignore_ascii_case(m) => format!("{bm} ({m})"),
        (Some(bm), _) => bm.to_owned(),
        (None, Some(m)) => m.to_owned(),
        (None, None) => "unknown".to_owned(),
    };

    Ok(BalanceInfo {
        mode,
        balance_usd,
        available_usd,
        credit_limit_usd,
    })
}

fn parse_micro_cents_to_usd(value: &Value) -> Option<f64> {
    let raw: f64 = match value {
        Value::String(s) => s.trim().parse().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    if raw.is_finite() {
        Some(raw / MICRO_CENTS_PER_DOLLAR)
    } else {
        None
    }
}

fn format_budget_label(coverage: Option<&str>, scope: Option<&str>) -> String {
    match (coverage, scope) {
        (Some("all"), _) | (None, Some("combined")) => "Budget".to_owned(),
        (Some(cov), _) if !cov.is_empty() => format!("Budget ({cov})"),
        (None, Some(sc)) if !sc.is_empty() => format!("Budget ({sc})"),
        _ => "Budget".to_owned(),
    }
}

fn attach_budgets(report: &mut ProviderReport, budgets: Vec<BudgetInfo>) {
    for b in budgets {
        if b.limit_usd > 0.0 {
            let used_pct = (b.spent_usd / b.limit_usd * 100.0).clamp(0.0, 100.0);
            let mut window = UsageWindow::from_used_percent(
                b.id.clone(),
                b.label.clone(),
                WindowKind::Budget,
                used_pct,
                b.spent_usd >= b.limit_usd,
                b.resets_at,
            );
            window.detail = Some(format!("${:.2} / ${:.2} spent", b.spent_usd, b.limit_usd));
            report.windows.push(window);
        }
        report.budgets.push(b);
    }
}
