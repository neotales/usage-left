# usage-left Agents Guide

`usage-left` is a Neotales Rust workspace for checking remaining subscription quotas, rolling/weekly/monthly limits, budgets, balances, and reset times across AI coding providers.

## Layout

- `apps/usage-left/` — CLI binary (`usage-left`) and terminal/JSON renderer.
- `crates/usage-left-core/` — reusable async library for credential discovery, HTTP/CLI provider fetchers, response normalization, and reset-time formatting.
- `.github/workflows/ci.yml` — runs `fmt`, `clippy --all-targets --all-features -- -D warnings`, `test`, `doc`, and MSRV (`1.100`) checks on every branch.

## Standards & Safety Rules

- **Default branch:** `dev`. Never create `main` or `master`.
- **Toolchain & MSRV:** Rust `1.100.0` (`rust-toolchain.toml`), `edition = "2024"`, `rust-version = "1.100"`.
- **Safety:** `unsafe_code = "forbid"` workspace-wide. Never print, log, or embed secrets or auth tokens in errors, tests, or output.
- **Read-only credential stores:** Never mutate `~/.local/share/opencode/opencode.db`, `~/.codex/auth.json`, or `~/.grok/auth.json`. Open SQLite databases strictly read-only.
- **Google ToS boundary:** For Gemini/Google AI subscriptions, invoke only the official `agy usage --json` binary. Never read, replay, or refresh consumer Google `oauth-personal` tokens against private endpoints.
- **Zero cyan:** Do not emit cyan ANSI colors or cyan hex/CSS colors anywhere in terminal or UI output.

## Verification

```bash
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
cargo doc --all-features --no-deps
```
