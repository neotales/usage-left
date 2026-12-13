use std::collections::HashMap;
use std::fs;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use rusqlite::Connection;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use usage_left_core::providers::{claude, copilot, cursor, deepseek, openrouter};
use usage_left_core::{FetchConfig, ProviderId, ProviderStatus, WindowKind, fetch_all};

#[test]
fn provider_id_aliases_and_all() {
    assert_eq!(ProviderId::ALL.len(), 10);
    for (slug, alias) in [
        ("claude", "anthropic"),
        ("claude", "claude-code"),
        ("cursor", "cursor-ide"),
        ("copilot", "github-copilot"),
        ("copilot", "gh-copilot"),
        ("openrouter", "open-router"),
        ("openrouter", "or"),
        ("deepseek", "deep-seek"),
    ] {
        assert_eq!(ProviderId::from_str(slug).unwrap().slug(), slug);
        assert_eq!(ProviderId::from_str(alias).unwrap().slug(), slug);
    }
    assert_eq!(ProviderId::Claude.display_name(), "Claude");
    assert_eq!(ProviderId::Cursor.display_name(), "Cursor");
    assert_eq!(ProviderId::Copilot.display_name(), "GitHub Copilot");
    assert_eq!(ProviderId::OpenRouter.display_name(), "OpenRouter");
    assert_eq!(ProviderId::DeepSeek.display_name(), "DeepSeek");
    let err = ProviderId::from_str("nope").unwrap_err();
    assert!(err.to_string().contains("deepseek"));
}

#[test]
fn parses_claude_usage_with_null_model_windows_and_extra_usage() {
    let json = r#"{
        "five_hour": {"utilization": 25.0, "resets_at": "2026-12-13T23:00:00Z"},
        "seven_day": {"utilization": 50.0, "resets_at": "2026-12-20T00:00:00Z"},
        "seven_day_opus": null,
        "seven_day_sonnet": null,
        "extra_usage": {"is_enabled": true, "monthly_limit": 10000, "used_credits": 2500, "utilization": null}
    }"#;
    let report = claude::parse_claude_usage_json(json, "test").unwrap();
    assert_eq!(report.provider, ProviderId::Claude);
    assert_eq!(report.status, ProviderStatus::Ok);
    assert_eq!(report.windows.len(), 3);
    assert_eq!(report.windows[0].label, "5h rolling");
    assert_eq!(report.windows[0].kind, WindowKind::FiveHour);
    assert!((report.windows[0].used_percent - 25.0).abs() < 0.01);
    assert!(report.windows[0].resets_at.is_some());
    assert_eq!(report.windows[1].label, "Weekly");
    assert_eq!(report.windows[2].label, "Extra usage");
    assert_eq!(report.windows[2].kind, WindowKind::Budget);
    assert!((report.windows[2].used_percent - 25.0).abs() < 0.01);
    assert_eq!(report.budgets.len(), 1);
    assert!((report.budgets[0].limit_usd - 100.0).abs() < 0.01);
    assert!((report.budgets[0].spent_usd - 25.0).abs() < 0.01);
    assert!((report.budgets[0].remaining_usd - 75.0).abs() < 0.01);

    let disabled = r#"{
        "five_hour": {"utilization": 0.0, "resets_at": null},
        "extra_usage": {"is_enabled": false, "monthly_limit": 10000, "used_credits": 2500}
    }"#;
    let report2 = claude::parse_claude_usage_json(disabled, "test").unwrap();
    assert_eq!(report2.budgets.len(), 0);
    assert_eq!(report2.windows.len(), 1);
}

#[test]
fn parses_cursor_stringified_ms_billing_cycle() {
    // 1767225600000 = 2026-01-01T00:00:00Z; end is 30 days later (monthly).
    let json = r#"{
        "billingCycleStart": "1767225600000",
        "billingCycleEnd": "1769817600000",
        "planUsage": {
            "totalPercentUsed": 30.0,
            "autoPercentUsed": 10.0,
            "apiPercentUsed": 40.0,
            "includedSpend": 300,
            "limit": 2000
        },
        "spendLimitUsage": {"used": 150, "limit": 5000}
    }"#;
    let report = cursor::parse_cursor_usage_json(json, "test").unwrap();
    assert_eq!(report.provider, ProviderId::Cursor);
    assert_eq!(report.windows.len(), 1);
    assert_eq!(report.windows[0].id, "plan-usage");
    assert_eq!(report.windows[0].kind, WindowKind::Monthly);
    assert!((report.windows[0].used_percent - 30.0).abs() < 0.01);
    assert!(report.windows[0].resets_at.is_some());
    let detail = report.windows[0].detail.as_deref().unwrap();
    assert!(detail.contains("Auto 10.0%, API 40.0%"), "{detail}");
    assert!(detail.contains("$3.00 / $20.00"), "{detail}");
    assert_eq!(report.budgets.len(), 1);
    assert!((report.budgets[0].remaining_usd - 17.0).abs() < 0.01);
    assert!(
        report
            .notes
            .iter()
            .any(|n| n == "On-demand: $1.50 / $50.00"),
        "{:?}",
        report.notes
    );

    // Nested billingCycle object with numeric epochs.
    let nested = r#"{
        "billingCycle": {"start": 1767225600, "end": 1767830400},
        "planUsage": {"autoPercentUsed": 12.5}
    }"#;
    let report2 = cursor::parse_cursor_usage_json(nested, "test").unwrap();
    assert_eq!(report2.windows.len(), 1);
    assert_eq!(report2.windows[0].kind, WindowKind::Weekly);
    assert!((report2.windows[0].used_percent - 12.5).abs() < 0.01);
}

#[test]
fn parses_copilot_free_plan_and_skips_no_quota_snapshot() {
    let json = r#"{
        "copilot_plan": "individual",
        "access_type_sku": "copilot_for_individual_free",
        "quota_reset_date": "2027-01-01",
        "quota_snapshots": {
            "premium_interactions": {
                "entitlement": 300, "remaining": 75, "percent_remaining": 25.0,
                "unlimited": false, "has_quota": true
            },
            "chat": {
                "entitlement": 0, "remaining": 0, "percent_remaining": 0.0,
                "unlimited": false, "has_quota": false
            },
            "completions": {
                "entitlement": 0, "remaining": 0, "percent_remaining": 100.0,
                "unlimited": true, "has_quota": true
            }
        }
    }"#;
    let report = copilot::parse_copilot_usage_json(json, "test").unwrap();
    assert_eq!(report.provider, ProviderId::Copilot);
    assert_eq!(report.plan.as_deref(), Some("individual (free)"));
    assert_eq!(report.windows.len(), 1);
    assert_eq!(report.windows[0].label, "Premium");
    assert_eq!(report.windows[0].kind, WindowKind::Monthly);
    assert!((report.windows[0].remaining_percent - 25.0).abs() < 0.01);
    assert_eq!(report.windows[0].detail.as_deref(), Some("75 / 300 left"));
    assert!(report.windows[0].resets_at.is_some());
    assert!(
        report.notes.iter().any(|n| n == "Completions: unlimited"),
        "{:?}",
        report.notes
    );

    // RFC3339 reset + paid plan.
    let paid = r#"{
        "copilot_plan": "pro",
        "access_type_sku": "copilot_pro",
        "quota_reset_date_utc": "2027-02-01T00:00:00Z",
        "quota_snapshots": {
            "chat": {"entitlement": 100, "remaining": 100, "percent_remaining": 100.0, "unlimited": false, "has_quota": true}
        }
    }"#;
    let report2 = copilot::parse_copilot_usage_json(paid, "test").unwrap();
    assert_eq!(report2.plan.as_deref(), Some("pro"));
    assert_eq!(report2.windows.len(), 1);
    assert_eq!(report2.windows[0].label, "Chat");
}

#[test]
fn parses_openrouter_bounded_and_unbounded_keys() {
    let bounded = r#"{
        "data": {
            "label": "my-key", "is_free_tier": false, "disabled": false,
            "limit": 10.0, "limit_remaining": 2.5, "limit_reset": "monthly",
            "usage": 7.5, "usage_daily": 1.0, "usage_weekly": 3.0, "usage_monthly": 7.5
        }
    }"#;
    let report = openrouter::parse_openrouter_key_json(bounded, "test").unwrap();
    assert_eq!(report.provider, ProviderId::OpenRouter);
    assert_eq!(report.plan.as_deref(), Some("my-key"));
    assert_eq!(report.windows.len(), 1);
    assert_eq!(report.windows[0].kind, WindowKind::Monthly);
    assert!((report.windows[0].used_percent - 75.0).abs() < 0.01);
    assert_eq!(
        report.windows[0].detail.as_deref(),
        Some("$7.50 / $10.00 spent")
    );
    assert_eq!(report.budgets.len(), 1);
    assert!((report.budgets[0].remaining_usd - 2.5).abs() < 0.01);
    let balance = report.balance.as_ref().unwrap();
    assert_eq!(balance.mode, "credit limit");
    assert!((balance.balance_usd - 2.5).abs() < 0.01);
    assert!((balance.credit_limit_usd.unwrap() - 10.0).abs() < 0.01);
    assert!(
        report
            .notes
            .iter()
            .any(|n| n == "Usage: daily $1.00, weekly $3.00, monthly $7.50"),
        "{:?}",
        report.notes
    );

    let unbounded = r#"{
        "data": {
            "label": "", "is_free_tier": true, "disabled": false,
            "limit": null, "limit_remaining": null, "limit_reset": null,
            "usage": 0.0, "usage_daily": 0.0, "usage_weekly": 0.0, "usage_monthly": 0.0
        }
    }"#;
    let report2 = openrouter::parse_openrouter_key_json(unbounded, "test").unwrap();
    assert_eq!(report2.plan.as_deref(), Some("Free tier"));
    assert_eq!(report2.windows.len(), 0);
    assert_eq!(report2.budgets.len(), 0);
    assert!(report2.balance.is_none());
}

#[test]
fn parses_deepseek_multi_currency_and_exhausted() {
    let json = r#"{
        "is_available": true,
        "balance_infos": [
            {"currency": "CNY", "total_balance": "10.00", "granted_balance": "0.00", "topped_up_balance": "10.00"},
            {"currency": "USD", "total_balance": "5.50", "granted_balance": "1.00", "topped_up_balance": "4.50"}
        ]
    }"#;
    let report = deepseek::parse_deepseek_balance_json(json, "test").unwrap();
    assert_eq!(report.provider, ProviderId::DeepSeek);
    assert_eq!(report.plan.as_deref(), Some("API Prepaid"));
    let balance = report.balance.as_ref().unwrap();
    assert_eq!(balance.mode, "prepaid (USD)");
    assert!((balance.balance_usd - 5.5).abs() < 0.01);
    assert!((balance.available_usd.unwrap() - 5.5).abs() < 0.01);
    assert!(balance.credit_limit_usd.is_none());
    let notes = report.notes.join("; ");
    assert!(notes.contains("granted $1.00"), "{notes}");
    assert!(notes.contains("topped-up $4.50"), "{notes}");
    assert!(notes.contains("CNY 10.00"), "{notes}");

    let exhausted = r#"{
        "is_available": false,
        "balance_infos": [
            {"currency": "USD", "total_balance": 0, "granted_balance": 0, "topped_up_balance": 0}
        ]
    }"#;
    let report2 = deepseek::parse_deepseek_balance_json(exhausted, "test").unwrap();
    assert!(
        report2.notes.iter().any(|n| n == "Balance exhausted"),
        "{:?}",
        report2.notes
    );
    assert!((report2.balance.as_ref().unwrap().balance_usd).abs() < 0.01);
}

#[derive(Clone)]
struct MockResponse {
    status: u16,
    body: String,
}

async fn spawn_mock_http(
    routes: HashMap<String, MockResponse>,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let routes = Arc::new(routes);
    let handle = tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                break;
            };
            let routes = Arc::clone(&routes);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    return;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                let path = req
                    .lines()
                    .next()
                    .and_then(|line| line.split_whitespace().nth(1))
                    .unwrap_or("/");
                let resp = routes.get(path).cloned().unwrap_or(MockResponse {
                    status: 404,
                    body: r#"{"error":"not found"}"#.to_owned(),
                });
                let reason = match resp.status {
                    200 => "OK",
                    401 => "Unauthorized",
                    _ => "Error",
                };
                let raw = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp.status,
                    reason,
                    resp.body.len(),
                    resp.body
                );
                let _ = stream.write_all(raw.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), handle)
}

fn create_test_opencode_db(dir: &TempDir, rows: &[(&str, &str)]) -> std::path::PathBuf {
    let db_path = dir.path().join("opencode.db");
    let conn = Connection::open(&db_path).unwrap();
    conn.execute_batch(
        "CREATE TABLE credential (
            id TEXT PRIMARY KEY,
            integration_id TEXT,
            label TEXT NOT NULL,
            value TEXT NOT NULL,
            connector_id TEXT,
            method_id TEXT,
            active INTEGER,
            time_created INTEGER NOT NULL,
            time_updated INTEGER NOT NULL
        );",
    )
    .unwrap();
    for (idx, (integration_id, value)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO credential (id, integration_id, label, value, active, time_created, time_updated)
             VALUES (?1, ?2, ?3, ?4, 1, 1000, 2000)",
            rusqlite::params![format!("cred_{idx}"), integration_id, integration_id, value],
        )
        .unwrap();
    }
    db_path
}

const SENSITIVE_MARKERS: [&str; 5] = [
    "secret@example.com",
    "acct_secret_1",
    "some-secret-login",
    "UA-secret-123",
    "tok_should_be_stripped",
];

fn assert_raw_is_sanitized(report: &usage_left_core::ProviderReport) {
    let raw = report
        .raw
        .as_ref()
        .expect("raw sanitized JSON present when include_raw");
    let serialized = raw.to_string();
    for marker in SENSITIVE_MARKERS {
        assert!(
            !serialized.contains(marker),
            "raw output leaked {marker}: {serialized}"
        );
    }
    for key in [
        "email",
        "account_id",
        "login",
        "analytics_tracking_id",
        "access_token",
    ] {
        assert!(
            !serialized.contains(key),
            "raw output retained sensitive key {key}: {serialized}"
        );
    }
}

fn new_provider_routes(sensitive: &str) -> HashMap<String, MockResponse> {
    HashMap::from([
        (
            "/api/oauth/usage".to_owned(),
            MockResponse {
                status: 200,
                body: format!(
                    r#"{{"five_hour":{{"utilization":10.0,"resets_at":"2026-12-20T00:00:00Z"}},"seven_day":{{"utilization":20.0,"resets_at":"2026-12-27T00:00:00Z"}},{sensitive}}}"#
                ),
            },
        ),
        (
            "/GetCurrentPeriodUsage".to_owned(),
            MockResponse {
                status: 200,
                body: format!(
                    r#"{{"billingCycleStart":"1767225600000","billingCycleEnd":"1769817600000","planUsage":{{"totalPercentUsed":15.0}},{sensitive}}}"#
                ),
            },
        ),
        (
            "/copilot_internal/user".to_owned(),
            MockResponse {
                status: 200,
                body: format!(
                    r#"{{"copilot_plan":"pro","access_type_sku":"copilot_pro","quota_reset_date_utc":"2027-01-01T00:00:00Z","quota_snapshots":{{"premium_interactions":{{"entitlement":100,"remaining":80,"percent_remaining":80.0,"unlimited":false,"has_quota":true}}}},{sensitive}}}"#
                ),
            },
        ),
        (
            "/api/v1/key".to_owned(),
            MockResponse {
                status: 200,
                body: format!(
                    r#"{{"data":{{"label":"test-key","is_free_tier":false,"disabled":false,"limit":20.0,"limit_remaining":15.0,"limit_reset":"monthly","usage_daily":1.0,"usage_weekly":2.0,"usage_monthly":5.0}},{sensitive}}}"#
                ),
            },
        ),
        (
            "/user/balance".to_owned(),
            MockResponse {
                status: 200,
                body: format!(
                    r#"{{"is_available":true,"balance_infos":[{{"currency":"USD","total_balance":"7.25","granted_balance":"2.00","topped_up_balance":"5.25"}}],{sensitive}}}"#
                ),
            },
        ),
    ])
}

fn write_new_provider_creds(
    dir: &TempDir,
) -> (
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
    std::path::PathBuf,
) {
    let future_ms = (Utc::now() + chrono::Duration::days(7)).timestamp_millis();
    let claude_creds = dir.path().join("claude_credentials.json");
    fs::write(
        &claude_creds,
        format!(
            r#"{{"claudeAiOauth":{{"accessToken":"tok_claude_test","expiresAt":{future_ms}}}}}"#
        ),
    )
    .unwrap();
    let cursor_auth = dir.path().join("cursor_auth.json");
    fs::write(&cursor_auth, r#"{"accessToken":"tok_cursor_test"}"#).unwrap();
    let copilot_hosts = dir.path().join("hosts.json");
    fs::write(
        &copilot_hosts,
        r#"{"github.com":{"oauth_token":"tok_copilot_test"}}"#,
    )
    .unwrap();
    let db_path = create_test_opencode_db(
        dir,
        &[
            (
                "openrouter",
                r#"{"type":"key","key":"tok_openrouter_test"}"#,
            ),
            ("deepseek", r#"{"type":"key","key":"tok_deepseek_test"}"#),
        ],
    );

    (claude_creds, cursor_auth, copilot_hosts, db_path)
}

#[tokio::test]
async fn end_to_end_new_providers_mock_http_and_file_discovery() {
    let sensitive = r#""email":"secret@example.com","account_id":"acct_secret_1","login":"some-secret-login","analytics_tracking_id":"UA-secret-123","access_token":"tok_should_be_stripped""#;
    let (base_url, server_handle) = spawn_mock_http(new_provider_routes(sensitive)).await;
    let dir = TempDir::new().unwrap();
    let (claude_creds, cursor_auth, copilot_hosts, db_path) = write_new_provider_creds(&dir);

    let mut config = FetchConfig::default();
    config.timeout = Duration::from_secs(5);
    config.opencode_db_path = Some(db_path);
    config.claude_credentials_path = Some(claude_creds);
    config.cursor_auth_path = Some(cursor_auth);
    config.copilot_hosts_path = Some(copilot_hosts);
    config.gh_bin = Some(dir.path().join("missing_gh_bin"));
    config.claude_usage_url_override = Some(format!("{base_url}/api/oauth/usage"));
    config.cursor_usage_url_override = Some(format!("{base_url}/GetCurrentPeriodUsage"));
    config.copilot_usage_url_override = Some(format!("{base_url}/copilot_internal/user"));
    config.openrouter_key_url_override = Some(format!("{base_url}/api/v1/key"));
    config.deepseek_balance_url_override = Some(format!("{base_url}/user/balance"));
    config.skip_env = true;
    config.skip_gh_cli_fallback = true;
    config.skip_opencode_cli_fallback = true;
    config.include_raw = true;

    let providers = [
        ProviderId::Claude,
        ProviderId::Cursor,
        ProviderId::Copilot,
        ProviderId::OpenRouter,
        ProviderId::DeepSeek,
    ];
    let reports = fetch_all(&config, &providers).await;
    server_handle.abort();

    assert_eq!(reports.len(), 5);

    assert_eq!(reports[0].provider, ProviderId::Claude);
    assert_eq!(reports[0].status, ProviderStatus::Ok);
    assert_eq!(reports[0].windows.len(), 2);
    assert_raw_is_sanitized(&reports[0]);

    assert_eq!(reports[1].provider, ProviderId::Cursor);
    assert_eq!(reports[1].status, ProviderStatus::Ok);
    assert_eq!(reports[1].windows.len(), 1);
    assert_raw_is_sanitized(&reports[1]);

    assert_eq!(reports[2].provider, ProviderId::Copilot);
    assert_eq!(reports[2].status, ProviderStatus::Ok);
    assert_eq!(reports[2].plan.as_deref(), Some("pro"));
    assert_eq!(reports[2].windows.len(), 1);
    assert_raw_is_sanitized(&reports[2]);

    assert_eq!(reports[3].provider, ProviderId::OpenRouter);
    assert_eq!(reports[3].status, ProviderStatus::Ok);
    assert_eq!(reports[3].windows.len(), 1);
    assert_raw_is_sanitized(&reports[3]);

    assert_eq!(reports[4].provider, ProviderId::DeepSeek);
    assert_eq!(reports[4].status, ProviderStatus::Ok);
    assert!((reports[4].balance.as_ref().unwrap().balance_usd - 7.25).abs() < 0.01);
    assert_raw_is_sanitized(&reports[4]);
}

#[test]
fn json_f64_rejects_non_finite_strings_and_numbers() {
    use serde_json::json;
    use usage_left_core::http::json_f64;

    assert_eq!(json_f64(&json!(42.5)), Some(42.5));
    assert_eq!(json_f64(&json!(" 12.5 ")), Some(12.5));
    for bad in ["NaN", "nan", "inf", "-inf", "infinity", "not-a-number"] {
        assert_eq!(json_f64(&json!(bad)), None, "{bad}");
    }
    assert_eq!(json_f64(&json!(true)), None);
    assert_eq!(json_f64(&json!(null)), None);
}

#[test]
fn usage_window_guards_non_finite_percents() {
    use usage_left_core::UsageWindow;

    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let used = UsageWindow::from_used_percent("w", "W", WindowKind::Monthly, bad, false, None);
        assert_eq!(used.used_percent, 0.0, "{bad}");
        assert_eq!(used.remaining_percent, 100.0, "{bad}");
        assert!(used.used_percent.is_finite() && used.remaining_percent.is_finite());

        let remaining =
            UsageWindow::from_remaining_percent("w", "W", WindowKind::Monthly, bad, false, None);
        assert_eq!(remaining.remaining_percent, 0.0, "{bad}");
        assert_eq!(remaining.used_percent, 100.0, "{bad}");
        assert!(remaining.remaining_percent.is_finite() && remaining.used_percent.is_finite());
    }
}

#[test]
fn copilot_null_and_empty_snapshots_are_skipped() {
    let json = r#"{
        "copilot_plan": "pro",
        "quota_snapshots": {
            "premium_interactions": null,
            "chat": {},
            "completions": {"entitlement": 200, "remaining": 50, "unlimited": false}
        }
    }"#;
    let report = copilot::parse_copilot_usage_json(json, "test").unwrap();
    assert_eq!(report.status, ProviderStatus::Ok);
    assert_eq!(report.windows.len(), 1, "{:?}", report.windows);
    assert_eq!(report.windows[0].id, "completions");
    assert!((report.windows[0].remaining_percent - 25.0).abs() < 0.01);
}

#[test]
fn claude_discovery_ignores_non_oauth_opencode_rows() {
    use usage_left_core::credentials::discover_claude_credentials;

    // type:"key" (API key) rows must never be sent to /api/oauth/usage.
    let key_dir = TempDir::new().unwrap();
    let key_db = create_test_opencode_db(
        &key_dir,
        &[("anthropic", r#"{"type":"key","key":"tok_api_key_test"}"#)],
    );
    let mut config = FetchConfig::default();
    config.skip_env = true;
    config.opencode_db_path = Some(key_db);
    config.claude_credentials_path = Some(key_dir.path().join("missing.json"));
    config.skip_opencode_cli_fallback = true;
    assert!(discover_claude_credentials(&config).is_empty());

    // type:"oauth" rows are still discovered.
    let oauth_dir = TempDir::new().unwrap();
    let oauth_db = create_test_opencode_db(
        &oauth_dir,
        &[("anthropic", r#"{"type":"oauth","access":"tok_oauth_test"}"#)],
    );
    let mut config2 = FetchConfig::default();
    config2.skip_env = true;
    config2.opencode_db_path = Some(oauth_db);
    config2.claude_credentials_path = Some(oauth_dir.path().join("missing.json"));
    config2.skip_opencode_cli_fallback = true;
    assert_eq!(discover_claude_credentials(&config2).len(), 1);
}

#[test]
fn sanitize_raw_json_drops_extended_sensitive_keys() {
    use serde_json::json;
    use usage_left_core::http::sanitize_raw_json;

    let raw = json!({
        "organization_id": "org_secret",
        "workspace_id": "ws_secret",
        "team_id": "team_secret",
        "customer_id": "cust_secret",
        "private_key": "pk_secret",
        "authorization": "Bearer secret",
        "session_id": "sess_secret",
        "credential": "cred_secret",
        "keystone": "keep-me",
        "monkey": "keep-me-too",
        "nested": {"signing_key": "sk_secret", "visible": 1}
    });
    let clean = sanitize_raw_json(raw);
    let text = clean.to_string();
    for marker in [
        "org_secret",
        "ws_secret",
        "team_secret",
        "cust_secret",
        "pk_secret",
        "Bearer secret",
        "sess_secret",
        "cred_secret",
        "sk_secret",
    ] {
        assert!(!text.contains(marker), "leaked {marker}: {text}");
    }
    assert_eq!(clean["keystone"], "keep-me");
    assert_eq!(clean["monkey"], "keep-me-too");
    assert_eq!(clean["nested"]["visible"], 1);
}

#[test]
fn deepseek_non_usd_and_empty_unavailable() {
    let json = r#"{
        "is_available": true,
        "balance_infos": [
            {"currency": "CNY", "total_balance": "10.00", "granted_balance": "2.00", "topped_up_balance": "8.00"}
        ]
    }"#;
    let report = deepseek::parse_deepseek_balance_json(json, "test").unwrap();
    let notes = report.notes.join(" ");
    assert!(notes.contains("CNY 2.00"), "{notes}");
    assert!(!notes.contains("CNY $"), "{notes}");

    let empty = r#"{"is_available": false, "balance_infos": []}"#;
    let report2 = deepseek::parse_deepseek_balance_json(empty, "test").unwrap();
    assert_eq!(report2.status, ProviderStatus::Ok);
    assert!(report2.notes.iter().any(|n| n == "Balance unavailable"));
}

#[test]
fn claude_extra_usage_treats_cents_consistently_and_clamps_negative() {
    let json = r#"{
        "extra_usage": {"is_enabled": true, "monthly_limit": 500, "used_credits": -100, "utilization": null}
    }"#;
    let report = claude::parse_claude_usage_json(json, "test").unwrap();
    assert_eq!(report.budgets.len(), 1);
    assert!((report.budgets[0].limit_usd - 5.0).abs() < 0.01);
    assert!((report.budgets[0].spent_usd - 0.0).abs() < 0.01);
}

#[tokio::test]
async fn copilot_http_403_is_error_not_token_expired() {
    let routes = HashMap::from([(
        "/copilot_internal/user".to_owned(),
        MockResponse {
            status: 403,
            body: r#"{"message":"Forbidden"}"#.to_owned(),
        },
    )]);
    let (base_url, server_handle) = spawn_mock_http(routes).await;
    let dir = TempDir::new().unwrap();
    let copilot_hosts = dir.path().join("hosts.json");
    fs::write(
        &copilot_hosts,
        r#"{"github.com":{"oauth_token":"tok_copilot_test"}}"#,
    )
    .unwrap();

    let mut config = FetchConfig::default();
    config.timeout = Duration::from_secs(5);
    config.copilot_hosts_path = Some(copilot_hosts);
    config.copilot_usage_url_override = Some(format!("{base_url}/copilot_internal/user"));
    config.gh_bin = Some(dir.path().join("missing_gh_bin"));
    config.skip_env = true;
    config.skip_gh_cli_fallback = true;

    let report = copilot::fetch(&reqwest::Client::new(), &config).await;
    server_handle.abort();

    assert_eq!(report.provider, ProviderId::Copilot);
    assert_eq!(report.status, ProviderStatus::Error);
    assert_ne!(report.status, ProviderStatus::TokenExpired);
    let err = report.error.as_deref().unwrap_or_default();
    assert!(err.contains("HTTP 403"), "{err}");
    assert!(!err.contains("401"), "{err}");
}
