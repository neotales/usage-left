# usage-left CLI

Terminal binary for `usage-left`. Queries configured AI subscription providers concurrently — OpenCode Go, OpenCode Console, Gemini, OpenAI, xAI, Claude, Cursor, GitHub Copilot, OpenRouter, and DeepSeek (10 total) — and prints remaining quota bars, budgets, balances, and reset countdowns.

## Run

```bash
cargo run -p usage-left -- --help

# All providers, or targeted by positional argument / -p / --provider (--all shows not-configured too)
cargo run -p usage-left
cargo run -p usage-left -- gemini claude --all

# Formats: --format table|compact|json|jsonl|waybar|tmux|bar, plus --compact / --json shortcuts
cargo run -p usage-left -- --format waybar --bar-style blocks --bar-width 24 --warn-threshold 40 --crit-threshold 10

# JSON tooling: --json-compact (implies JSON), --unwrap (single provider), --raw (sanitized upstream JSON), --schema
cargo run -p usage-left -- gemini --json-compact
cargo run -p usage-left -- gemini --json --unwrap --raw
cargo run -p usage-left -- --schema

# Scalar extraction for scripts: --value remaining|used|reset|reset-iso|balance|status, --window <match>
cargo run -p usage-left -- cursor --value remaining --window monthly

# Watch mode (repeats until Ctrl+C; --format jsonl streams one envelope per tick)
cargo run -p usage-left -- --watch 60 --format jsonl
```

Credential environment variables include `OPENCODE_GO_API_KEY`, `OPENCODE_CONSOLE_TOKEN`, `OPENAI_CHATGPT_TOKEN`, `XAI_ACCESS_TOKEN`, `CLAUDE_CODE_OAUTH_TOKEN`, `CURSOR_ACCESS_TOKEN`, `GITHUB_COPILOT_TOKEN`, `OPENROUTER_API_KEY`, and `DEEPSEEK_API_KEY`; see the root README for the full list.

## License

MIT — see [../../LICENSE.md](../../LICENSE.md).
