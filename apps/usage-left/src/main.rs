mod render;
mod schema;

use std::env;
use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use chrono::Utc;
use clap::{Parser, ValueEnum};
use serde::Serialize;
use usage_left_core::{FetchConfig, ProviderId, ProviderReport, ProviderStatus, fetch_all};

use crate::render::{
    BarStyle, RenderOptions, ValueKind, extract_value, render_bar, render_reports, render_tmux,
    render_waybar,
};
use crate::schema::schema_json;

/// Output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum OutputFormat {
    /// Full terminal table.
    Table,
    /// Compact one-line-per-provider summary.
    Compact,
    /// JSON envelope.
    Json,
    /// JSON Lines (one envelope per line).
    Jsonl,
    /// Waybar JSON.
    Waybar,
    /// tmux status segment.
    Tmux,
    /// Compact bar lines.
    Bar,
}

#[derive(Debug, Parser)]
#[command(
    name = "usage-left",
    version,
    about = "Inspect remaining AI subscription quotas, rolling/weekly limits, balances, and reset times"
)]
struct Cli {
    /// Providers to query by positional argument.
    /// Accepts: opencode-go (go), opencode-console (console, opencode), gemini (agy/antigravity), openai (chatgpt/codex), xai (grok/supergrok), claude (anthropic), cursor, copilot (github-copilot), openrouter, deepseek.
    #[arg(value_name = "PROVIDER", num_args = 0..)]
    positional: Vec<ProviderId>,

    /// Providers to query (repeatable; defaults to all providers).
    /// Accepts: opencode-go (go), opencode-console (console, opencode), gemini (agy/antigravity), openai (chatgpt/codex), xai (grok/supergrok), claude (anthropic), cursor, copilot (github-copilot), openrouter, deepseek.
    #[arg(short = 'p', long = "provider", value_name = "PROVIDER")]
    providers: Vec<ProviderId>,

    /// Show all providers, including not-configured ones, when none are targeted.
    #[arg(short = 'a', long)]
    all: bool,

    /// Output format.
    #[arg(long, value_name = "FORMAT", conflicts_with_all = ["json", "compact"])]
    format: Option<OutputFormat>,

    /// Output normalized JSON instead of a terminal table.
    #[arg(long, conflicts_with = "compact")]
    json: bool,

    /// Emit minified single-line JSON.
    #[arg(long)]
    json_compact: bool,

    /// Flatten a single-provider JSON envelope.
    #[arg(long)]
    unwrap: bool,

    /// Include sanitized raw upstream JSON in JSON output.
    #[arg(long)]
    raw: bool,

    /// Print the JSON Schema for `--json` output and exit.
    #[arg(long)]
    schema: bool,

    /// Render a compact single-line summary per provider.
    #[arg(long, conflicts_with = "json")]
    compact: bool,

    /// Extract a scalar value for a single targeted provider.
    #[arg(
        long,
        value_name = "VALUE",
        conflicts_with_all = ["format", "json", "compact", "json_compact", "unwrap", "raw"]
    )]
    value: Option<ValueKind>,

    /// Window filter for `--value` (case-insensitive substring).
    #[arg(long, value_name = "MATCH", requires = "value")]
    window: Option<String>,

    /// Quota bar width (clamped to 4..=64).
    #[arg(long, default_value_t = 16, value_name = "N")]
    bar_width: usize,

    /// Quota bar style.
    #[arg(long, default_value = "ascii", value_name = "STYLE")]
    bar_style: BarStyle,

    /// Percentage below which a window is shown as warning.
    #[arg(long, default_value_t = 50.0, value_name = "PCT")]
    warn_threshold: f64,

    /// Percentage below which a window is shown as critical.
    #[arg(long, default_value_t = 15.0, value_name = "PCT")]
    crit_threshold: f64,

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

    /// Explicit path to Claude Code's credentials file.
    #[arg(long, value_name = "PATH")]
    claude_credentials: Option<PathBuf>,

    /// Explicit path to Cursor's auth.json file.
    #[arg(long, value_name = "PATH")]
    cursor_auth: Option<PathBuf>,

    /// Explicit path to GitHub Copilot's hosts.json file.
    #[arg(long, value_name = "PATH")]
    copilot_hosts: Option<PathBuf>,

    /// Explicit path to the `gh` binary.
    #[arg(long, value_name = "PATH")]
    gh_bin: Option<PathBuf>,
}

impl Cli {
    fn effective_format(&self) -> OutputFormat {
        if self.json {
            OutputFormat::Json
        } else if self.json_compact {
            match self.format {
                Some(OutputFormat::Jsonl) => OutputFormat::Jsonl,
                _ => OutputFormat::Json,
            }
        } else if self.compact {
            OutputFormat::Compact
        } else {
            self.format.unwrap_or(OutputFormat::Table)
        }
    }

    fn targeted(&self) -> Vec<ProviderId> {
        let mut merged = self.positional.clone();
        merged.extend(self.providers.iter().copied());
        dedupe_list(&merged)
    }
}

fn dedupe_list(requested: &[ProviderId]) -> Vec<ProviderId> {
    let mut out = Vec::with_capacity(requested.len());
    for &p in requested {
        if !out.contains(&p) {
            out.push(p);
        }
    }
    out
}

#[derive(Debug, Serialize)]
struct JsonOutput<'a> {
    schema_version: &'static str,
    fetched_at: chrono::DateTime<Utc>,
    providers: &'a [ProviderReport],
}

struct OutputOptions {
    format: OutputFormat,
    json_compact: bool,
    unwrap: bool,
    watching: bool,
}

fn envelope_json(
    reports: &[ProviderReport],
    now: chrono::DateTime<Utc>,
    opts: &OutputOptions,
    pretty: bool,
) -> Result<String, serde_json::Error> {
    if opts.unwrap {
        // Caller guarantees exactly one report.
        if let Some(report) = reports.first() {
            let mut map = serde_json::Map::new();
            map.insert(
                "schema_version".to_owned(),
                serde_json::Value::String("1".to_owned()),
            );
            map.insert("fetched_at".to_owned(), serde_json::to_value(now)?);
            let report_value = serde_json::to_value(report)?;
            if let serde_json::Value::Object(obj) = report_value {
                for (k, v) in obj {
                    if k == "fetched_at" {
                        continue;
                    }
                    map.insert(k, v);
                }
            }
            let value = serde_json::Value::Object(map);
            return if pretty {
                serde_json::to_string_pretty(&value)
            } else {
                serde_json::to_string(&value)
            };
        }
    }
    let payload = JsonOutput {
        schema_version: "1",
        fetched_at: now,
        providers: reports,
    };
    if pretty {
        serde_json::to_string_pretty(&payload)
    } else {
        serde_json::to_string(&payload)
    }
}

fn is_single_line(opts: &OutputOptions) -> bool {
    opts.format == OutputFormat::Jsonl
        || opts.json_compact
        || (opts.watching && opts.format == OutputFormat::Json)
}

fn render_output(
    reports: &[ProviderReport],
    now: chrono::DateTime<Utc>,
    render_opts: RenderOptions,
    output_opts: &OutputOptions,
) -> Result<String, String> {
    match output_opts.format {
        OutputFormat::Json | OutputFormat::Jsonl => {
            let pretty = !is_single_line(output_opts);
            envelope_json(reports, now, output_opts, pretty)
                .map_err(|e| format!("JSON serialization failed: {e}"))
        }
        OutputFormat::Waybar => Ok(render_waybar(reports, now, render_opts)),
        OutputFormat::Tmux => Ok(format!(
            "{}\n",
            render_tmux(reports, now, render_opts).trim_end()
        )),
        OutputFormat::Bar => Ok(render_bar(reports, now, render_opts)),
        OutputFormat::Compact | OutputFormat::Table => {
            let mut o = render_opts;
            o.compact = output_opts.format == OutputFormat::Compact;
            Ok(render_reports(reports, now, o))
        }
    }
}

fn write_output(
    reports: &[ProviderReport],
    now: chrono::DateTime<Utc>,
    render_opts: RenderOptions,
    output_opts: &OutputOptions,
) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    let rendered =
        render_output(reports, now, render_opts, output_opts).map_err(io::Error::other)?;
    if rendered.ends_with('\n') {
        write!(stdout, "{rendered}")
    } else {
        writeln!(stdout, "{rendered}")
    }
}

fn filter_display(
    reports: &[ProviderReport],
    explicit: bool,
    show_all: bool,
) -> Vec<&ProviderReport> {
    if explicit || show_all {
        return reports.iter().collect();
    }
    if reports.is_empty()
        || reports
            .iter()
            .all(|r| r.status == ProviderStatus::NotConfigured)
    {
        return reports.iter().collect();
    }
    reports
        .iter()
        .filter(|r| r.status != ProviderStatus::NotConfigured)
        .collect()
}

fn owned_display(
    reports: &[ProviderReport],
    explicit: bool,
    show_all: bool,
) -> Vec<ProviderReport> {
    filter_display(reports, explicit, show_all)
        .into_iter()
        .cloned()
        .collect()
}

fn exit_code_for(reports: &[ProviderReport], strict: bool) -> ExitCode {
    let all_ok = reports.iter().all(|r| r.status == ProviderStatus::Ok);
    let any_ok = reports.iter().any(|r| r.status == ProviderStatus::Ok);
    if (strict && !all_ok) || !any_ok {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

fn format_slug(format: OutputFormat) -> &'static str {
    match format {
        OutputFormat::Table => "table",
        OutputFormat::Compact => "compact",
        OutputFormat::Json => "json",
        OutputFormat::Jsonl => "jsonl",
        OutputFormat::Waybar => "waybar",
        OutputFormat::Tmux => "tmux",
        OutputFormat::Bar => "bar",
    }
}

fn validate_flags(cli: &Cli) -> Result<(), String> {
    if cli.json_compact {
        if cli.compact {
            return Err("--json-compact conflicts with --compact".to_owned());
        }
        if let Some(format) = cli.format
            && !matches!(format, OutputFormat::Json | OutputFormat::Jsonl)
        {
            return Err(format!(
                "--json-compact conflicts with --format {} (requires json or jsonl output)",
                format_slug(format)
            ));
        }
    }
    let format = cli.effective_format();
    let is_json = matches!(format, OutputFormat::Json | OutputFormat::Jsonl);
    if cli.unwrap && !is_json {
        return Err(format!(
            "--unwrap requires JSON output (got --format {}); use --json or --json-compact",
            format_slug(format)
        ));
    }
    if cli.raw && !is_json {
        return Err(format!(
            "--raw requires JSON output (got --format {}); use --json or --jsonl",
            format_slug(format)
        ));
    }
    Ok(())
}

fn validate_single(targeted: &[ProviderId], flag: &str) -> Result<(), String> {
    if targeted.len() == 1 {
        Ok(())
    } else {
        Err(format!(
            "--{flag} requires exactly 1 targeted provider (got {})",
            targeted.len()
        ))
    }
}

#[allow(clippy::too_many_arguments)]
async fn watch_loop(
    cli: &Cli,
    config: &FetchConfig,
    selected: &[ProviderId],
    explicit: bool,
    format: OutputFormat,
    render_opts: RenderOptions,
    use_color: bool,
    interval_secs: u64,
) -> ExitCode {
    let interval = Duration::from_secs(interval_secs.max(1));
    let output_opts = OutputOptions {
        format,
        json_compact: cli.json_compact,
        unwrap: cli.unwrap,
        watching: true,
    };
    loop {
        let reports = fetch_all(config, selected).await;
        let now = Utc::now();
        let display = owned_display(&reports, explicit, cli.all);
        if let Some(kind) = cli.value {
            let _ = run_value(&display, kind, cli.window.as_deref(), now);
            let _ = io::stdout().flush();
        } else {
            let clears = use_color
                && !matches!(
                    format,
                    OutputFormat::Json
                        | OutputFormat::Jsonl
                        | OutputFormat::Waybar
                        | OutputFormat::Tmux
                );
            if clears {
                print!("\x1b[2J\x1b[H");
            }
            if let Err(err) = write_output(&display, now, render_opts, &output_opts) {
                eprintln!("usage-left: failed to write output: {err}");
                return ExitCode::FAILURE;
            }
            let _ = io::stdout().flush();
        }
        tokio::select! {
            () = tokio::time::sleep(interval) => {}
            _ = tokio::signal::ctrl_c() => return ExitCode::SUCCESS,
        }
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    if cli.schema {
        println!("{}", schema_json());
        return ExitCode::SUCCESS;
    }

    if let Err(err) = validate_flags(&cli) {
        eprintln!("usage-left: {err}");
        return ExitCode::FAILURE;
    }

    let targeted = cli.targeted();
    let explicit = !targeted.is_empty();
    let selected = if explicit {
        targeted.clone()
    } else {
        ProviderId::ALL.to_vec()
    };
    let format = cli.effective_format();

    if cli.unwrap
        && let Err(err) = validate_single(&targeted, "unwrap")
    {
        eprintln!("usage-left: {err}");
        return ExitCode::FAILURE;
    }
    if cli.value.is_some()
        && let Err(err) = validate_single(&targeted, "value")
    {
        eprintln!("usage-left: {err}");
        return ExitCode::FAILURE;
    }

    let mut config = FetchConfig::default();
    config.timeout = Duration::from_secs(cli.timeout.max(1));
    config.opencode_db_path = cli.opencode_db.clone();
    config.codex_auth_path = cli.codex_auth.clone();
    config.grok_auth_path = cli.grok_auth.clone();
    config.agy_bin = cli.agy_bin.clone();
    config.opencode_bin = cli.opencode_bin.clone();
    config.claude_credentials_path = cli.claude_credentials.clone();
    config.cursor_auth_path = cli.cursor_auth.clone();
    config.copilot_hosts_path = cli.copilot_hosts.clone();
    config.gh_bin = cli.gh_bin.clone();
    config.include_raw = cli.raw;

    let use_color =
        !cli.no_color && env::var_os("NO_COLOR").is_none() && io::stdout().is_terminal();
    let render_opts = RenderOptions {
        color: use_color,
        utc: cli.utc,
        compact: cli.compact,
        show_source: cli.show_source,
        bar_width: cli.bar_width.clamp(4, 64),
        bar_style: cli.bar_style,
        warn_threshold: cli.warn_threshold,
        crit_threshold: cli.crit_threshold,
    };

    if let Some(interval_secs) = cli.watch {
        return watch_loop(
            &cli,
            &config,
            &selected,
            explicit,
            format,
            render_opts,
            use_color,
            interval_secs,
        )
        .await;
    }

    let reports = fetch_all(&config, &selected).await;
    let now = Utc::now();
    let display = owned_display(&reports, explicit, cli.all);

    if let Some(kind) = cli.value {
        return run_value(&display, kind, cli.window.as_deref(), now);
    }

    let output_opts = OutputOptions {
        format,
        json_compact: cli.json_compact,
        unwrap: cli.unwrap,
        watching: false,
    };
    if let Err(err) = write_output(&display, now, render_opts, &output_opts) {
        eprintln!("usage-left: failed to write output: {err}");
        return ExitCode::FAILURE;
    }
    exit_code_for(&reports, cli.strict)
}

fn run_value(
    reports: &[ProviderReport],
    kind: ValueKind,
    window: Option<&str>,
    now: chrono::DateTime<Utc>,
) -> ExitCode {
    let Some(report) = reports.first() else {
        eprintln!("usage-left: --value requires exactly 1 targeted provider (got 0)");
        return ExitCode::FAILURE;
    };
    match extract_value(report, kind, window, now) {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("usage-left: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_preserving_order() {
        let input = [ProviderId::Gemini, ProviderId::OpenAi, ProviderId::Gemini];
        assert_eq!(
            dedupe_list(&input),
            vec![ProviderId::Gemini, ProviderId::OpenAi]
        );
    }

    #[test]
    fn filters_not_configured_unless_all() {
        let ok = ProviderReport::ok(ProviderId::Gemini, "test");
        let nc = ProviderReport::not_configured(ProviderId::OpenAi, "none");
        let reports = vec![ok.clone(), nc.clone()];
        assert_eq!(filter_display(&reports, false, false).len(), 1);
        assert_eq!(filter_display(&reports, true, false).len(), 2);
        assert_eq!(filter_display(&reports, false, true).len(), 2);
        let all_nc = vec![nc];
        assert_eq!(filter_display(&all_nc, false, false).len(), 1);
        let _ = ok;
    }
}
