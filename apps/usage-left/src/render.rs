use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use usage_left_core::time::{format_countdown, format_reset_display};
use usage_left_core::{ProviderReport, ProviderStatus, UsageWindow};

const BAR_WIDTH: usize = 16;

// Zero-cyan ANSI palette: bold, dim, green, yellow/amber, red, reset.
const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";

/// Rendering options for terminal output.
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub color: bool,
    pub utc: bool,
    pub compact: bool,
    pub show_source: bool,
}

/// Render all provider reports into a formatted terminal string.
pub fn render_reports(
    reports: &[ProviderReport],
    now: DateTime<Utc>,
    opts: RenderOptions,
) -> String {
    if opts.compact {
        return render_compact(reports, now, opts);
    }

    let label_width = reports
        .iter()
        .flat_map(|r| r.windows.iter())
        .map(|w| w.label.chars().count())
        .max()
        .unwrap_or(14)
        .clamp(12, 28);

    let mut out = String::new();
    for (idx, report) in reports.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        render_provider_block(&mut out, report, now, label_width, opts);
    }
    out
}

fn render_provider_block(
    out: &mut String,
    report: &ProviderReport,
    now: DateTime<Utc>,
    label_width: usize,
    opts: RenderOptions,
) {
    let title = paint(report.provider.display_name(), BOLD, opts.color);
    let _ = write!(out, "{title}");

    let mut header_meta = Vec::new();
    if let Some(plan) = &report.plan {
        header_meta.push(plan.clone());
    }
    if let Some(bal) = &report.balance {
        header_meta.push(format!("{} ${:.2}", bal.mode, bal.balance_usd));
    }
    if opts.show_source
        && let Some(src) = &report.source
    {
        header_meta.push(src.clone());
    }

    if !header_meta.is_empty() {
        let joined = header_meta.join(" · ");
        let _ = write!(out, "  {}", paint(&joined, DIM, opts.color));
    }

    match report.status {
        ProviderStatus::Ok => {}
        ProviderStatus::NotConfigured => {
            let _ = write!(out, "  {}", paint("NOT CONFIGURED", DIM, opts.color));
        }
        ProviderStatus::TokenExpired => {
            let _ = write!(out, "  {}", paint("EXPIRED", YELLOW, opts.color));
        }
        ProviderStatus::Error => {
            let _ = write!(out, "  {}", paint("ERROR", RED, opts.color));
        }
    }
    out.push('\n');

    if report.status != ProviderStatus::Ok {
        if let Some(err) = &report.error {
            let _ = writeln!(out, "  {}", paint(err, DIM, opts.color));
        }
        return;
    }

    if report.windows.is_empty() && report.balance.is_none() {
        let _ = writeln!(
            out,
            "  {}",
            paint("No active usage windows reported", DIM, opts.color)
        );
    }

    for win in &report.windows {
        render_window_row(out, win, now, label_width, opts);
    }

    for note in &report.notes {
        let _ = writeln!(out, "  {}", paint(note, DIM, opts.color));
    }
}

fn render_window_row(
    out: &mut String,
    win: &UsageWindow,
    now: DateTime<Utc>,
    label_width: usize,
    opts: RenderOptions,
) {
    let pct_color = quota_color(win.remaining_percent, win.limited);
    let bar = render_bar(win.remaining_percent, pct_color, opts.color);
    let pct_text = format!("{:>3.0}% left", win.remaining_percent.round());
    let pct_styled = paint(&pct_text, pct_color, opts.color);

    let _ = write!(
        out,
        "  {:<width$}  {}  {}",
        win.label,
        bar,
        pct_styled,
        width = label_width,
    );

    if win.limited {
        let _ = write!(out, "  {}", paint("RATE LIMITED", RED, opts.color));
    }

    if let Some(detail) = &win.detail {
        let _ = write!(out, "  {}", paint(detail, DIM, opts.color));
    }

    if let Some(resets_at) = win.resets_at {
        let reset_str = format!("resets {}", format_reset_display(now, resets_at, opts.utc));
        let _ = write!(out, "  {}", paint(&reset_str, DIM, opts.color));
    }

    out.push('\n');
}

fn render_compact(reports: &[ProviderReport], now: DateTime<Utc>, opts: RenderOptions) -> String {
    let slug_width = reports
        .iter()
        .map(|r| r.provider.slug().len())
        .max()
        .unwrap_or(16);

    let mut out = String::new();
    for report in reports {
        let slug = format!("{:<width$}", report.provider.slug(), width = slug_width);
        let _ = write!(out, "{}  ", paint(&slug, BOLD, opts.color));

        match report.status {
            ProviderStatus::Ok => {
                let mut parts = Vec::new();
                if let Some(bal) = &report.balance {
                    parts.push(format!("{} ${:.2}", bal.mode, bal.balance_usd));
                }
                for win in &report.windows {
                    let color = quota_color(win.remaining_percent, win.limited);
                    let pct = paint(
                        &format!("{:.0}%", win.remaining_percent.round()),
                        color,
                        opts.color,
                    );
                    let mut seg = format!("{}: {pct}", win.label);
                    if win.limited {
                        let _ = write!(seg, " {}", paint("LIMITED", RED, opts.color));
                    }
                    if let Some(resets_at) = win.resets_at {
                        let cd = format_countdown(now, resets_at);
                        let _ = write!(seg, " {}", paint(&format!("({cd})"), DIM, opts.color));
                    }
                    parts.push(seg);
                }
                if parts.is_empty() {
                    out.push_str(&paint("no active windows", DIM, opts.color));
                } else {
                    out.push_str(&parts.join(" | "));
                }
            }
            ProviderStatus::NotConfigured => {
                out.push_str(&paint("not configured", DIM, opts.color));
            }
            ProviderStatus::TokenExpired => {
                out.push_str(&paint("expired", YELLOW, opts.color));
            }
            ProviderStatus::Error => {
                let msg = report.error.as_deref().unwrap_or("error");
                out.push_str(&paint(msg, RED, opts.color));
            }
        }
        out.push('\n');
    }
    out
}

fn render_bar(remaining_percent: f64, fill_color: &str, color: bool) -> String {
    let clamped = remaining_percent.clamp(0.0, 100.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let filled = ((clamped / 100.0) * BAR_WIDTH as f64).round() as usize;
    let filled = filled.min(BAR_WIDTH);
    let empty = BAR_WIDTH - filled;

    let fill_str = "#".repeat(filled);
    let empty_str = ".".repeat(empty);

    if color {
        format!("{DIM}[{RESET}{fill_color}{fill_str}{RESET}{DIM}{empty_str}]{RESET}")
    } else {
        format!("[{fill_str}{empty_str}]")
    }
}

fn quota_color(remaining_percent: f64, limited: bool) -> &'static str {
    if limited || remaining_percent < 15.0 {
        RED
    } else if remaining_percent < 50.0 {
        YELLOW
    } else {
        GREEN
    }
}

fn paint(text: &str, code: &str, color: bool) -> String {
    if color {
        format!("{code}{text}{RESET}")
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use usage_left_core::{BalanceInfo, ProviderId, WindowKind};

    use super::*;

    #[test]
    fn renders_zero_cyan_and_includes_resets() {
        let now = Utc.with_ymd_and_hms(2026, 12, 13, 18, 0, 0).unwrap();
        let mut report = ProviderReport::ok(ProviderId::OpenCodeGo, "opencode.db");
        report.windows.push(UsageWindow::from_used_percent(
            "rolling",
            "5h rolling",
            WindowKind::FiveHour,
            0.0,
            false,
            Some(Utc.with_ymd_and_hms(2026, 12, 13, 23, 0, 0).unwrap()),
        ));
        report.windows.push(UsageWindow::from_used_percent(
            "weekly",
            "Weekly",
            WindowKind::Weekly,
            100.0,
            true,
            Some(Utc.with_ymd_and_hms(2026, 12, 14, 0, 0, 0).unwrap()),
        ));

        let colored = render_reports(
            &[report],
            now,
            RenderOptions {
                color: true,
                utc: true,
                compact: false,
                show_source: false,
            },
        );
        // Strictly zero cyan ANSI codes (\x1b[36m or \x1b[96m).
        assert!(!colored.contains("\x1b[36m"));
        assert!(!colored.contains("\x1b[96m"));
        assert!(colored.contains("100% left"));
        assert!(colored.contains("0% left"));
        assert!(colored.contains("RATE LIMITED"));
        assert!(colored.contains("in 5h (23:00 UTC)"));
    }

    #[test]
    fn renders_compact_with_balance() {
        let now = Utc.with_ymd_and_hms(2026, 12, 13, 18, 0, 0).unwrap();
        let mut report = ProviderReport::ok(ProviderId::OpenCodeConsole, "opencode.db");
        report.balance = Some(BalanceInfo {
            mode: "prepaid".to_owned(),
            balance_usd: 199.22,
            available_usd: Some(199.22),
            credit_limit_usd: None,
        });

        let out = render_reports(
            &[report],
            now,
            RenderOptions {
                color: false,
                utc: true,
                compact: true,
                show_source: false,
            },
        );
        assert!(out.contains("opencode-console"));
        assert!(out.contains("prepaid $199.22"));
    }
}
