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
| **Claude**         | `claude`           | `anthropic`, `claude-code` | 5-hour / weekly (incl. Opus/Sonnet) utilization windows, extra-usage budget, reset times | `CLAUDE_CODE_OAUTH_TOKEN`, `~/.claude/.credentials.json`, or OAuth entries in `opencode.db` (`anthropic`/`claude`) |
| **Cursor**         | `cursor`           | `cursor-ide`            | Billing-cycle plan usage % (auto/API split), included spend vs limit, on-demand spend | `CURSOR_ACCESS_TOKEN`, Cursor `auth.json`, or `opencode.db` (`cursor`)                                                |
| **GitHub Copilot** | `copilot`          | `github-copilot`, `gh-copilot` | Premium/chat/completions quota snapshots (`%` left, remaining/entitlement, unlimited notes), reset date | `GITHUB_COPILOT_TOKEN`, `github-copilot/hosts.json` / `apps.json`, or `gh auth token` fallback             |
| **OpenRouter**     | `openrouter`       | `open-router`, `or`     | API key credit limit/remaining, daily/weekly/monthly usage, disabled/free-tier flags | `OPENROUTER_API_KEY` or `opencode.db` (`openrouter`)                                                                   |
| **DeepSeek**       | `deepseek`         | `deep-seek`             | Prepaid balance (USD or other currency), granted/topped-up split, exhausted note      | `DEEPSEEK_API_KEY` or `opencode.db` (`deepseek`)                                                                       |

## Quick start

### Install prebuilt binary

Linux, macOS, and Windows Git Bash / MSYS2 / Cygwin:

```bash
curl -fsSL https://raw.githubusercontent.com/vaelworks/usage-left/dev/install.sh | bash
```

Windows PowerShell (5.1+) and PowerShell 7+ on Linux/macOS:

```powershell
irm https://raw.githubusercontent.com/vaelworks/usage-left/dev/install.ps1 | iex
```

Install script environment overrides:

| Variable                     | Purpose                                                                                      |
| ---------------------------- | -------------------------------------------------------------------------------------------- |
| `USAGE_LEFT_VERSION`         | Release tag to install (e.g. `v0.0.0-alpha.1`; default: read from `latest.txt`)              |
| `USAGE_LEFT_BIN_DIR`         | Direct bin directory (`<dir>/usage-left`; overrides `USAGE_LEFT_INSTALL_DIR` and `XDG_BIN_HOME`) |
| `USAGE_LEFT_INSTALL_DIR`     | Install prefix (`<dir>/bin/usage-left`; fallback when `USAGE_LEFT_BIN_DIR` is unset)         |
| `XDG_BIN_HOME`               | Fallback direct bin directory when `USAGE_LEFT_BIN_DIR` and `USAGE_LEFT_INSTALL_DIR` are unset (default: `~/.local/bin` on Linux/macOS, `~/AppData/Local/Programs/bin` on Windows) |
| `USAGE_LEFT_LIBC`            | Linux libc flavor (`glibc` or `musl`; auto-detected when unset)                              |
| `USAGE_LEFT_RELEASE_BASE`    | Override release download base URL (default: GitHub Releases for `vaelworks/usage-left`)     |
| `USAGE_LEFT_LATEST_URL`      | Override `latest.txt` URL                                                                    |
| `USAGE_LEFT_NO_MODIFY_PATH`  | Set to `1` to skip PATH hints (Unix) or User `Path` updates (Windows)                        |

### Build from source

```bash
cargo run -p usage-left
```

Install locally from a checkout:

```bash
cargo install --path apps/usage-left
```

## Usage

```bash
# Check all providers concurrently
usage-left

# Filter to specific providers (positional, -p/--provider, or --all to include not-configured)
usage-left gemini
usage-left -p opencode-go -p gemini -p openai
usage-left --all

# Compact one-line-per-provider view, or an explicit format
usage-left --compact
usage-left --format table|compact|json|jsonl|waybar|tmux|bar

# Machine-readable JSON output (for scripts, status bars, widgets)
usage-left --json
usage-left --json-compact                 # minified single-line JSON (implies --json)
usage-left gemini --json --unwrap         # flatten a single-provider envelope
usage-left --json --raw                   # include sanitized raw upstream JSON
usage-left --schema                       # print the JSON Schema for --json output

# Quota bars: style, width, and warn/critical thresholds (percent remaining)
usage-left --format bar --bar-style blocks --bar-width 24
usage-left --format waybar --warn-threshold 40 --crit-threshold 10

# Extract one scalar (remaining/used/reset/reset-iso/balance/status) for scripts
usage-left gemini --value remaining
usage-left cursor --value remaining --window monthly

# Display reset timestamps in UTC and disable ANSI styling
usage-left --utc --no-color

# Refresh every 60 seconds (JSONL streams one envelope per tick)
usage-left --watch 60
usage-left --watch 60 --format jsonl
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
| `CLAUDE_CODE_OAUTH_TOKEN` | Bearer token for Claude `api.anthropic.com/api/oauth/usage` (`ANTHROPIC_OAUTH_TOKEN` also accepted) |
| `CURSOR_ACCESS_TOKEN`    | Bearer token for Cursor `DashboardService/GetCurrentPeriodUsage`        |
| `GITHUB_COPILOT_TOKEN`   | Bearer token for `api.github.com/copilot_internal/user`                 |
| `OPENROUTER_API_KEY`     | API key for OpenRouter `GET /api/v1/key`                                 |
| `DEEPSEEK_API_KEY`       | API key for DeepSeek `GET /user/balance`                                 |
| `NO_COLOR`               | Disable ANSI colors in terminal output                                  |

## Safety & credential handling

- External credential files (`opencode.db`, `~/.codex/auth.json`, `~/.grok/auth.json`) are opened **read-only**. `usage-left` never mutates another tool's database or consumes its OAuth refresh tokens.
- Tokens and secrets are never printed to stdout, stderr, or JSON output.
- Gemini subscription checks invoke only the official `agy usage --json` binary.

## TODO

- **Omarchy/Quickshell bar plugin:** A native desktop bar widget/panel surfacing `usage-left` quotas in the Omarchy shell.
- **xAI OAuth refresh helper:** Safely refresh expired xAI SuperGrok OAuth tokens (today, expired tokens are reported as `TokenExpired`).
- **More providers:** Additional API credit providers (e.g. Z.ai).

## License

MIT — see [LICENSE.md](LICENSE.md).
