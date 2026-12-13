use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;

use crate::model::FetchConfig;
use crate::time::{parse_epoch, parse_timestamp_value};

/// Wrapper for secret tokens that never leaks its value through `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    /// Wrap a non-empty secret string.
    pub fn new(value: impl Into<String>) -> Option<Self> {
        let s = value.into();
        let trimmed = s.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(Self(trimmed.to_owned()))
        }
    }

    /// Borrow the underlying secret string for constructing an `Authorization` header.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

/// A credential record discovered from OpenCode's read-only SQLite store.
#[derive(Debug, Clone)]
pub struct OpenCodeCredential {
    /// Credential kind (`"oauth"` or `"key"`).
    pub kind: String,
    /// Bearer token (`access` for OAuth, `key` for API key).
    pub token: SecretString,
    /// Expiration timestamp if present (`expires` field).
    pub expires_at: Option<DateTime<Utc>>,
    /// Workspace/org ID (`metadata.orgID`), if present.
    pub org_id: Option<String>,
    /// Workspace/org display name (`metadata.orgName`), if present.
    pub org_name: Option<String>,
    /// Console server URL (`metadata.server`), if present.
    pub server: Option<String>,
    /// Provider-specific account ID (`metadata.accountID`), if present.
    pub account_id: Option<String>,
}

impl OpenCodeCredential {
    /// Returns true if an expiration timestamp is present and in the past.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }
}

/// Credential discovered for OpenAI / ChatGPT subscription usage.
#[derive(Debug, Clone)]
pub struct OpenAiCredential {
    /// Bearer token.
    pub token: SecretString,
    /// Optional `ChatGPT-Account-Id` header value.
    pub account_id: Option<String>,
    /// Optional expiration timestamp.
    pub expires_at: Option<DateTime<Utc>>,
    /// Non-secret source description.
    pub source: String,
}

impl OpenAiCredential {
    /// Returns true if the token has a known expiration timestamp in the past.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }
}

/// Credential discovered for xAI / SuperGrok subscription usage.
#[derive(Debug, Clone)]
pub struct XaiSubscriptionCredential {
    /// Bearer token for `cli-chat-proxy.grok.com`.
    pub token: SecretString,
    /// Optional expiration timestamp.
    pub expires_at: Option<DateTime<Utc>>,
    /// Non-secret source description.
    pub source: String,
}

impl XaiSubscriptionCredential {
    /// Returns true if the token has a known expiration timestamp in the past.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }
}

/// Credentials for xAI Management API prepaid balance fallback.
#[derive(Debug, Clone)]
pub struct XaiManagementCredential {
    /// Management API key (`XAI_MANAGEMENT_API_KEY`).
    pub api_key: SecretString,
    /// Team ID (`XAI_TEAM_ID`).
    pub team_id: String,
    /// Non-secret source description.
    pub source: String,
}

/// Credential discovered for Claude subscription usage.
#[derive(Debug, Clone)]
pub struct ClaudeCredential {
    /// Bearer token.
    pub token: SecretString,
    /// Optional expiration timestamp.
    pub expires_at: Option<DateTime<Utc>>,
    /// Non-secret source description.
    pub source: String,
}

impl ClaudeCredential {
    /// Returns true if the token has a known expiration timestamp in the past.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }
}

/// Credential discovered for Cursor subscription usage.
#[derive(Debug, Clone)]
pub struct CursorCredential {
    /// Bearer token.
    pub token: SecretString,
    /// Optional expiration timestamp.
    pub expires_at: Option<DateTime<Utc>>,
    /// Non-secret source description.
    pub source: String,
}

impl CursorCredential {
    /// Returns true if the token has a known expiration timestamp in the past.
    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at.is_some_and(|exp| exp <= now)
    }
}

/// Credential discovered for GitHub Copilot subscription usage.
#[derive(Debug, Clone)]
pub struct CopilotCredential {
    /// Bearer token.
    pub token: SecretString,
    /// Non-secret source description.
    pub source: String,
}

/// Generic API key credential (e.g. OpenRouter, DeepSeek).
#[derive(Debug, Clone)]
pub struct ApiKeyCredential {
    /// API key token.
    pub token: SecretString,
    /// Non-secret source description.
    pub source: String,
}

/// Read an environment variable unless `config.skip_env` is enabled.
pub fn env_var(config: &FetchConfig, name: &str) -> Option<String> {
    if config.skip_env {
        return None;
    }
    env::var(name).ok().and_then(|v| {
        let trimmed = v.trim();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed.to_owned())
        }
    })
}

/// Resolve candidate paths for OpenCode's `opencode.db`.
pub fn resolve_opencode_db_path(config: &FetchConfig) -> Option<PathBuf> {
    if let Some(explicit) = &config.opencode_db_path {
        return Some(explicit.clone());
    }
    if let Some(env_path) = env_var(config, "OPENCODE_DB_PATH") {
        return Some(PathBuf::from(env_path));
    }

    let mut candidates = Vec::new();
    if let Some(xdg) = env_var(config, "XDG_DATA_HOME") {
        candidates.push(PathBuf::from(xdg).join("opencode").join("opencode.db"));
    }
    if let Some(data_dir) = dirs::data_local_dir() {
        candidates.push(data_dir.join("opencode").join("opencode.db"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(
            home.join(".local")
                .join("share")
                .join("opencode")
                .join("opencode.db"),
        );
    }

    candidates.into_iter().find(|p| p.is_file())
}

/// Resolve path to `~/.codex/auth.json`.
pub fn resolve_codex_auth_path(config: &FetchConfig) -> Option<PathBuf> {
    if let Some(explicit) = &config.codex_auth_path {
        return Some(explicit.clone());
    }
    if let Some(codex_home) = env_var(config, "CODEX_HOME") {
        let p = PathBuf::from(codex_home).join("auth.json");
        if p.is_file() {
            return Some(p);
        }
    }
    dirs::home_dir()
        .map(|h| h.join(".codex").join("auth.json"))
        .filter(|p| p.is_file())
}

/// Resolve path to `~/.grok/auth.json`.
pub fn resolve_grok_auth_path(config: &FetchConfig) -> Option<PathBuf> {
    if let Some(explicit) = &config.grok_auth_path {
        return Some(explicit.clone());
    }
    if let Some(grok_home) = env_var(config, "GROK_HOME") {
        let p = PathBuf::from(grok_home).join("auth.json");
        if p.is_file() {
            return Some(p);
        }
    }
    dirs::home_dir()
        .map(|h| h.join(".grok").join("auth.json"))
        .filter(|p| p.is_file())
}

#[derive(Debug, Deserialize)]
struct RawOpenCodeCredential {
    #[serde(rename = "type", default)]
    kind: String,
    key: Option<String>,
    access: Option<String>,
    expires: Option<i64>,
    metadata: Option<RawOpenCodeMetadata>,
}

#[derive(Debug, Deserialize, Default)]
struct RawOpenCodeMetadata {
    #[serde(rename = "orgID")]
    org_id: Option<String>,
    #[serde(rename = "orgName")]
    org_name: Option<String>,
    server: Option<String>,
    #[serde(rename = "accountID")]
    account_id: Option<String>,
}

/// Read the active credential for `integration_id` from `opencode.db` strictly read-only.
pub fn read_opencode_credential(
    config: &FetchConfig,
    integration_id: &str,
) -> Option<OpenCodeCredential> {
    let db_path = resolve_opencode_db_path(config)?;
    read_opencode_credential_from_path(&db_path, integration_id)
}

/// Read the active credential for `integration_id` from a specific SQLite DB path read-only.
pub fn read_opencode_credential_from_path(
    db_path: &Path,
    integration_id: &str,
) -> Option<OpenCodeCredential> {
    if !db_path.is_file() {
        return None;
    }

    let conn = Connection::open_with_flags(
        db_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .ok()?;
    let _ = conn.busy_timeout(Duration::from_millis(500));
    let _ = conn.execute_batch("PRAGMA query_only = ON;");

    let mut stmt = conn
        .prepare(
            "SELECT value FROM credential \
             WHERE integration_id = ?1 \
             ORDER BY COALESCE(active, 0) DESC, time_updated DESC \
             LIMIT 1",
        )
        .ok()?;

    let raw_json: String = stmt.query_row([integration_id], |row| row.get(0)).ok()?;
    parse_opencode_credential_json(&raw_json)
}

fn parse_opencode_credential_json(raw_json: &str) -> Option<OpenCodeCredential> {
    let parsed: RawOpenCodeCredential = serde_json::from_str(raw_json).ok()?;
    let token_raw = match parsed.kind.as_str() {
        "oauth" => parsed.access.or(parsed.key),
        _ => parsed.key.or(parsed.access),
    }?;
    let token = SecretString::new(token_raw)?;
    let meta = parsed.metadata.unwrap_or_default();
    let expires_at = parsed.expires.and_then(parse_epoch);

    Some(OpenCodeCredential {
        kind: if parsed.kind.is_empty() {
            "unknown".to_owned()
        } else {
            parsed.kind
        },
        token,
        expires_at,
        org_id: meta.org_id,
        org_name: meta.org_name,
        server: meta.server,
        account_id: meta.account_id,
    })
}

#[derive(Debug, Deserialize)]
struct RawCodexAuth {
    tokens: Option<RawCodexTokens>,
    access_token: Option<String>,
    account_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RawCodexTokens {
    access_token: Option<String>,
    account_id: Option<String>,
}

/// Discover OpenAI/ChatGPT subscription credentials in priority order.
pub fn discover_openai_credentials(config: &FetchConfig) -> Vec<OpenAiCredential> {
    let mut found = Vec::new();

    if let Some(raw) =
        env_var(config, "OPENAI_CHATGPT_TOKEN").or_else(|| env_var(config, "OPENAI_ACCESS_TOKEN"))
        && let Some(token) = SecretString::new(raw)
    {
        let source_var = if env_var(config, "OPENAI_CHATGPT_TOKEN").is_some() {
            "env (OPENAI_CHATGPT_TOKEN)"
        } else {
            "env (OPENAI_ACCESS_TOKEN)"
        };
        found.push(OpenAiCredential {
            token,
            account_id: env_var(config, "OPENAI_ACCOUNT_ID"),
            expires_at: None,
            source: source_var.to_owned(),
        });
    }

    if let Some(codex_path) = resolve_codex_auth_path(config)
        && let Ok(content) = fs::read_to_string(&codex_path)
        && let Ok(parsed) = serde_json::from_str::<RawCodexAuth>(&content)
    {
        let (tok, acct) = if let Some(tokens) = parsed.tokens {
            (
                tokens.access_token.or(parsed.access_token),
                tokens.account_id.or(parsed.account_id),
            )
        } else {
            (parsed.access_token, parsed.account_id)
        };
        if let Some(token) = tok.and_then(SecretString::new) {
            found.push(OpenAiCredential {
                token,
                account_id: acct,
                expires_at: None,
                source: "codex auth.json".to_owned(),
            });
        }
    }

    if let Some(cred) = read_opencode_credential(config, "openai") {
        found.push(OpenAiCredential {
            token: cred.token,
            account_id: cred.account_id,
            expires_at: cred.expires_at,
            source: format!("opencode.db ({})", cred.kind),
        });
    }

    found
}

#[derive(Debug, Deserialize)]
struct RawGrokAuth {
    access_token: Option<String>,
    #[serde(rename = "accessToken")]
    access_token_camel: Option<String>,
    token: Option<String>,
    expires_at: Option<i64>,
    expires: Option<i64>,
    oauth: Option<RawGrokOAuth>,
}

#[derive(Debug, Deserialize)]
struct RawGrokOAuth {
    access_token: Option<String>,
    #[serde(rename = "accessToken")]
    access_token_camel: Option<String>,
    expires_at: Option<i64>,
    expires: Option<i64>,
}

/// Discover xAI SuperGrok / Grok Build subscription credentials in priority order.
pub fn discover_xai_subscription_credentials(
    config: &FetchConfig,
) -> Vec<XaiSubscriptionCredential> {
    let mut found = Vec::new();

    if let Some(raw) = env_var(config, "XAI_ACCESS_TOKEN")
        && let Some(token) = SecretString::new(raw)
    {
        found.push(XaiSubscriptionCredential {
            token,
            expires_at: None,
            source: "env (XAI_ACCESS_TOKEN)".to_owned(),
        });
    }

    if let Some(grok_path) = resolve_grok_auth_path(config)
        && let Ok(content) = fs::read_to_string(&grok_path)
        && let Ok(parsed) = serde_json::from_str::<RawGrokAuth>(&content)
    {
        let (tok, exp) = if let Some(oauth) = parsed.oauth {
            (
                oauth
                    .access_token
                    .or(oauth.access_token_camel)
                    .or(parsed.access_token)
                    .or(parsed.access_token_camel)
                    .or(parsed.token),
                oauth
                    .expires_at
                    .or(oauth.expires)
                    .or(parsed.expires_at)
                    .or(parsed.expires),
            )
        } else {
            (
                parsed
                    .access_token
                    .or(parsed.access_token_camel)
                    .or(parsed.token),
                parsed.expires_at.or(parsed.expires),
            )
        };
        if let Some(token) = tok.and_then(SecretString::new) {
            found.push(XaiSubscriptionCredential {
                token,
                expires_at: exp.and_then(parse_epoch),
                source: "grok auth.json".to_owned(),
            });
        }
    }

    if let Some(cred) = read_opencode_credential(config, "xai") {
        found.push(XaiSubscriptionCredential {
            token: cred.token,
            expires_at: cred.expires_at,
            source: format!("opencode.db ({})", cred.kind),
        });
    }

    found
}

/// Discover optional xAI Management API credentials (`XAI_MANAGEMENT_API_KEY` + `XAI_TEAM_ID`).
pub fn discover_xai_management_credential(config: &FetchConfig) -> Option<XaiManagementCredential> {
    let api_key = env_var(config, "XAI_MANAGEMENT_API_KEY").and_then(SecretString::new)?;
    let team_id = env_var(config, "XAI_TEAM_ID")?;
    Some(XaiManagementCredential {
        api_key,
        team_id,
        source: "env (XAI_MANAGEMENT_API_KEY)".to_owned(),
    })
}

/// Resolve path to `~/.claude/.credentials.json`.
pub fn resolve_claude_credentials_path(config: &FetchConfig) -> Option<PathBuf> {
    if let Some(explicit) = &config.claude_credentials_path {
        return Some(explicit.clone());
    }
    dirs::home_dir()
        .map(|h| h.join(".claude").join(".credentials.json"))
        .filter(|p| p.is_file())
}

/// Resolve path to Cursor's `auth.json`.
pub fn resolve_cursor_auth_path(config: &FetchConfig) -> Option<PathBuf> {
    if let Some(explicit) = &config.cursor_auth_path {
        return Some(explicit.clone());
    }
    let mut candidates = Vec::new();
    if let Some(cfg_dir) = dirs::config_dir() {
        candidates.push(cfg_dir.join("cursor").join("auth.json"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(home.join(".config").join("cursor").join("auth.json"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Resolve path to GitHub Copilot's `hosts.json`.
pub fn resolve_copilot_hosts_path(config: &FetchConfig) -> Option<PathBuf> {
    if let Some(explicit) = &config.copilot_hosts_path {
        return Some(explicit.clone());
    }
    let mut candidates = Vec::new();
    if let Some(cfg_dir) = dirs::config_dir() {
        candidates.push(cfg_dir.join("github-copilot").join("hosts.json"));
    }
    if let Some(home) = dirs::home_dir() {
        candidates.push(
            home.join(".config")
                .join("github-copilot")
                .join("hosts.json"),
        );
    }
    candidates.into_iter().find(|p| p.is_file())
}

fn read_json_file(path: &Path) -> Option<serde_json::Value> {
    let content = fs::read_to_string(path).ok()?;
    serde_json::from_str(&content).ok()
}

fn json_str<'a>(value: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(serde_json::Value::as_str))
}

fn json_expiry(value: &serde_json::Value, keys: &[&str]) -> Option<DateTime<Utc>> {
    keys.iter()
        .find_map(|key| value.get(*key).and_then(parse_timestamp_value))
}

fn find_oauth_token(value: &serde_json::Value) -> Option<String> {
    match value {
        serde_json::Value::Object(map) => {
            if let Some(token) = map.get("oauth_token").and_then(serde_json::Value::as_str)
                && !token.trim().is_empty()
            {
                return Some(token.to_owned());
            }
            if let Some(host) = map.get("github.com")
                && let Some(token) = find_oauth_token(host)
            {
                return Some(token);
            }
            map.values().find_map(find_oauth_token)
        }
        serde_json::Value::Array(items) => items.iter().find_map(find_oauth_token),
        _ => None,
    }
}

/// Discover Claude subscription credentials in priority order.
pub fn discover_claude_credentials(config: &FetchConfig) -> Vec<ClaudeCredential> {
    let mut found = Vec::new();

    for var_name in ["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_OAUTH_TOKEN"] {
        if let Some(raw) = env_var(config, var_name)
            && let Some(token) = SecretString::new(raw)
        {
            found.push(ClaudeCredential {
                token,
                expires_at: None,
                source: format!("env ({var_name})"),
            });
        }
    }

    if let Some(path) = resolve_claude_credentials_path(config)
        && let Some(parsed) = read_json_file(&path)
    {
        let (token_raw, expires_at) = if let Some(oauth) = parsed.get("claudeAiOauth") {
            let tok = json_str(oauth, &["accessToken", "access_token"])
                .or_else(|| json_str(&parsed, &["access_token", "accessToken"]));
            let exp = json_expiry(oauth, &["expiresAt", "expires_at", "expires"])
                .or_else(|| json_expiry(&parsed, &["expiresAt", "expires_at", "expires"]));
            (tok, exp)
        } else {
            (
                json_str(&parsed, &["access_token", "accessToken"]),
                json_expiry(&parsed, &["expiresAt", "expires_at", "expires"]),
            )
        };
        if let Some(token) = token_raw.and_then(SecretString::new) {
            found.push(ClaudeCredential {
                token,
                expires_at,
                source: "claude credentials.json".to_owned(),
            });
        }
    }

    for integration_id in ["anthropic", "claude"] {
        if let Some(cred) = read_opencode_credential(config, integration_id)
            && cred.kind.eq_ignore_ascii_case("oauth")
        {
            found.push(ClaudeCredential {
                token: cred.token,
                expires_at: cred.expires_at,
                source: format!("opencode.db ({})", cred.kind),
            });
        }
    }

    found
}

/// Discover Cursor subscription credentials in priority order.
pub fn discover_cursor_credentials(config: &FetchConfig) -> Vec<CursorCredential> {
    let mut found = Vec::new();

    if let Some(raw) = env_var(config, "CURSOR_ACCESS_TOKEN")
        && let Some(token) = SecretString::new(raw)
    {
        found.push(CursorCredential {
            token,
            expires_at: None,
            source: "env (CURSOR_ACCESS_TOKEN)".to_owned(),
        });
    }

    if let Some(path) = resolve_cursor_auth_path(config)
        && let Some(parsed) = read_json_file(&path)
        && let Some(token) =
            json_str(&parsed, &["accessToken", "access_token"]).and_then(SecretString::new)
    {
        found.push(CursorCredential {
            token,
            expires_at: json_expiry(&parsed, &["expiresAt", "expires_at", "expires"]),
            source: "cursor auth.json".to_owned(),
        });
    }

    if let Some(cred) = read_opencode_credential(config, "cursor") {
        found.push(CursorCredential {
            token: cred.token,
            expires_at: cred.expires_at,
            source: format!("opencode.db ({})", cred.kind),
        });
    }

    found
}

/// Discover GitHub Copilot subscription credentials in priority order.
pub fn discover_copilot_credentials(config: &FetchConfig) -> Vec<CopilotCredential> {
    let mut found = Vec::new();

    if let Some(raw) = env_var(config, "GITHUB_COPILOT_TOKEN")
        && let Some(token) = SecretString::new(raw)
    {
        found.push(CopilotCredential {
            token,
            source: "env (GITHUB_COPILOT_TOKEN)".to_owned(),
        });
    }

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(hosts) = resolve_copilot_hosts_path(config) {
        candidates.push(hosts.clone());
        if let Some(apps) = hosts.parent().map(|parent| parent.join("apps.json")) {
            candidates.push(apps);
        }
    } else {
        if let Some(cfg_dir) = dirs::config_dir() {
            let dir = cfg_dir.join("github-copilot");
            candidates.push(dir.join("hosts.json"));
            candidates.push(dir.join("apps.json"));
        }
        if let Some(home) = dirs::home_dir() {
            let dir = home.join(".config").join("github-copilot");
            candidates.push(dir.join("hosts.json"));
            candidates.push(dir.join("apps.json"));
        }
    }
    let mut seen_paths: Vec<PathBuf> = Vec::new();
    for path in candidates {
        if seen_paths.contains(&path) {
            continue;
        }
        seen_paths.push(path.clone());
        if let Some(parsed) = read_json_file(&path)
            && let Some(token) = find_oauth_token(&parsed).and_then(SecretString::new)
        {
            let file_label = path.file_name().map_or_else(
                || "hosts.json".to_owned(),
                |n| n.to_string_lossy().into_owned(),
            );
            found.push(CopilotCredential {
                token,
                source: format!("github-copilot {file_label}"),
            });
        }
    }

    found
}

fn discover_api_key_credentials(
    config: &FetchConfig,
    env_name: &str,
    integration_id: &str,
) -> Vec<ApiKeyCredential> {
    let mut found = Vec::new();

    if let Some(raw) = env_var(config, env_name)
        && let Some(token) = SecretString::new(raw)
    {
        found.push(ApiKeyCredential {
            token,
            source: format!("env ({env_name})"),
        });
    }

    if let Some(cred) = read_opencode_credential(config, integration_id) {
        found.push(ApiKeyCredential {
            token: cred.token,
            source: format!("opencode.db ({})", cred.kind),
        });
    }

    found
}

/// Discover OpenRouter API key credentials in priority order.
pub fn discover_openrouter_credentials(config: &FetchConfig) -> Vec<ApiKeyCredential> {
    discover_api_key_credentials(config, "OPENROUTER_API_KEY", "openrouter")
}

/// Discover DeepSeek API key credentials in priority order.
pub fn discover_deepseek_credentials(config: &FetchConfig) -> Vec<ApiKeyCredential> {
    discover_api_key_credentials(config, "DEEPSEEK_API_KEY", "deepseek")
}
