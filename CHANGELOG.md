# Changelog

All notable changes to `usage-left` are documented here.

## v0.0.0-alpha.0 (2026-12-13)

### Added

- Initial Rust workspace (`usage-left-core` library and `usage-left` CLI binary).
- Provider fetchers for OpenCode Go, OpenCode Console, Gemini subscriptions (via official `agy usage --json`), OpenAI subscriptions (`chatgpt.com/backend-api/wham/usage`), and xAI subscriptions (`cli-chat-proxy.grok.com/v1/billing` with optional `management-api.x.ai` fallback).
- Rolling (hourly / 5-hour), weekly, monthly, and budget limit reporting with reset countdowns and timestamps.
- Human-readable terminal view, compact single-line mode, JSON output, provider filtering, and watch mode.
- Cross-platform install scripts (`install.sh`, `install.ps1`) with environment-variable overrides, SHA-256 verification, and `latest.txt` resolution.
- Multi-OS/architecture binary release workflow covering Linux (`amd64`/`amd32`/`arm32`/`arm64`), Windows (`amd64`/`amd32`/`arm64`), and macOS (`amd64`/`arm64`).
