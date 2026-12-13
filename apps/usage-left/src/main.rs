mod render;

use std::env;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use chrono::Utc;
use clap::Parser;
use serde::Serialize;
use usage_left_core::{FetchConfig, ProviderId, ProviderReport, ProviderStatus, fetch_all};

use crate::render::{RenderOptions, render_reports};

#[derive(Debug, Parser)]
#[command(
    name = "usage-left",
    version,
    about = "Inspect remaining AI subscription quotas, rolling/weekly limits, balances, and reset times"
)]
struct Cli {
    /// Providers to query (repeatable; defaults to all providers).
    /// Accepts: opencode-go (go), opencode-console (console), gemini (agy), openai (chatgpt/codex), xai (grok).
    #[arg(short = 'p', long = "provider", value_name = "PROVIDER")]
    providers: Vec<ProviderId>,

    /// Output normalized JSON instead of a terminal table.
    #[arg(long)]
    json: bool,

    /// Render a compact single-line summary per provider.
    #[arg(long, conflicts_with = "json")]
    compact: bool,

    /// Display reset timestamps in UTC instead of local time.
    #[arg(long)]
    utc: bool,

    /// Disable ANSI color codes (also respected via `NO_COLOR`).
    #[arg(long)]
    no_color: bool,

    /// Show where each provider's credentials or data were read from.
    #[arg(long)]
    show_source: bool,

    /// Exit with a non-zero status if any requested provider fails or is unconfigured.
    #[arg(long)]
    strict: bool,

    /// Per-provider network/CLI timeout in seconds.
    #[arg(long, default_value_t = 15, value_name = "SECS")]
    timeout: u64,

    /// Refresh every N seconds until interrupted.
    #[arg(long, value_name = "SECS")]
    watch: Option<u64>,

    /// Explicit path to OpenCode's opencode.db SQLite database.
    #[arg(long, value_name = "PATH")]
    opencode_db: Option<PathBuf>,

    /// Explicit path to Codex CLI's auth.json file.
    #[arg(long, value_name = "PATH")]
    codex_auth: Option<PathBuf>,

    /// Explicit path to Grok CLI's auth.json file.
    #[arg(long, value_name = "PATH")]
    grok_auth: Option<PathBuf>,

    /// Explicit path to the `agy` CLI binary.
    #[arg(long, value_name = "PATH")]
    agy_bin: Option<PathBuf>,

    /// Explicit path to the `opencode` CLI binary.
    #[arg(long, value_name = "PATH")]
    opencode_bin: Option<PathBuf>,
}

#[derive(Debug, Serialize)]
struct JsonOutput<'a> {
    fetched_at: chrono::DateTime<Utc>,
    providers: &'a [ProviderReport],
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    let selected = dedupe_providers(&cli.providers);
    let config = FetchConfig {
        timeout: Duration::from_secs(cli.timeout.max(1)),
        opencode_db_path: cli.opencode_db,
        codex_auth_path: cli.codex_auth,
        grok_auth_path: cli.grok_auth,
        agy_bin: cli.agy_bin,
        opencode_bin: cli.opencode_bin,
        ..FetchConfig::default()
    };

    let use_color =
        !cli.no_color && env::var_os("NO_COLOR").is_none() && io::stdout().is_terminal();
    let render_opts = RenderOptions {
        color: use_color,
        utc: cli.utc,
        compact: cli.compact,
        show_source: cli.show_source,
    };

    if let Some(interval_secs) = cli.watch {
        let interval = Duration::from_secs(interval_secs.max(1));
        loop {
            let reports = fetch_all(&config, &selected).await;
            let now = Utc::now();
            if use_color && !cli.json {
                print!("\x1b[2J\x1b[H");
            }
            if let Err(err) = write_output(&reports, now, cli.json, render_opts) {
                eprintln!("usage-left: failed to write output: {err}");
                return ExitCode::FAILURE;
            }
            let _ = io::stdout().flush();
            tokio::select! {
                () = tokio::time::sleep(interval) => {}
                _ = tokio::signal::ctrl_c() => return ExitCode::SUCCESS,
            }
        }
    }

    let reports = fetch_all(&config, &selected).await;
    let now = Utc::now();

    if let Err(err) = write_output(&reports, now, cli.json, render_opts) {
        eprintln!("usage-left: failed to write output: {err}");
        return ExitCode::FAILURE;
    }

    let all_ok = reports.iter().all(|r| r.status == ProviderStatus::Ok);
    let any_ok = reports.iter().any(|r| r.status == ProviderStatus::Ok);

    if (cli.strict && !all_ok) || !any_ok {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn write_output(
    reports: &[ProviderReport],
    now: chrono::DateTime<Utc>,
    json: bool,
    render_opts: RenderOptions,
) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    if json {
        let payload = JsonOutput {
            fetched_at: now,
            providers: reports,
        };
        let rendered = serde_json::to_string_pretty(&payload)
            .map_err(|e| io::Error::other(format!("JSON serialization failed: {e}")))?;
        writeln!(stdout, "{rendered}")
    } else {
        let rendered = render_reports(reports, now, render_opts);
        write!(stdout, "{rendered}")
    }
}

fn dedupe_providers(requested: &[ProviderId]) -> Vec<ProviderId> {
    if requested.is_empty() {
        return ProviderId::ALL.to_vec();
    }
    let mut out = Vec::with_capacity(requested.len());
    for &p in requested {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}
