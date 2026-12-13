use std::collections::HashMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

use chrono::{TimeZone, Utc};
use rusqlite::Connection;
use tempfile::TempDir;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use usage_left_core::credentials::{SecretString, read_opencode_credential_from_path};
use usage_left_core::providers::{gemini, openai, opencode_console, opencode_go, xai};
use usage_left_core::time::{format_countdown, parse_epoch, parse_timestamp_str};
use usage_left_core::{FetchConfig, ProviderId, ProviderStatus, WindowKind, fetch_all};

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
                    403 => "Forbidden",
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

fn create_test_opencode_db(dir: &TempDir, rows: &[(&str, &str, i64)]) -> std::path::PathBuf {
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
    for (idx, (integration_id, value, active)) in rows.iter().enumerate() {
        conn.execute(
            "INSERT INTO credential (id, integration_id, label, value, active, time_created, time_updated)
             VALUES (?1, ?2, ?3, ?4, ?5, 1000, 2000)",
            rusqlite::params![format!("cred_{idx}"), integration_id, integration_id, value, active],
        )
        .unwrap();
    }
    db_path
}

#[test]
fn secret_string_redacts_debug_output() {
    let secret = SecretString::new("super-secret-token-value").unwrap();
    let dbg = format!("{secret:?}");
    assert_eq!(dbg, "[REDACTED]");
    assert!(!dbg.contains("super-secret"));
    assert_eq!(secret.expose(), "super-secret-token-value");
    assert!(SecretString::new("   ").is_none());
}

#[test]
fn time_parsing_and_countdown_formatting() {
    let now = Utc.with_ymd_and_hms(2026, 12, 13, 18, 0, 0).unwrap();
    assert_eq!(
        format_countdown(now, now + chrono::Duration::seconds(30)),
        "<1m"
    );
    assert_eq!(
        format_countdown(now, now + chrono::Duration::minutes(42)),
        "42m"
    );
    assert_eq!(
        format_countdown(now, now + chrono::Duration::minutes(177)),
        "2h 57m"
    );
    assert_eq!(
        format_countdown(now, now + chrono::Duration::hours(147)),
        "6d 3h"
    );
    assert_eq!(
        format_countdown(now, now - chrono::Duration::seconds(10)),
        "now"
    );

    assert!(parse_timestamp_str("2026-12-19T21:52:38Z").is_some());
    assert_eq!(
        parse_epoch(1_797_717_195).unwrap().timestamp(),
        1_797_717_195
    );
    assert_eq!(
        parse_epoch(1_797_206_400_000).unwrap().timestamp(),
        1_797_206_400
    );
}

#[test]
fn parses_opencode_go_and_console_payloads() {
    let go_json = r#"{
        "usage": {
            "rolling": { "status": "ok", "percent": 12.5, "resetsAt": "2026-12-13T23:53:41.012Z" },
            "weekly": { "status": "rate-limited", "percent": 100, "resetsAt": "2026-12-14T00:00:00.000Z" },
            "monthly": { "status": "ok", "percent": 74, "resetsAt": "2026-12-19T00:34:34.000Z" }
        }
    }"#;
    let go_report = opencode_go::parse_go_usage_json(go_json, "test").unwrap();
    assert_eq!(go_report.status, ProviderStatus::Ok);
    assert_eq!(go_report.windows.len(), 3);
    assert!((go_report.windows[0].remaining_percent - 87.5).abs() < 0.01);
    assert!(go_report.windows[1].limited);
    assert!((go_report.windows[1].remaining_percent - 0.0).abs() < 0.01);
    assert!((go_report.windows[2].remaining_percent - 26.0).abs() < 0.01);

    let budgets_json = r#"[{
        "ruleID": "rule_1",
        "limitDollars": 400,
        "spentDollars": 24.5,
        "scope": "combined",
        "coverage": "all",
        "resetsAt": "2027-01-01T00:00:00.000Z"
    }]"#;
    let budgets = opencode_console::parse_budgets_json(budgets_json).unwrap();
    assert_eq!(budgets.len(), 1);
    assert!((budgets[0].remaining_usd - 375.5).abs() < 0.01);

    let billing_json = r#"{
        "billingMode": "prepaid",
        "mode": "pay-as-you-go",
        "balanceMicroCents": "19922167092",
        "availableMicroCents": "19922167092",
        "creditLimitMicroCents": null
    }"#;
    let bal = opencode_console::parse_billing_status_json(billing_json).unwrap();
    assert!((bal.balance_usd - 199.221_670_92).abs() < 0.001);
    assert_eq!(bal.mode, "prepaid (pay-as-you-go)");
}

#[test]
fn parses_gemini_agy_json_with_leading_spinner_noise() {
    let raw = "\r\x1b[K{\"status\":\"SUCCESS\",\"command\":{\"name\":\"usage\",\"data\":{\"groups\":[{\"name\":\"Gemini Models\",\"buckets\":[{\"id\":\"gemini-weekly\",\"name\":\"Weekly Limit Remaining\",\"window\":\"weekly\",\"remaining_fraction\":0.9216,\"reset_time\":\"2026-12-19T21:52:38Z\"},{\"id\":\"gemini-5h\",\"name\":\"Five Hour Limit Remaining\",\"window\":\"5h\",\"remaining_fraction\":0.9378,\"reset_time\":\"2026-12-13T21:47:51Z\"}]},{\"name\":\"Claude and GPT models\",\"buckets\":[{\"id\":\"3p-weekly\",\"name\":\"Weekly Limit Remaining\",\"window\":\"weekly\",\"remaining_fraction\":1.0}]}]}}}";

    let report = gemini::parse_agy_usage_json(raw).unwrap();
    assert_eq!(report.status, ProviderStatus::Ok);
    assert_eq!(report.windows.len(), 3);
    // 5h should be sorted ahead of weekly within the Gemini Models group.
    assert_eq!(report.windows[0].kind, WindowKind::FiveHour);
    assert!((report.windows[0].remaining_percent - 93.78).abs() < 0.01);
    assert_eq!(report.windows[1].kind, WindowKind::Weekly);
    assert!(report.windows[1].resets_at.is_some());
    assert!(report.windows[2].resets_at.is_none());
}

#[test]
fn parses_openai_wham_single_and_dual_windows() {
    let now = Utc.with_ymd_and_hms(2026, 12, 13, 18, 0, 0).unwrap();
    let json = r#"{
        "plan_type": "plus",
        "rate_limit": {
            "allowed": true,
            "limit_reached": false,
            "primary_window": {
                "used_percent": 20,
                "limit_window_seconds": 604800,
                "reset_after_seconds": 529190,
                "reset_at": 1797717195
            },
            "secondary_window": {
                "used_percent": 15,
                "limit_window_seconds": 18000,
                "reset_after_seconds": 10000,
                "reset_at": 1797200000
            }
        },
        "rate_limit_reset_credits": {
            "available_count": 1,
            "applicable_available_count": 0
        }
    }"#;
    let report = openai::parse_wham_usage_json(json, "test", now).unwrap();
    assert_eq!(report.plan.as_deref(), Some("plus"));
    assert_eq!(report.windows.len(), 2);
    // Shorter 5h window sorted first regardless of primary/secondary slot.
    assert_eq!(report.windows[0].kind, WindowKind::FiveHour);
    assert!((report.windows[0].remaining_percent - 85.0).abs() < 0.01);
    assert_eq!(report.windows[1].kind, WindowKind::Weekly);
    assert!((report.windows[1].remaining_percent - 80.0).abs() < 0.01);
    assert_eq!(report.notes.len(), 1);
}

#[test]
fn parses_xai_billing_and_zero_omitted_percent() {
    let full = r#"{
        "config": {
            "creditUsagePercent": 14.5,
            "productUsage": [
                { "product": "GrokBuild", "usagePercent": 12.1 },
                { "product": "Api", "usagePercent": 2.4 }
            ],
            "currentPeriod": {
                "type": "USAGE_PERIOD_TYPE_WEEKLY",
                "start": "2026-12-08T00:00:00Z",
                "end": "2026-12-15T00:00:00Z"
            },
            "used": { "val": 2500 },
            "monthlyLimit": { "val": 10000 },
            "onDemandUsed": { "val": 0 },
            "onDemandCap": { "val": 5000 },
            "prepaidBalance": { "val": 4200 },
            "isUnifiedBillingUser": true
        }
    }"#;
    let rep = xai::parse_xai_billing_json(full, "test").unwrap();
    assert_eq!(rep.plan.as_deref(), Some("SuperGrok"));
    assert_eq!(rep.windows.len(), 2);
    assert!((rep.windows[0].remaining_percent - 85.5).abs() < 0.01);
    assert_eq!(
        rep.windows[0].detail.as_deref(),
        Some("GrokBuild 12.1%, Api 2.4%")
    );
    assert_eq!(rep.budgets.len(), 1);
    assert!((rep.budgets[0].remaining_usd - 75.0).abs() < 0.01);
    assert!((rep.balance.as_ref().unwrap().balance_usd - 42.0).abs() < 0.01);

    let reset_zero = r#"{
        "config": {
            "currentPeriod": {
                "type": "USAGE_PERIOD_TYPE_WEEKLY",
                "end": "2026-12-22T00:00:00Z"
            }
        }
    }"#;
    let rep_zero = xai::parse_xai_billing_json(reset_zero, "test").unwrap();
    assert!((rep_zero.windows[0].remaining_percent - 100.0).abs() < 0.01);

    let mgmt_json = r#"{ "total": { "val": -1550 } }"#;
    let rep_mgmt = xai::parse_xai_management_balance_json(mgmt_json, "mgmt").unwrap();
    assert!((rep_mgmt.balance.as_ref().unwrap().balance_usd - 15.50).abs() < 0.01);
}

fn mock_provider_routes() -> HashMap<String, MockResponse> {
    HashMap::from([
        (
            "/zen/go/v1/usage".to_owned(),
            MockResponse {
                status: 200,
                body: r#"{"usage":{"rolling":{"status":"ok","percent":5,"resetsAt":"2026-12-13T23:00:00Z"},"weekly":{"status":"ok","percent":40,"resetsAt":"2026-12-14T00:00:00Z"},"monthly":{"status":"ok","percent":20,"resetsAt":"2026-12-31T00:00:00Z"}}}"#.to_owned(),
            },
        ),
        (
            "/console/api/policies/current-budgets".to_owned(),
            MockResponse {
                status: 200,
                body: r#"[{"ruleID":"r1","limitDollars":200,"spentDollars":50,"coverage":"all","resetsAt":"2027-01-01T00:00:00Z"}]"#.to_owned(),
            },
        ),
        (
            "/console/api/billing/status".to_owned(),
            MockResponse {
                status: 200,
                body: r#"{"billingMode":"prepaid","balanceMicroCents":"5000000000"}"#.to_owned(),
            },
        ),
        (
            "/wham/usage".to_owned(),
            MockResponse {
                status: 200,
                body: r#"{"plan_type":"pro","rate_limit":{"allowed":true,"limit_reached":false,"primary_window":{"used_percent":10,"limit_window_seconds":18000,"reset_at":1797200000},"secondary_window":{"used_percent":30,"limit_window_seconds":604800,"reset_at":1797717195}}}"#.to_owned(),
            },
        ),
        (
            "/v1/billing?format=credits".to_owned(),
            MockResponse {
                status: 200,
                body: r#"{"config":{"creditUsagePercent":25,"currentPeriod":{"type":"USAGE_PERIOD_TYPE_WEEKLY","end":"2026-12-20T00:00:00Z"},"isUnifiedBillingUser":true}}"#.to_owned(),
            },
        ),
    ])
}

#[tokio::test]
async fn end_to_end_mock_http_and_sqlite_discovery() {
    let (base_url, server_handle) = spawn_mock_http(mock_provider_routes()).await;
    let dir = TempDir::new().unwrap();
    let future_ms = (Utc::now() + chrono::Duration::hours(24)).timestamp_millis();
    let past_ms = (Utc::now() - chrono::Duration::hours(24)).timestamp_millis();

    let db_path = create_test_opencode_db(
        &dir,
        &[
            (
                "opencode",
                &format!(
                    r#"{{"type":"oauth","access":"tok_oc","expires":{future_ms},"metadata":{{"orgID":"wrk_test","orgName":"TestOrg"}}}}"#
                ),
                1,
            ),
            (
                "openai",
                &format!(
                    r#"{{"type":"oauth","access":"tok_oai","expires":{future_ms},"metadata":{{"accountID":"acct_123"}}}}"#
                ),
                1,
            ),
            (
                "xai",
                &format!(r#"{{"type":"oauth","access":"tok_xai_expired","expires":{past_ms}}}"#),
                1,
            ),
        ],
    );

    // Also test ~/.grok/auth.json overriding expired opencode.db xAI token!
    let grok_auth = dir.path().join("grok_auth.json");
    fs::write(
        &grok_auth,
        format!(r#"{{"access_token":"tok_grok_fresh","expires_at":{future_ms}}}"#),
    )
    .unwrap();

    // Verify read-only sqlite extraction works cleanly.
    let oc_cred = read_opencode_credential_from_path(&db_path, "opencode").unwrap();
    assert_eq!(oc_cred.org_id.as_deref(), Some("wrk_test"));
    assert_eq!(oc_cred.org_name.as_deref(), Some("TestOrg"));

    let mut config = FetchConfig::default();
    config.timeout = Duration::from_secs(5);
    config.opencode_db_path = Some(db_path);
    config.codex_auth_path = Some(dir.path().join("missing_codex.json"));
    config.grok_auth_path = Some(grok_auth);
    config.agy_bin = Some(dir.path().join("nonexistent_agy_bin"));
    config.opencode_bin = None;
    config.opencode_origin_override = Some(base_url.clone());
    config.opencode_console_base_override = Some(format!("{base_url}/console"));
    config.openai_usage_url_override = Some(format!("{base_url}/wham/usage"));
    config.xai_billing_url_override = Some(format!("{base_url}/v1/billing?format=credits"));
    config.xai_management_base_override = Some(base_url.clone());
    config.skip_env = true;
    config.skip_opencode_cli_fallback = true;
    config.claude_credentials_path = Some(dir.path().join("missing_claude_credentials.json"));
    config.cursor_auth_path = Some(dir.path().join("missing_cursor_auth.json"));
    config.copilot_hosts_path = Some(dir.path().join("missing_github_copilot_hosts.json"));
    config.gh_bin = Some(dir.path().join("missing_gh_bin"));
    config.claude_usage_url_override = Some(format!("{base_url}/api/oauth/usage"));
    config.cursor_usage_url_override = Some(format!("{base_url}/GetCurrentPeriodUsage"));
    config.copilot_usage_url_override = Some(format!("{base_url}/copilot_internal/user"));
    config.openrouter_key_url_override = Some(format!("{base_url}/api/v1/key"));
    config.deepseek_balance_url_override = Some(format!("{base_url}/user/balance"));
    config.skip_gh_cli_fallback = true;

    let reports = fetch_all(&config, ProviderId::ALL).await;
    server_handle.abort();

    assert_eq!(reports.len(), 10);
    assert_eq!(reports[0].provider, ProviderId::OpenCodeGo);
    assert_eq!(reports[0].status, ProviderStatus::Ok);
    assert_eq!(reports[0].windows.len(), 3);

    assert_eq!(reports[1].provider, ProviderId::OpenCodeConsole);
    assert_eq!(reports[1].status, ProviderStatus::Ok);
    assert_eq!(reports[1].plan.as_deref(), Some("TestOrg"));
    assert!((reports[1].balance.as_ref().unwrap().balance_usd - 50.0).abs() < 0.01);
    assert_eq!(reports[1].budgets.len(), 1);

    assert_eq!(reports[2].provider, ProviderId::Gemini);
    assert_eq!(reports[2].status, ProviderStatus::NotConfigured);

    assert_eq!(reports[3].provider, ProviderId::OpenAi);
    assert_eq!(reports[3].status, ProviderStatus::Ok);
    assert_eq!(reports[3].windows.len(), 2);

    assert_eq!(reports[4].provider, ProviderId::Xai);
    assert_eq!(reports[4].status, ProviderStatus::Ok);
    assert!((reports[4].windows[0].remaining_percent - 75.0).abs() < 0.01);

    assert_eq!(reports[5].provider, ProviderId::Claude);
    assert_eq!(reports[5].status, ProviderStatus::NotConfigured);
    assert_eq!(reports[6].provider, ProviderId::Cursor);
    assert_eq!(reports[6].status, ProviderStatus::NotConfigured);
    assert_eq!(reports[7].provider, ProviderId::Copilot);
    assert_eq!(reports[7].status, ProviderStatus::NotConfigured);
    assert_eq!(reports[8].provider, ProviderId::OpenRouter);
    assert_eq!(reports[8].status, ProviderStatus::NotConfigured);
    assert_eq!(reports[9].provider, ProviderId::DeepSeek);
    assert_eq!(reports[9].status, ProviderStatus::NotConfigured);
}

#[tokio::test]
async fn reports_expired_xai_token_cleanly() {
    let dir = TempDir::new().unwrap();
    let past_ms = (Utc::now() - chrono::Duration::hours(48)).timestamp_millis();
    let db_path = create_test_opencode_db(
        &dir,
        &[(
            "xai",
            &format!(r#"{{"type":"oauth","access":"tok_old","expires":{past_ms}}}"#),
            1,
        )],
    );

    let mut config = FetchConfig::default();
    config.timeout = Duration::from_secs(5);
    config.opencode_db_path = Some(db_path);
    config.grok_auth_path = Some(dir.path().join("missing_grok.json"));
    config.skip_env = true;
    config.skip_opencode_cli_fallback = true;

    let reports = fetch_all(&config, &[ProviderId::Xai]).await;
    assert_eq!(reports[0].status, ProviderStatus::TokenExpired);
    assert!(reports[0].error.as_deref().unwrap().contains("expired"));
}
