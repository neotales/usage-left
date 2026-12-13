# usage-left-core

Reusable Rust library for fetching and normalizing remaining subscription usage, rolling/weekly/monthly limits, budgets, balances, and reset timestamps across OpenCode Go, OpenCode Console, Gemini (`agy`), OpenAI (ChatGPT/Codex), and xAI (SuperGrok / Management API).

## Example

```rust,no_run
use usage_left_core::{FetchConfig, ProviderId, fetch_all};

#[tokio::main]
async fn main() {
    let config = FetchConfig::default();
    let reports = fetch_all(&config, &[ProviderId::OpenCodeGo, ProviderId::Gemini]).await;
    for report in reports {
        println!("{}: {:?}", report.provider.display_name(), report.status);
    }
}
```

## License

MIT — see [../../LICENSE.md](../../LICENSE.md).
