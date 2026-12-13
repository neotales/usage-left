use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rusqlite::{Connection, OpenFlags};
use serde::Deserialize;

use crate::model::FetchConfig;
use crate::time::parse_epoch;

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
