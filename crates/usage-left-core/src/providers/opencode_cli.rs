use std::path::PathBuf;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;
use tokio::process::Command;
use tokio::time::timeout;

use crate::credentials::env_var;
use crate::model::FetchConfig;

#[derive(Debug, Deserialize)]
struct CliUsageEnvelope {
    data: Option<CliUsageData>,
}

#[derive(Debug, Deserialize)]
struct CliUsageData {
    workspace: Option<CliWorkspace>,
    go: Option<CliGoUsage>,
    #[serde(default)]
    budgets: Vec<CliBudget>,
}

#[derive(Debug, Deserialize)]
struct CliWorkspace {
    name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CliGoUsage {
    pub rolling: Option<CliGoWindow>,
    pub weekly: Option<CliGoWindow>,
    pub monthly: Option<CliGoWindow>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CliGoWindow {
    #[serde(default)]
    pub percent: f64,
    #[serde(default)]
    pub limited: bool,
    #[serde(rename = "resetsAt")]
    pub resets_at: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CliBudget {
    pub id: String,
    pub limit: f64,
    pub spent: f64,
    pub scope: Option<String>,
    pub coverage: Option<String>,
    #[serde(rename = "resetsAt")]
    pub resets_at: Option<Value>,
}

pub(crate) struct CliUsageLimits {
    pub workspace_name: Option<String>,
    pub go: Option<CliGoUsage>,
    pub budgets: Vec<CliBudget>,
}

/// Fallback query via `opencode api GET /api/experimental/usage/limits`.
pub(crate) async fn fetch_usage_limits(
    config: &FetchConfig,
    req_timeout: Duration,
) -> Result<CliUsageLimits, String> {
    let bin = config
        .opencode_bin
        .clone()
        .or_else(|| env_var(config, "OPENCODE_BIN").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("opencode"));

    let fut = Command::new(&bin)
        .args(["api", "GET", "/api/experimental/usage/limits"])
        .output();

    let out = timeout(req_timeout, fut)
        .await
        .map_err(|_| "opencode api timed out".to_owned())?
        .map_err(|e| format!("failed to run opencode api: {e}"))?;

    if !out.status.success() {
        return Err(format!("opencode api exited with {}", out.status));
    }

    let stdout = String::from_utf8_lossy(&out.stdout);
    let parsed: CliUsageEnvelope =
        serde_json::from_str(&stdout).map_err(|e| format!("invalid opencode api JSON: {e}"))?;
    let data = parsed
        .data
        .ok_or_else(|| "missing `data` in opencode api response".to_owned())?;

    Ok(CliUsageLimits {
        workspace_name: data.workspace.and_then(|w| w.name),
        go: data.go,
        budgets: data.budgets,
    })
}
