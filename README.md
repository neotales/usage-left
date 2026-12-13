# usage-left

Check remaining subscription quotas, rolling/hourly/weekly/monthly limits, budgets, balances, and reset times across AI coding providers from one Rust CLI.

## Supported providers

| Provider           | ID                 | Aliases                 | What it reports                                                              | Credential / data source                                                                                             |
| ------------------ | ------------------ | ----------------------- | ---------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------- |
| **OpenCode Go**    | `opencode-go`      | `go`                    | 5-hour rolling, weekly, and monthly quota % left, rate-limit flag, reset time | `OPENCODE_GO_API_KEY`, `~/.local/share/opencode/opencode.db`, or `opencode api GET /api/experimental/usage/limits`  |
| **OpenCode Console** | `opencode-console` | `console`, `opencode`   | Active workspace budgets (spent/limit/reset) and prepaid/PAYG credit balance | `OPENCODE_CONSOLE_TOKEN` / `OPENCODE_API_KEY`, `opencode.db`, or `opencode api GET /api/experimental/usage/limits`   |
| **Gemini subs**    | `gemini`           | `agy`, `antigravity`    | 5-hour and weekly quota % left and reset time per model group                | Official `agy usage --json` CLI (never reads or replays consumer Google OAuth tokens)                                |
| **OpenAI subs**    | `openai`           | `chatgpt`, `codex`      | Plan tier, rolling 5-hour / weekly / model windows, credits, reset times     | `OPENAI_CHATGPT_TOKEN` / `OPENAI_ACCESS_TOKEN`, `~/.codex/auth.json`, or `opencode.db`                               |
| **xAI subs**       | `xai`              | `grok`, `supergrok`     | Subscription period usage %, product breakdown, caps, reset time, or prepaid balance | `XAI_ACCESS_TOKEN`, `~/.grok/auth.json`, `opencode.db`, or `XAI_MANAGEMENT_API_KEY` + `XAI_TEAM_ID`                  |

## Quick start

```bash
cargo run -p usage-left
```

Install locally:

```bash
cargo install --path apps/usage-left
```

## Usage

```bash
# Check all providers concurrently
usage-left

# Filter to specific providers
usage-left -p opencode-go -p gemini -p openai

# Compact one-line-per-provider view
usage-left --compact

# Machine-readable JSON output (for scripts, status bars, widgets)
usage-left --json

# Display reset timestamps in UTC and disable ANSI styling
usage-left --utc --no-color

# Refresh every 60 seconds
usage-left --watch 60
```

## Environment variables

| Variable                 | Purpose                                                                 |
| ------------------------ | ----------------------------------------------------------------------- |
| `OPENCODE_GO_API_KEY`    | Direct API key for OpenCode Go (`GET https://opencode.ai/zen/go/v1/usage`) |
| `OPENCODE_CONSOLE_TOKEN` | Bearer token for OpenCode Console (`OPENCODE_API_KEY` also accepted)    |
| `OPENCODE_ORG_ID`        | Optional workspace/org ID sent as `x-org-id` / `x-opencode-org-id`      |
| `OPENCODE_CONSOLE_URL`   | Override OpenCode Console base URL (default `https://opencode.ai/console`) |
| `OPENAI_CHATGPT_TOKEN`   | Bearer token for `chatgpt.com/backend-api/wham/usage` (`OPENAI_ACCESS_TOKEN` also accepted) |
| `OPENAI_ACCOUNT_ID`      | Optional `ChatGPT-Account-Id` header value                              |
| `XAI_ACCESS_TOKEN`       | Bearer token for `cli-chat-proxy.grok.com/v1/billing?format=credits`    |
| `XAI_MANAGEMENT_API_KEY` | Optional xAI Management API key for prepaid balance fallback            |
| `XAI_TEAM_ID`            | Team ID paired with `XAI_MANAGEMENT_API_KEY`                            |
| `AGY_BIN`                | Override path to the `agy` binary                                       |
| `OPENCODE_BIN`           | Override path to the `opencode` binary                                  |
| `NO_COLOR`               | Disable ANSI colors in terminal output                                  |

## Safety & credential handling

- External credential files (`opencode.db`, `~/.codex/auth.json`, `~/.grok/auth.json`) are opened **read-only**. `usage-left` never mutates another tool's database or consumes its OAuth refresh tokens.
- Tokens and secrets are never printed to stdout, stderr, or JSON output.
- Gemini subscription checks invoke only the official `agy usage --json` binary.

## License

MIT — see [LICENSE.md](LICENSE.md).
