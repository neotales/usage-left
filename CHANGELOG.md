# Changelog

All notable changes to `usage-left` are documented here.

## Unreleased

### Added

- Initial Rust workspace (`usage-left-core` library and `usage-left` CLI binary).
- Provider fetchers for OpenCode Go, OpenCode Console, Gemini subscriptions (via official `agy usage --json`), OpenAI subscriptions (`chatgpt.com/backend-api/wham/usage`), and xAI subscriptions (`cli-chat-proxy.grok.com/v1/billing` with optional `management-api.x.ai` fallback).
- Rolling (hourly / 5-hour), weekly, monthly, and budget limit reporting with reset countdowns and timestamps.
- Human-readable terminal view, compact single-line mode, JSON output, provider filtering, and watch mode.
