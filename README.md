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

### Install prebuilt binary

Linux, macOS, and Windows Git Bash / MSYS2 / Cygwin:

```bash
curl -fsSL https://raw.githubusercontent.com/neotales/usage-left/dev/install.sh | bash
```

Windows PowerShell (5.1+) and PowerShell 7+ on Linux/macOS:

```powershell
irm https://raw.githubusercontent.com/neotales/usage-left/dev/install.ps1 | iex
```

Install script environment overrides:

| Variable                     | Purpose                                                                                      |
| ---------------------------- | -------------------------------------------------------------------------------------------- |
| `USAGE_LEFT_VERSION`         | Release tag to install (e.g. `v0.0.0-alpha.0`; default: read from `latest.txt`)              |
| `USAGE_LEFT_INSTALL_DIR`     | Install prefix (`<dir>/bin/usage-left`; default: `~/.local` on Unix, `$HOME\.usage-left` on Windows) |
| `USAGE_LEFT_LIBC`            | Linux libc flavor (`glibc` or `musl`; auto-detected when unset)                              |
| `USAGE_LEFT_RELEASE_BASE`    | Override release download base URL (default: GitHub Releases for `neotales/usage-left`)      |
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

## TODO

- **Bars:** Configurable progress bar styles/widths, tmux/prompt segments, Waybar JSON output, and desktop bar widgets (e.g. Omarchy/Quickshell).
- **JSON:** Versioned JSON schema, `--json-compact`, streaming NDJSON (`--jsonl`) in `--watch` mode, and redacted `--raw` inspection (base `--json` is already available).
- **Other providers:** Claude / Anthropic subscriptions, Cursor, GitHub Copilot, and additional API credit providers (OpenRouter, DeepSeek, Z.ai).
- **Targeting a single provider:** Positional shorthand (e.g. `usage-left gemini`) and single-value output for scripts alongside `-p`/`--provider`.

## License

MIT — see [LICENSE.md](LICENSE.md).
