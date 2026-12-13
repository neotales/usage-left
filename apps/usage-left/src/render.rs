use std::fmt::Write as _;

use chrono::{DateTime, Utc};
use clap::ValueEnum;
use serde::Serialize;
use usage_left_core::time::{format_countdown, format_reset_display};
use usage_left_core::{ProviderReport, ProviderStatus, UsageWindow};

const RESET: &str = "\x1b[0m";
const BOLD: &str = "\x1b[1m";
const DIM: &str = "\x1b[2m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";

/// Visual style for quota bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum BarStyle {
    /// `[####....]` style.
    #[default]
    Ascii,
    /// Block characters.
    Blocks,
    /// Dot characters.
    Dots,
    /// Thin line characters.
    Thin,
}

impl BarStyle {
    const fn fill_empty(self) -> (char, char, bool) {
        match self {
            Self::Ascii => ('#', '.', true),
            Self::Blocks => ('\u{2588}', '\u{2591}', false),
            Self::Dots => ('\u{25cf}', '\u{25cb}', false),
            Self::Thin => ('\u{2501}', '\u{2500}', false),
        }
    }
}

/// Scalar value extracted by `--value`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
#[value(rename_all = "kebab-case")]
pub enum ValueKind {
    /// Remaining percent of the selected window.
    Remaining,
    /// Used percent of the selected window.
    Used,
    /// Human-readable reset countdown.
    Reset,
    /// ISO-8601 reset timestamp.
    ResetIso,
    /// Account balance in USD.
    Balance,
    /// Provider status slug.
    Status,
}

/// Rendering options for terminal output.
#[derive(Debug, Clone, Copy)]
pub struct RenderOptions {
    pub color: bool,
    pub utc: bool,
    pub compact: bool,
    pub show_source: bool,
    pub bar_width: usize,
    pub bar_style: BarStyle,
    pub warn_threshold: f64,
    pub crit_threshold: f64,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            color: false,
            utc: false,
            compact: false,
            show_source: false,
            bar_width: 16,
            bar_style: BarStyle::Ascii,
            warn_threshold: 50.0,
            crit_threshold: 15.0,
        }
    }
}

/// Slug for a provider status.
pub fn status_slug(status: ProviderStatus) -> &'static str {
    match status {
        ProviderStatus::Ok => "ok",
        ProviderStatus::NotConfigured => "not-configured",
        ProviderStatus::TokenExpired => "token-expired",
        ProviderStatus::Error => "error",
    }
}

fn quota_color(remaining_percent: f64, limited: bool, opts: RenderOptions) -> &'static str {
    if limited || remaining_percent < opts.crit_threshold {
        RED
    } else if remaining_percent < opts.warn_threshold {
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

fn bar_string(remaining_percent: f64, fill_color: &str, opts: RenderOptions) -> String {
    let width = opts.bar_width.clamp(1, 128);
    let clamped = remaining_percent.clamp(0.0, 100.0);
    #[allow(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss
    )]
    let filled = (((clamped / 100.0) * width as f64).round() as usize).min(width);
    let (fill_ch, empty_ch, bracketed) = opts.bar_style.fill_empty();
    let fill_str: String = std::iter::repeat_n(fill_ch, filled).collect();
    let empty_str: String = std::iter::repeat_n(empty_ch, width - filled).collect();
    let inner = if bracketed {
        format!("[{fill_str}{empty_str}]")
    } else {
        format!("{fill_str}{empty_str}")
    };
    if opts.color {
        if bracketed {
            format!("{DIM}[{RESET}{fill_color}{fill_str}{RESET}{DIM}{empty_str}]{RESET}")
        } else {
            format!("{fill_color}{fill_str}{RESET}{DIM}{empty_str}{RESET}")
        }
    } else {
        inner
    }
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
    let pct_color = quota_color(win.remaining_percent, win.limited, opts);
    let bar = bar_string(win.remaining_percent, pct_color, opts);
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
            ProviderStatus::Ok => out.push_str(&compact_ok(report, now, opts)),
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

fn compact_ok(report: &ProviderReport, now: DateTime<Utc>, opts: RenderOptions) -> String {
    let mut parts = Vec::new();
    if let Some(bal) = &report.balance {
        parts.push(format!("{} ${:.2}", bal.mode, bal.balance_usd));
    }
    for win in &report.windows {
        let color = quota_color(win.remaining_percent, win.limited, opts);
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
        paint("no active windows", DIM, opts.color)
    } else {
        parts.join(" | ")
    }
}

fn min_window(reports: &[ProviderReport]) -> Option<(&ProviderReport, &UsageWindow)> {
    reports
        .iter()
        .filter(|r| r.status == ProviderStatus::Ok)
        .flat_map(|r| r.windows.iter().map(move |w| (r, w)))
        .min_by(|a, b| {
            a.1.remaining_percent
                .partial_cmp(&b.1.remaining_percent)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

fn rounded_u8(pct: f64) -> u8 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        pct.round().clamp(0.0, 100.0) as u8
    }
}

#[derive(Debug, Serialize)]
struct WaybarOutput {
    text: String,
    tooltip: String,
    percentage: u8,
    class: &'static str,
}

fn waybar_text(reports: &[ProviderReport]) -> String {
    if let Some((report, win)) = min_window(reports) {
        let pct = win.remaining_percent.round();
        if reports.len() == 1 {
            return format!("{} {pct:.0}%", report.provider.slug());
        }
        return format!("min {pct:.0}% ({})", report.provider.slug());
    }
    if let Some(report) = reports
        .iter()
        .find(|r| r.status == ProviderStatus::Ok && r.balance.is_some())
        && let Some(bal) = &report.balance
    {
        return format!("{} ${:.2}", report.provider.slug(), bal.balance_usd);
    }
    if reports.len() == 1 {
        let r = &reports[0];
        return format!("{} {}", r.provider.slug(), status_slug(r.status));
    }
    if reports.iter().any(|r| r.status == ProviderStatus::Ok) {
        "ok".to_owned()
    } else {
        "error".to_owned()
    }
}

fn waybar_class(reports: &[ProviderReport], opts: RenderOptions) -> &'static str {
    if !reports.iter().any(|r| r.status == ProviderStatus::Ok) {
        return "error";
    }
    let limited = reports
        .iter()
        .filter(|r| r.status == ProviderStatus::Ok)
        .flat_map(|r| r.windows.iter())
        .any(|w| w.limited);
    if limited {
        return "critical";
    }
    if let Some((_, win)) = min_window(reports) {
        if win.remaining_percent < opts.crit_threshold {
            return "critical";
        }
        if win.remaining_percent < opts.warn_threshold {
            return "warn";
        }
    }
    let balance_exhausted = reports
        .iter()
        .filter(|r| r.status == ProviderStatus::Ok)
        .any(|r| {
            r.windows.is_empty() && r.balance.as_ref().is_some_and(|bal| bal.balance_usd <= 0.0)
        });
    if balance_exhausted {
        return "critical";
    }
    "ok"
}

/// Render a single-line Waybar JSON object.
pub fn render_waybar(
    reports: &[ProviderReport],
    now: DateTime<Utc>,
    opts: RenderOptions,
) -> String {
    let percentage = min_window(reports).map_or(0, |(_, w)| rounded_u8(w.remaining_percent));
    let mut tooltip_opts = opts;
    tooltip_opts.color = false;
    tooltip_opts.compact = false;
    let tooltip = render_reports(reports, now, tooltip_opts)
        .trim_end()
        .to_owned();
    let payload = WaybarOutput {
        text: waybar_text(reports),
        tooltip,
        percentage,
        class: waybar_class(reports, opts),
    };
    serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned())
}

fn tmux_segment(report: &ProviderReport, opts: RenderOptions) -> String {
    let slug = report.provider.slug();
    let (color, text) = match report.status {
        ProviderStatus::Ok => {
            if let Some((_, win)) = min_window(std::slice::from_ref(report)) {
                let c = match quota_color(win.remaining_percent, win.limited, opts) {
                    RED => "red",
                    YELLOW => "yellow",
                    _ => "green",
                };
                (c, format!("{slug} {:.0}%", win.remaining_percent.round()))
            } else if let Some(bal) = &report.balance {
                let color = if bal.balance_usd <= 0.0 {
                    "red"
                } else {
                    "green"
                };
                (color, format!("{slug} ${:.2}", bal.balance_usd))
            } else {
                ("green", format!("{slug} ok"))
            }
        }
        ProviderStatus::NotConfigured => ("colour244", format!("{slug} not configured")),
        ProviderStatus::TokenExpired => ("yellow", format!("{slug} expired")),
        ProviderStatus::Error => ("red", format!("{slug} error")),
    };
    format!("#[fg={color}]{text}#[default]")
}

/// Render a single-line tmux status segment.
pub fn render_tmux(reports: &[ProviderReport], _now: DateTime<Utc>, opts: RenderOptions) -> String {
    reports
        .iter()
        .map(|r| tmux_segment(r, opts))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// Render one compact bar line per window (or balance/status line).
pub fn render_bar(reports: &[ProviderReport], now: DateTime<Utc>, opts: RenderOptions) -> String {
    let mut out = String::new();
    for report in reports {
        let slug = report.provider.slug();
        if report.status != ProviderStatus::Ok {
            let _ = writeln!(out, "{slug} {}", status_slug(report.status));
            continue;
        }
        if report.windows.is_empty() {
            if let Some(bal) = &report.balance {
                let _ = writeln!(out, "{slug} ${:.2}", bal.balance_usd);
            } else {
                let _ = writeln!(out, "{slug} ok");
            }
            continue;
        }
        for win in &report.windows {
            let color = quota_color(win.remaining_percent, win.limited, opts);
            let bar = bar_string(win.remaining_percent, color, opts);
            let mut line = format!(
                "{slug} {} {bar} {:.0}%",
                win.label,
                win.remaining_percent.round()
            );
            if win.limited {
                line.push_str(" LIMITED");
            }
            if let Some(resets_at) = win.resets_at {
                let cd = format_countdown(now, resets_at);
                let _ = write!(line, " ({cd})");
            }
            let _ = writeln!(out, "{line}");
        }
    }
    out
}

fn window_matches(win: &UsageWindow, filter: &str) -> bool {
    let needle = filter.to_ascii_lowercase();
    win.id.to_ascii_lowercase().contains(&needle)
        || win
            .kind
            .short_label()
            .to_ascii_lowercase()
            .contains(&needle)
        || win.label.to_ascii_lowercase().contains(&needle)
}

fn select_window<'a>(
    report: &'a ProviderReport,
    filter: Option<&str>,
) -> Result<&'a UsageWindow, String> {
    if let Some(f) = filter {
        report
            .windows
            .iter()
            .find(|w| window_matches(w, f))
            .ok_or_else(|| format!("no window matches '{f}' for {}", report.provider.slug()))
    } else {
        report
            .windows
            .iter()
            .min_by(|a, b| {
                a.remaining_percent
                    .partial_cmp(&b.remaining_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .ok_or_else(|| format!("no windows for {}", report.provider.slug()))
    }
}

/// Extract a scalar value from a report for `--value`.
pub fn extract_value(
    report: &ProviderReport,
    kind: ValueKind,
    window_filter: Option<&str>,
    now: DateTime<Utc>,
) -> Result<String, String> {
    if kind == ValueKind::Status {
        return Ok(status_slug(report.status).to_owned());
    }
    if report.status != ProviderStatus::Ok {
        return Err(format!(
            "provider {} is {}",
            report.provider.slug(),
            status_slug(report.status)
        ));
    }
    if kind == ValueKind::Balance {
        return report
            .balance
            .as_ref()
            .map(|b| format!("{:.2}", b.balance_usd))
            .ok_or_else(|| format!("no balance for {}", report.provider.slug()));
    }
    let win = select_window(report, window_filter)?;
    Ok(match kind {
        ValueKind::Remaining => format!("{:.0}", win.remaining_percent.round()),
        ValueKind::Used => format!("{:.0}", win.used_percent.round()),
        ValueKind::Reset => win
            .resets_at
            .map(|t| {
                let cd = format_countdown(now, t);
                if cd == "now" { cd } else { format!("in {cd}") }
            })
            .ok_or_else(|| "no reset time".to_owned())?,
        ValueKind::ResetIso => win
            .resets_at
            .map(|t| t.format("%Y-%m-%dT%H:%M:%SZ").to_string())
            .ok_or_else(|| "no reset time".to_owned())?,
        ValueKind::Balance | ValueKind::Status => unreachable!(),
    })
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use usage_left_core::{BalanceInfo, ProviderId, WindowKind};

    use super::*;

    fn opts() -> RenderOptions {
        RenderOptions {
            color: true,
            utc: true,
            ..RenderOptions::default()
        }
    }

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 13, 18, 0, 0).unwrap()
    }

    fn report_with(used: f64, limited: bool) -> ProviderReport {
        let mut report = ProviderReport::ok(ProviderId::Gemini, "test");
        report.windows.push(UsageWindow::from_used_percent(
            "rolling",
            "5h rolling",
            WindowKind::FiveHour,
            used,
            limited,
            Some(Utc.with_ymd_and_hms(2026, 12, 13, 20, 44, 0).unwrap()),
        ));
        report
    }

    #[test]
    fn renders_zero_cyan_and_includes_resets() {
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
        let colored = render_reports(&[report], now(), opts());
        assert!(!colored.contains("\x1b[36m"));
        assert!(!colored.contains("\x1b[96m"));
        assert!(colored.contains("100% left"));
        assert!(colored.contains("0% left"));
        assert!(colored.contains("RATE LIMITED"));
        assert!(colored.contains("in 5h (23:00 UTC)"));
    }

    #[test]
    fn renders_compact_with_balance() {
        let mut report = ProviderReport::ok(ProviderId::OpenCodeConsole, "opencode.db");
        report.balance = Some(BalanceInfo {
            mode: "prepaid".to_owned(),
            balance_usd: 199.22,
            available_usd: Some(199.22),
            credit_limit_usd: None,
        });
        let mut o = opts();
        o.color = false;
        o.compact = true;
        let out = render_reports(&[report], now(), o);
        assert!(out.contains("opencode-console"));
        assert!(out.contains("prepaid $199.22"));
    }

    #[test]
    fn bar_styles_and_width() {
        let plain = RenderOptions {
            color: false,
            ..RenderOptions::default()
        };
        let cases = [
            (BarStyle::Ascii, "[########........]"),
            (BarStyle::Blocks, "████████░░░░░░░░"),
            (BarStyle::Dots, "●●●●●●●●○○○○○○○○"),
            (BarStyle::Thin, "━━━━━━──────"),
        ];
        // 50% at width 16 for first three; thin case uses width 12 below.
        for (style, expected) in cases {
            let mut o = plain;
            o.bar_style = style;
            if style == BarStyle::Thin {
                o.bar_width = 12;
            }
            let s = bar_string(50.0, GREEN, o);
            assert_eq!(s, expected, "{style:?}");
        }
        let mut small = plain;
        small.bar_width = 4;
        assert_eq!(bar_string(100.0, GREEN, small), "[####]");
        assert_eq!(bar_string(0.0, GREEN, small), "[....]");
    }

    #[test]
    fn bar_thresholds_color() {
        // 30% is below default warn (50) -> yellow; with warn=20 it is green.
        let rendered = render_bar(&[report_with(70.0, false)], now(), opts());
        assert!(rendered.contains("\x1b[33m"), "{rendered:?}");
        let mut o = opts();
        o.warn_threshold = 20.0;
        o.crit_threshold = 5.0;
        let rendered2 = render_bar(&[report_with(70.0, false)], now(), o);
        assert!(rendered2.contains("\x1b[32m"), "{rendered2:?}");
        assert!(!rendered2.contains("\x1b[36m"));
    }

    #[test]
    fn waybar_classes_and_fields() {
        let cases = [(8.0, "ok"), (70.0, "warn"), (92.0, "critical")];
        for (used, class) in cases {
            let out = render_waybar(&[report_with(used, false)], now(), opts());
            assert!(!out.contains('\n'));
            let v: serde_json::Value = serde_json::from_str(&out).unwrap();
            assert_eq!(v["class"], class, "{out}");
            assert_eq!(v["percentage"], 100.0 - used);
            assert!(v["text"].as_str().unwrap().contains("gemini"));
            assert!(v["tooltip"].as_str().unwrap().contains("5h rolling"));
        }
        let limited = render_waybar(&[report_with(10.0, true)], now(), opts());
        let v: serde_json::Value = serde_json::from_str(&limited).unwrap();
        assert_eq!(v["class"], "critical");
        let err = ProviderReport::not_configured(ProviderId::Gemini, "none");
        let out = render_waybar(&[err], now(), opts());
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["class"], "error");
        assert_eq!(v["percentage"], 0);
    }

    #[test]
    fn waybar_multiple_text() {
        let mut other = report_with(95.0, false);
        other.provider = ProviderId::Cursor;
        let out = render_waybar(&[report_with(8.0, false), other], now(), opts());
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["text"], "min 5% (cursor)");
        assert_eq!(v["percentage"], 5);
    }

    #[test]
    fn tmux_zero_cyan_and_colors() {
        let out = render_tmux(&[report_with(8.0, false)], now(), opts());
        assert!(out.contains("#[fg=green]gemini 92%#[default]"), "{out}");
        assert!(!out.contains("cyan"));
        assert!(!out.contains("fg=colour14"));
        let warn = render_tmux(&[report_with(70.0, false)], now(), opts());
        assert!(warn.contains("#[fg=yellow]"), "{warn}");
        let crit = render_tmux(&[report_with(92.0, false)], now(), opts());
        assert!(crit.contains("#[fg=red]"), "{crit}");
        let nc = ProviderReport::not_configured(ProviderId::Gemini, "none");
        let out2 = render_tmux(&[nc], now(), opts());
        assert!(out2.contains("#[fg=colour244]"), "{out2}");
    }

    #[test]
    fn bar_format_lines() {
        let mut o = opts();
        o.color = false;
        let out = render_bar(&[report_with(8.0, false)], now(), o);
        assert!(out.contains("gemini 5h rolling ["));
        assert!(out.contains("92%"));
        assert!(out.contains("(2h 44m)"), "{out}");
        let mut bal = ProviderReport::ok(ProviderId::DeepSeek, "test");
        bal.balance = Some(BalanceInfo {
            mode: "prepaid".to_owned(),
            balance_usd: 12.5,
            available_usd: None,
            credit_limit_usd: None,
        });
        let out2 = render_bar(&[bal], now(), o);
        assert!(out2.contains("deepseek $12.50"), "{out2}");
    }

    #[test]
    fn extract_values() {
        let report = report_with(8.0, false);
        assert_eq!(
            extract_value(&report, ValueKind::Remaining, None, now()).unwrap(),
            "92"
        );
        assert_eq!(
            extract_value(&report, ValueKind::Used, None, now()).unwrap(),
            "8"
        );
        assert_eq!(
            extract_value(&report, ValueKind::Reset, None, now()).unwrap(),
            "in 2h 44m"
        );
        assert_eq!(
            extract_value(&report, ValueKind::ResetIso, None, now()).unwrap(),
            "2026-12-13T20:44:00Z"
        );
        assert_eq!(
            extract_value(&report, ValueKind::Status, None, now()).unwrap(),
            "ok"
        );
        assert!(extract_value(&report, ValueKind::Remaining, Some("nope"), now()).is_err());
        assert!(extract_value(&report, ValueKind::Remaining, Some("5H"), now()).is_ok());
        assert!(extract_value(&report, ValueKind::Balance, None, now()).is_err());
        let nc = ProviderReport::not_configured(ProviderId::Gemini, "none");
        assert_eq!(
            extract_value(&nc, ValueKind::Status, None, now()).unwrap(),
            "not-configured"
        );
        assert!(extract_value(&nc, ValueKind::Remaining, None, now()).is_err());
    }
}
