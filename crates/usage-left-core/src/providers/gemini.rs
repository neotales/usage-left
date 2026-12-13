use std::path::PathBuf;

use serde::Deserialize;
use tokio::process::Command;
use tokio::time::timeout;

use crate::credentials::env_var;
use crate::http::sanitize_raw_json;
use crate::model::{FetchConfig, ProviderId, ProviderReport, UsageWindow, WindowKind};
use crate::time::parse_timestamp_str;

#[derive(Debug, Deserialize)]
struct AgyUsageEnvelope {
    #[serde(default)]
    status: String,
    command: Option<AgyCommandPayload>,
}

#[derive(Debug, Deserialize)]
struct AgyCommandPayload {
    data: Option<AgyUsageData>,
}

#[derive(Debug, Deserialize)]
struct AgyUsageData {
    #[serde(default)]
    groups: Vec<AgyGroup>,
}

#[derive(Debug, Deserialize)]
struct AgyGroup {
    name: String,
    #[serde(default)]
    buckets: Vec<AgyBucket>,
}

#[derive(Debug, Deserialize)]
struct AgyBucket {
    id: String,
    name: String,
    #[serde(default)]
    window: String,
    remaining_fraction: f64,
    reset_time: Option<String>,
}

/// Fetch Gemini / Google AI subscription quota via the official `agy usage --json` CLI.
///
/// Never reads or replays consumer Google OAuth tokens directly.
pub async fn fetch(config: &FetchConfig) -> ProviderReport {
    let bin = config
        .agy_bin
        .clone()
        .or_else(|| env_var(config, "AGY_BIN").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("agy"));

    let fut = Command::new(&bin).args(["usage", "--json"]).output();

    let output = match timeout(config.timeout, fut).await {
        Ok(Ok(out)) => out,
        Ok(Err(err)) if err.kind() == std::io::ErrorKind::NotFound => {
            return ProviderReport::not_configured(
                ProviderId::Gemini,
                format!(
                    "`{}` CLI not found in PATH — install Antigravity CLI (`agy`) and sign in with `agy login`",
                    bin.display()
                ),
            );
        }
        Ok(Err(err)) => {
            return ProviderReport::error(
                ProviderId::Gemini,
                Some("agy usage --json".to_owned()),
                format!("failed to launch `{}`: {err}", bin.display()),
            );
        }
        Err(_) => {
            return ProviderReport::error(
                ProviderId::Gemini,
                Some("agy usage --json".to_owned()),
                format!(
                    "`{} usage --json` timed out after {}s",
                    bin.display(),
                    config.timeout.as_secs()
                ),
            );
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    if !output.status.success() {
        if output.status.code() == Some(127) && stdout.trim().is_empty() && stderr.trim().is_empty()
        {
            return ProviderReport::not_configured(
                ProviderId::Gemini,
                format!(
                    "`{}` CLI not found in PATH — install Antigravity CLI (`agy`) and sign in with `agy login`",
                    bin.display()
                ),
            );
        }
        let combined = format!("{stderr} {stdout}").to_ascii_lowercase();
        let detail = first_non_empty_line(&stderr)
            .or_else(|| first_non_empty_line(&stdout))
            .unwrap_or_else(|| format!("exited with status {}", output.status));
        if combined.contains("login")
            || combined.contains("sign in")
            || combined.contains("unauthenticated")
            || combined.contains("not logged in")
            || combined.contains("expired")
        {
            return ProviderReport::token_expired(
                ProviderId::Gemini,
                Some("agy usage --json".to_owned()),
                format!("`agy` is not signed in ({detail}) — run `agy login`"),
            );
        }
        return ProviderReport::error(
            ProviderId::Gemini,
            Some("agy usage --json".to_owned()),
            format!("`agy usage --json` failed: {detail}"),
        );
    }

    match parse_agy_usage_json(&stdout) {
        Ok(mut report) => {
            if config.include_raw {
                let json_slice = stdout
                    .find('{')
                    .map_or(stdout.as_ref(), |idx| &stdout[idx..]);
                if let Ok(val) = serde_json::from_str(json_slice.trim()) {
                    report.raw = Some(sanitize_raw_json(val));
                }
            }
            report
        }
        Err(err) => {
            ProviderReport::error(ProviderId::Gemini, Some("agy usage --json".to_owned()), err)
        }
    }
}

/// Parse JSON output from `agy usage --json`.
pub fn parse_agy_usage_json(stdout: &str) -> Result<ProviderReport, String> {
    // Strip any leading spinner/control output before the JSON object.
    let json_slice = stdout.find('{').map_or(stdout, |idx| &stdout[idx..]).trim();

    let env: AgyUsageEnvelope = serde_json::from_str(json_slice)
        .map_err(|e| format!("failed to parse `agy usage --json` output: {e}"))?;

    if !env.status.is_empty() && !env.status.eq_ignore_ascii_case("SUCCESS") {
        return Err(format!("`agy usage` reported status '{}'", env.status));
    }

    let groups = env
        .command
        .and_then(|c| c.data)
        .map_or_else(Vec::new, |d| d.groups);

    let mut report = ProviderReport::ok(ProviderId::Gemini, "agy usage --json");

    for group in groups {
        // Order shorter windows (5h) before weekly within each group for quick scanning.
        let mut buckets = group.buckets;
        buckets.sort_by_key(|b| window_sort_rank(&b.window));

        for bucket in buckets {
            let kind = parse_window_kind(&bucket.window, &bucket.name);
            let remaining_pct = (bucket.remaining_fraction * 100.0).clamp(0.0, 100.0);
            let resets_at = bucket.reset_time.as_deref().and_then(parse_timestamp_str);
            let mut window = UsageWindow::from_remaining_percent(
                bucket.id,
                format!(
                    "{} · {}",
                    shorten_group_name(&group.name),
                    kind.short_label()
                ),
                kind,
                remaining_pct,
                remaining_pct <= 0.0,
                resets_at,
            );
            window.group = Some(group.name.clone());
            report.windows.push(window);
        }
    }

    Ok(report)
}

fn parse_window_kind(window: &str, name: &str) -> WindowKind {
    let lower = window.trim().to_ascii_lowercase();
    match lower.as_str() {
        "1h" | "hourly" | "hour" => WindowKind::Hourly,
        "5h" | "5hr" | "five_hour" | "five-hour" => WindowKind::FiveHour,
        "24h" | "1d" | "daily" | "day" => WindowKind::Daily,
        "7d" | "weekly" | "week" => WindowKind::Weekly,
        "30d" | "monthly" | "month" => WindowKind::Monthly,
        _ => {
            let n = name.to_ascii_lowercase();
            if n.contains("five hour") || n.contains("5-hour") || n.contains("5h") {
                WindowKind::FiveHour
            } else if n.contains("weekly") {
                WindowKind::Weekly
            } else if n.contains("hourly") {
                WindowKind::Hourly
            } else if n.contains("monthly") {
                WindowKind::Monthly
            } else {
                WindowKind::Custom(0)
            }
        }
    }
}

fn window_sort_rank(window: &str) -> u8 {
    match window.trim().to_ascii_lowercase().as_str() {
        "1h" | "hourly" => 0,
        "5h" | "five-hour" | "five_hour" => 1,
        "24h" | "daily" => 2,
        "7d" | "weekly" => 3,
        "30d" | "monthly" => 4,
        _ => 5,
    }
}

fn shorten_group_name(name: &str) -> &str {
    match name {
        "Gemini Models" => "Gemini",
        "Claude and GPT models" => "Claude & GPT",
        other => other,
    }
}

fn first_non_empty_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(ToOwned::to_owned)
}
