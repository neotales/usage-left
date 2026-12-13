# usage-left-core

Reusable Rust library for fetching and normalizing remaining subscription usage, rolling/weekly/monthly limits, budgets, balances, and reset timestamps across all 10 providers: OpenCode Go, OpenCode Console, Gemini (`agy`), OpenAI (ChatGPT/Codex), xAI (SuperGrok / Management API), Claude (Anthropic OAuth), Cursor, GitHub Copilot, OpenRouter, and DeepSeek.

Features include read-only credential discovery (`opencode.db`, `~/.codex/auth.json`, `~/.grok/auth.json`, Claude Code credentials, Cursor `auth.json`, GitHub Copilot `hosts.json`/`apps.json`, and environment variables such as `CLAUDE_CODE_OAUTH_TOKEN`, `CURSOR_ACCESS_TOKEN`, `GITHUB_COPILOT_TOKEN`, `OPENROUTER_API_KEY`, and `DEEPSEEK_API_KEY`), finite-number parsing that rejects `NaN`/`inf` wire values, and optional sanitized raw upstream JSON (`FetchConfig::include_raw`).

## Example

```rust,no_run
use usage_left_core::{FetchConfig, ProviderId, fetch_all};

#[tokio::main]
async fn main() {
    let mut config = FetchConfig::default();
    config.include_raw = false;
    let reports = fetch_all(&config, &[ProviderId::OpenCodeGo, ProviderId::Gemini, ProviderId::Claude]).await;
    for report in reports {
        println!("{}: {:?}", report.provider.display_name(), report.status);
    }
}
```

## License

MIT — see [../../LICENSE.md](../../LICENSE.md).
