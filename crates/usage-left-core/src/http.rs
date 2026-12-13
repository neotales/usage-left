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
