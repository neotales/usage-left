use std::fmt;
use std::path::PathBuf;
use std::str::FromStr;
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Supported subscription and quota providers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderId {
    /// OpenCode Go subscription (5h rolling, weekly, monthly limits).
    #[serde(rename = "opencode-go")]
    OpenCodeGo,
    /// OpenCode Console workspace budgets and prepaid/PAYG balance.
    #[serde(rename = "opencode-console")]
    OpenCodeConsole,
    /// Gemini / Google AI subscription via official `agy usage --json`.
    Gemini,
    /// OpenAI / ChatGPT subscription via Codex usage endpoint.
    #[serde(rename = "openai")]
    OpenAi,
    /// xAI / SuperGrok subscription (with optional Management API balance fallback).
    #[serde(rename = "xai")]
    Xai,
    /// Claude subscription via Anthropic OAuth usage endpoint.
    #[serde(rename = "claude")]
    Claude,
    /// Cursor subscription via `DashboardService` period usage.
    #[serde(rename = "cursor")]
    Cursor,
    /// GitHub Copilot subscription via `copilot_internal/user`.
    #[serde(rename = "copilot")]
    Copilot,
    /// OpenRouter API key usage and credit limit.
    #[serde(rename = "openrouter")]
    OpenRouter,
    /// DeepSeek API prepaid balance.
    #[serde(rename = "deepseek")]
    DeepSeek,
}

impl ProviderId {
    /// All supported providers in default display order.
    pub const ALL: &'static [Self] = &[
        Self::OpenCodeGo,
        Self::OpenCodeConsole,
        Self::Gemini,
        Self::OpenAi,
        Self::Xai,
        Self::Claude,
        Self::Cursor,
        Self::Copilot,
        Self::OpenRouter,
        Self::DeepSeek,
    ];

    /// Canonical CLI/JSON slug.
    pub const fn slug(self) -> &'static str {
        match self {
            Self::OpenCodeGo => "opencode-go",
            Self::OpenCodeConsole => "opencode-console",
            Self::Gemini => "gemini",
            Self::OpenAi => "openai",
            Self::Xai => "xai",
            Self::Claude => "claude",
            Self::Cursor => "cursor",
            Self::Copilot => "copilot",
            Self::OpenRouter => "openrouter",
            Self::DeepSeek => "deepseek",
        }
    }

    /// Human-readable display name.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::OpenCodeGo => "OpenCode Go",
            Self::OpenCodeConsole => "OpenCode Console",
            Self::Gemini => "Gemini",
            Self::OpenAi => "OpenAI",
            Self::Xai => "xAI",
            Self::Claude => "Claude",
            Self::Cursor => "Cursor",
            Self::Copilot => "GitHub Copilot",
            Self::OpenRouter => "OpenRouter",
            Self::DeepSeek => "DeepSeek",
        }
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.slug())
    }
}

/// Error returned when parsing an unknown provider name.
#[derive(Debug, Clone, thiserror::Error)]
#[error(
    "unknown provider '{0}' (expected one of: opencode-go, opencode-console, gemini, openai, xai, claude, cursor, copilot, openrouter, deepseek)"
)]
pub struct ParseProviderError(pub String);

impl FromStr for ProviderId {
    type Err = ParseProviderError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "opencode-go" | "opencode_go" | "go" => Ok(Self::OpenCodeGo),
            "opencode-console" | "opencode_console" | "console" | "opencode" => {
                Ok(Self::OpenCodeConsole)
            }
            "gemini" | "google" | "agy" | "antigravity" | "google-ai-plan" => Ok(Self::Gemini),
            "openai" | "open-ai" | "chatgpt" | "codex" => Ok(Self::OpenAi),
            "xai" | "grok" | "supergrok" | "grok-build" => Ok(Self::Xai),
            "claude" | "anthropic" | "claude-code" => Ok(Self::Claude),
            "cursor" | "cursor-ide" => Ok(Self::Cursor),
            "copilot" | "github-copilot" | "gh-copilot" => Ok(Self::Copilot),
            "openrouter" | "open-router" | "or" => Ok(Self::OpenRouter),
            "deepseek" | "deep-seek" => Ok(Self::DeepSeek),
            _ => Err(ParseProviderError(s.to_owned())),
        }
    }
}

/// Classification of a quota window duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowKind {
    /// Hourly rolling or fixed limit (<= 1h).
    Hourly,
    /// Five-hour rolling window (e.g. 18,000 seconds).
    FiveHour,
    /// Daily limit (<= 24h).
    Daily,
    /// Weekly limit (<= 7d).
    Weekly,
    /// Monthly billing-cycle limit.
    Monthly,
    /// Monetary spend budget rule.
    Budget,
    /// Arbitrary duration in seconds.
    Custom(u64),
}

impl WindowKind {
    /// Categorize a window from its duration in seconds.
    pub const fn from_duration_seconds(secs: u64) -> Self {
        match secs {
            0..=3_600 => Self::Hourly,
            3_601..=21_600 => Self::FiveHour,
            21_601..=90_000 => Self::Daily,
            90_001..=691_200 => Self::Weekly,
            691_201..=2_764_800 => Self::Monthly,
            other => Self::Custom(other),
        }
    }

    /// Short display label for the window kind.
    pub fn short_label(self) -> String {
        match self {
            Self::Hourly => "1h".to_owned(),
            Self::FiveHour => "5h".to_owned(),
            Self::Daily => "24h".to_owned(),
            Self::Weekly => "Weekly".to_owned(),
            Self::Monthly => "Monthly".to_owned(),
            Self::Budget => "Budget".to_owned(),
            Self::Custom(secs) => {
                if secs >= 86_400 {
                    format!("{}d", secs / 86_400)
                } else if secs >= 3_600 {
                    format!("{}h", secs / 3_600)
                } else {
                    format!("{}m", (secs / 60).max(1))
                }
            }
        }
    }
}

/// Normalized usage/quota window for a provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UsageWindow {
    /// Stable window identifier (e.g. `"rolling"`, `"weekly"`, `"gemini-5h"`).
    pub id: String,
    /// Human-readable row label (e.g. `"5h rolling"`, `"Weekly"`).
    pub label: String,
    /// Optional model/product group (e.g. `"Gemini Models"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Categorized window duration.
    pub kind: WindowKind,
    /// Percentage of quota remaining (`0.0..=100.0`).
    pub remaining_percent: f64,
    /// Percentage of quota consumed (`0.0..=100.0`).
    pub used_percent: f64,
    /// True if the provider reports this window is currently rate-limited / exhausted.
    pub limited: bool,
    /// Timestamp when this window resets, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<DateTime<Utc>>,
    /// Optional supplementary detail (e.g. `"$24.15 / $400.00"`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl UsageWindow {
    /// Construct a window from a consumed percentage (`0.0..=100.0`).
    pub fn from_used_percent(
        id: impl Into<String>,
        label: impl Into<String>,
        kind: WindowKind,
        used_percent: f64,
        limited: bool,
        resets_at: Option<DateTime<Utc>>,
    ) -> Self {
        let used = if used_percent.is_finite() {
            used_percent.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let remaining = (100.0 - used).clamp(0.0, 100.0);
        Self {
            id: id.into(),
            label: label.into(),
            group: None,
            kind,
            remaining_percent: remaining,
            used_percent: used,
            limited,
            resets_at,
            detail: None,
        }
    }

    /// Construct a window from a remaining percentage (`0.0..=100.0`).
    pub fn from_remaining_percent(
        id: impl Into<String>,
        label: impl Into<String>,
        kind: WindowKind,
        remaining_percent: f64,
        limited: bool,
        resets_at: Option<DateTime<Utc>>,
    ) -> Self {
        let remaining = if remaining_percent.is_finite() {
            remaining_percent.clamp(0.0, 100.0)
        } else {
            0.0
        };
        let used = (100.0 - remaining).clamp(0.0, 100.0);
        Self {
            id: id.into(),
            label: label.into(),
            group: None,
            kind,
            remaining_percent: remaining,
            used_percent: used,
            limited,
            resets_at,
            detail: None,
        }
    }
}

/// Monetary spend budget rule (e.g. OpenCode Console policy budget or xAI monthly cap).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BudgetInfo {
    /// Rule or budget identifier.
    pub id: String,
    /// Human-readable budget label.
    pub label: String,
    /// Dollars spent in the current cycle.
    pub spent_usd: f64,
    /// Dollar cap for the cycle.
    pub limit_usd: f64,
    /// Remaining dollars in the cycle.
    pub remaining_usd: f64,
    /// When the budget resets, if known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<DateTime<Utc>>,
}

/// Prepaid or pay-as-you-go account balance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BalanceInfo {
    /// Billing mode description (e.g. `"prepaid"`, `"pay-as-you-go"`).
    pub mode: String,
    /// Current balance in USD.
    pub balance_usd: f64,
    /// Spendable available balance in USD, if distinct.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub available_usd: Option<f64>,
    /// Credit limit in USD, if applicable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_limit_usd: Option<f64>,
}

/// High-level fetch outcome for a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderStatus {
    /// Usage data was fetched successfully.
    Ok,
    /// No credentials or CLI binary were found for this provider.
    NotConfigured,
    /// Stored credentials exist but have expired or were rejected with 401.
    TokenExpired,
    /// Request or parsing failed.
    Error,
}

/// Full usage report returned for a single provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderReport {
    /// Which provider this report represents.
    pub provider: ProviderId,
    /// Outcome status.
    pub status: ProviderStatus,
    /// Non-secret description of where credentials/data came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// Plan or workspace label, if reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    /// Normalized quota windows (hourly, 5h, weekly, monthly, budgets).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<UsageWindow>,
    /// Monetary budget rules.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub budgets: Vec<BudgetInfo>,
    /// Prepaid or credit balance, if available.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub balance: Option<BalanceInfo>,
    /// Supplementary non-error notes (e.g. reset credits, product usage breakdown).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// Human-readable error or remediation hint when `status != Ok`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Sanitized raw provider JSON, when `FetchConfig::include_raw` is enabled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw: Option<serde_json::Value>,
    /// UTC timestamp when this report was produced.
    pub fetched_at: DateTime<Utc>,
}

impl ProviderReport {
    /// Start an `Ok` report for a provider.
    pub fn ok(provider: ProviderId, source: impl Into<String>) -> Self {
        Self {
            provider,
            status: ProviderStatus::Ok,
            source: Some(source.into()),
            plan: None,
            windows: Vec::new(),
            budgets: Vec::new(),
            balance: None,
            notes: Vec::new(),
            error: None,
            raw: None,
            fetched_at: Utc::now(),
        }
    }

    /// Construct a `NotConfigured` report.
    pub fn not_configured(provider: ProviderId, message: impl Into<String>) -> Self {
        Self {
            provider,
            status: ProviderStatus::NotConfigured,
            source: None,
            plan: None,
            windows: Vec::new(),
            budgets: Vec::new(),
            balance: None,
            notes: Vec::new(),
            error: Some(message.into()),
            raw: None,
            fetched_at: Utc::now(),
        }
    }

    /// Construct a `TokenExpired` report.
    pub fn token_expired(
        provider: ProviderId,
        source: Option<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            provider,
            status: ProviderStatus::TokenExpired,
            source,
            plan: None,
            windows: Vec::new(),
            budgets: Vec::new(),
            balance: None,
            notes: Vec::new(),
            error: Some(message.into()),
            raw: None,
            fetched_at: Utc::now(),
        }
    }

    /// Construct an `Error` report.
    pub fn error(provider: ProviderId, source: Option<String>, message: impl Into<String>) -> Self {
        Self {
            provider,
            status: ProviderStatus::Error,
            source,
            plan: None,
            windows: Vec::new(),
            budgets: Vec::new(),
            balance: None,
            notes: Vec::new(),
            error: Some(message.into()),
            raw: None,
            fetched_at: Utc::now(),
        }
    }
}

/// Configuration controlling timeouts, credential paths, and endpoint overrides.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct FetchConfig {
    /// Per-provider HTTP/CLI timeout.
    pub timeout: Duration,
    /// Optional explicit path to OpenCode's `opencode.db`.
    pub opencode_db_path: Option<PathBuf>,
    /// Optional explicit path to Codex's `auth.json`.
    pub codex_auth_path: Option<PathBuf>,
    /// Optional explicit path to Grok CLI's `auth.json`.
    pub grok_auth_path: Option<PathBuf>,
    /// Optional explicit path to the `agy` binary.
    pub agy_bin: Option<PathBuf>,
    /// Optional explicit path to the `opencode` binary.
    pub opencode_bin: Option<PathBuf>,
    /// Optional override for OpenCode origin (e.g. mock server in tests).
    pub opencode_origin_override: Option<String>,
    /// Optional override for OpenCode Console base URL (e.g. mock server in tests).
    pub opencode_console_base_override: Option<String>,
    /// Optional override for OpenAI usage URL (e.g. mock server in tests).
    pub openai_usage_url_override: Option<String>,
    /// Optional override for xAI subscription billing URL (e.g. mock server in tests).
    pub xai_billing_url_override: Option<String>,
    /// Optional override for xAI management API base URL (e.g. mock server in tests).
    pub xai_management_base_override: Option<String>,
    /// Disable reading process environment variables (useful for isolated tests).
    pub skip_env: bool,
    /// Disable falling back to the local `opencode api` CLI (useful for isolated tests).
    pub skip_opencode_cli_fallback: bool,
    /// Include sanitized raw provider JSON in reports.
    pub include_raw: bool,
    /// Optional explicit path to Claude Code's `.credentials.json`.
    pub claude_credentials_path: Option<PathBuf>,
    /// Optional explicit path to Cursor's `auth.json`.
    pub cursor_auth_path: Option<PathBuf>,
    /// Optional explicit path to GitHub Copilot's `hosts.json`.
    pub copilot_hosts_path: Option<PathBuf>,
    /// Optional explicit path to the `gh` binary.
    pub gh_bin: Option<PathBuf>,
    /// Optional override for Claude usage URL (e.g. mock server in tests).
    pub claude_usage_url_override: Option<String>,
    /// Optional override for Cursor usage URL (e.g. mock server in tests).
    pub cursor_usage_url_override: Option<String>,
    /// Optional override for GitHub Copilot usage URL (e.g. mock server in tests).
    pub copilot_usage_url_override: Option<String>,
    /// Optional override for OpenRouter key URL (e.g. mock server in tests).
    pub openrouter_key_url_override: Option<String>,
    /// Optional override for DeepSeek balance URL (e.g. mock server in tests).
    pub deepseek_balance_url_override: Option<String>,
    /// Disable falling back to the `gh` CLI (useful for isolated tests).
    pub skip_gh_cli_fallback: bool,
}

impl Default for FetchConfig {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(15),
            opencode_db_path: None,
            codex_auth_path: None,
            grok_auth_path: None,
            agy_bin: None,
            opencode_bin: None,
            opencode_origin_override: None,
            opencode_console_base_override: None,
            openai_usage_url_override: None,
            xai_billing_url_override: None,
            xai_management_base_override: None,
            skip_env: false,
            skip_opencode_cli_fallback: false,
            include_raw: false,
            claude_credentials_path: None,
            cursor_auth_path: None,
            copilot_hosts_path: None,
            gh_bin: None,
            claude_usage_url_override: None,
            cursor_usage_url_override: None,
            copilot_usage_url_override: None,
            openrouter_key_url_override: None,
            deepseek_balance_url_override: None,
            skip_gh_cli_fallback: false,
        }
    }
}
