# Changelog

All notable changes to `usage-left` are documented here.

## v0.0.0-alpha.1 (2026-12-13)

### Changed (Breaking / Public Surface)

- `usage_left_core::FetchConfig` is now `#[non_exhaustive]` and gained 11 fields (`include_raw`, provider auth paths, URL overrides, `skip_gh_cli_fallback`); construct it via `FetchConfig::default()` and mutate fields rather than struct literals.
- `usage_left_core::ProviderId` gained 5 variants (`Claude`, `Cursor`, `Copilot`, `OpenRouter`, `DeepSeek`); exhaustive matches on `ProviderId` must handle the new variants.
- `usage_left_core::ProviderReport` gained `pub raw: Option<serde_json::Value>` (sanitized raw upstream JSON, populated when `FetchConfig::include_raw` is enabled).
- JSON output envelope now includes `"schema_version": "1"`.
- Default CLI runs with no explicit provider target hide `NotConfigured` providers unless `--all` is passed (or all providers are `NotConfigured`).

### Added

- Provider fetchers for Claude / Anthropic subscriptions (`api.anthropic.com/api/oauth/usage`), Cursor (`DashboardService/GetCurrentPeriodUsage`), GitHub Copilot (`copilot_internal/user`, with `gh auth token` fallback), OpenRouter API keys, and DeepSeek API prepaid balances — 10 providers total alongside OpenCode Go, OpenCode Console, Gemini, OpenAI, and xAI.
- Output formats `--format` (`table`, `compact`, `json`, `jsonl`, `waybar`, `tmux`, `bar`), `--bar-style`, `--bar-width`, `--warn-threshold`, and `--crit-threshold` for terminal, Waybar, tmux, and compact bar rendering.
- `--json-compact` (implies JSON), `--unwrap` (single-provider JSON envelope), `--raw` (sanitized raw upstream JSON), `--schema` (JSON Schema for `--json` output, covering both the standard and `--unwrap` shapes), and `--jsonl` streaming in `--watch` mode.
- Single-provider targeting via positional arguments (e.g. `usage-left gemini`), `-p`/`--provider`, and `--all`; scalar extraction with `--value` and `--window` (e.g. `usage-left cursor --value remaining --window monthly`).

### Fixed

- `--watch` combined with `--value` now prints the value on every tick instead of exiting after the first fetch.
- Misrouted flags fail loudly: `--json-compact` with a non-JSON `--format`, and `--unwrap` / `--raw` without JSON output, are errors; `--value` conflicts with format flags and `--window` requires `--value`.
- Shared finite-number parsing (`json_f64`) rejects `"NaN"`/`"inf"` string values, and `UsageWindow` guards non-finite percents so `NaN` never propagates into JSON or terminal output.
- Copilot skips `null`/empty quota snapshots instead of reporting `0% left RATE LIMITED`, prefers the `github.com` host entry, and retries via `gh auth token` after stored tokens fail.
- Claude credential discovery only uses OAuth entries from `opencode.db`, never API keys.
- `sanitize_raw_json` drops additional identifier/auth keys (`organization_id`, `workspace_id`, `private_key`, `authorization`, `session`, …) while preserving harmless words like `keystone`.
- Colored non-bracketed bars dim the empty track; exhausted balance-only providers render red/`critical` in tmux/Waybar.
- DeepSeek non-USD balances format without `$` (e.g. `CNY 10.00`) and report `Balance unavailable` instead of erroring when `balance_infos` is empty and the account is unavailable; Claude `extra_usage` amounts are consistently treated as cents.

## v0.0.0-alpha.0 (2026-12-13)

### Added

- Initial Rust workspace (`usage-left-core` library and `usage-left` CLI binary).
- Provider fetchers for OpenCode Go, OpenCode Console, Gemini subscriptions (via official `agy usage --json`), OpenAI subscriptions (`chatgpt.com/backend-api/wham/usage`), and xAI subscriptions (`cli-chat-proxy.grok.com/v1/billing` with optional `management-api.x.ai` fallback).
- Rolling (hourly / 5-hour), weekly, monthly, and budget limit reporting with reset countdowns and timestamps.
- Human-readable terminal view, compact single-line mode, JSON output, provider filtering, and watch mode.
- Cross-platform install scripts (`install.sh`, `install.ps1`) with environment-variable overrides, SHA-256 verification, and `latest.txt` resolution.
- Multi-OS/architecture binary release workflow covering Linux (`amd64`/`amd32`/`arm32`/`arm64`), Windows (`amd64`/`amd32`/`arm64`), and macOS (`amd64`/`arm64`).
