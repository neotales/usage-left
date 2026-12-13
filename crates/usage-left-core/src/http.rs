use std::time::Duration;

use reqwest::Client;

/// Default `User-Agent` sent to provider APIs (avoids Cloudflare 1010 bot blocks on bare clients).
pub const USER_AGENT: &str = concat!("usage-left/", env!("CARGO_PKG_VERSION"));

/// Build a shared rustls-backed HTTP client with the configured request timeout.
pub fn build_client(timeout: Duration) -> Result<Client, reqwest::Error> {
    Client::builder()
        .timeout(timeout)
        .connect_timeout(timeout.min(Duration::from_secs(10)))
        .user_agent(USER_AGENT)
        .build()
}

/// Extract a finite `f64` from a JSON number or trimmed numeric string.
///
/// Returns `None` for non-numeric values and for non-finite numbers
/// (`NaN`, `±inf`, including the strings `"NaN"` / `"inf"` which Rust's
/// `f64` parser otherwise accepts).
pub fn json_f64(value: &serde_json::Value) -> Option<f64> {
    let parsed = match value {
        serde_json::Value::Number(n) => n.as_f64()?,
        serde_json::Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    parsed.is_finite().then_some(parsed)
}

/// Recursively remove sensitive keys from a raw JSON value.
///
/// Removes any object entry whose lowercase key contains `token`, `secret`,
/// `password`, `cookie`, `email`, `user_id`, `userid`, `account_id`,
/// `accountid`, `org_id`, `orgid`, `organization_id`, `organizationid`,
/// `workspace_id`, `workspaceid`, `team_id`, `teamid`, `customer_id`,
/// `customerid`, `authorization`, `credential`, `session`,
/// `analytics_tracking_id`, or `login`, or that equals `key` or ends
/// with `_key` (preserving harmless words like `keystone` / `monkey`).
pub fn sanitize_raw_json(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Object(map) => {
            let mut sanitized = serde_json::Map::new();
            for (key, val) in map {
                if !is_sensitive_key(&key) {
                    sanitized.insert(key, sanitize_raw_json(val));
                }
            }
            serde_json::Value::Object(sanitized)
        }
        serde_json::Value::Array(items) => {
            serde_json::Value::Array(items.into_iter().map(sanitize_raw_json).collect())
        }
        other => other,
    }
}

fn is_sensitive_key(key: &str) -> bool {
    const CONTAINS: [&str; 24] = [
        "token",
        "secret",
        "password",
        "cookie",
        "email",
        "user_id",
        "userid",
        "account_id",
        "accountid",
        "org_id",
        "orgid",
        "organization_id",
        "organizationid",
        "workspace_id",
        "workspaceid",
        "team_id",
        "teamid",
        "customer_id",
        "customerid",
        "authorization",
        "credential",
        "session",
        "analytics_tracking_id",
        "login",
    ];
    let lower = key.to_ascii_lowercase();
    CONTAINS.iter().any(|needle| lower.contains(needle))
        || lower == "key"
        || lower == "apikey"
        || lower.ends_with("_key")
}

/// Truncate an HTTP error response body safely for user diagnostics without dumping large HTML.
pub fn summarize_error_body(body: &str) -> String {
    let compact = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return String::new();
    }
    let max_chars = 180;
    if compact.chars().count() <= max_chars {
        compact
    } else {
        let truncated: String = compact.chars().take(max_chars).collect();
        format!("{truncated}...")
    }
}
