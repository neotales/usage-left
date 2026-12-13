use chrono::{DateTime, Local, TimeZone, Utc};
use serde_json::Value;

/// Parse a timestamp from an RFC3339 string, Unix epoch seconds, or Unix epoch milliseconds.
pub fn parse_timestamp_value(value: &Value) -> Option<DateTime<Utc>> {
    match value {
        Value::String(s) => parse_timestamp_str(s),
        Value::Number(n) => {
            if let Some(raw) = n.as_i64() {
                parse_epoch(raw)
            } else if let Some(raw) = n.as_f64() {
                if raw.is_finite() && raw >= 0.0 {
                    #[allow(clippy::cast_possible_truncation)]
                    parse_epoch(raw.round() as i64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

/// Parse an RFC3339 timestamp string or numeric epoch string into UTC.
pub fn parse_timestamp_str(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    if let Ok(num) = trimmed.parse::<i64>() {
        return parse_epoch(num);
    }
    None
}

/// Convert Unix epoch seconds or milliseconds to `DateTime<Utc>`.
pub fn parse_epoch(raw: i64) -> Option<DateTime<Utc>> {
    if raw <= 0 {
        return None;
    }
    // Threshold at 10^10 separates seconds (up to year 2286) from milliseconds.
    if raw >= 10_000_000_000 {
        Utc.timestamp_millis_opt(raw).single()
    } else {
        Utc.timestamp_opt(raw, 0).single()
    }
}

/// Format a human-readable relative countdown from `now` until `target`.
pub fn format_countdown(now: DateTime<Utc>, target: DateTime<Utc>) -> String {
    let secs = (target - now).num_seconds();
    if secs <= 0 {
        return "now".to_owned();
    }

    let days = secs / 86_400;
    let hours = (secs % 86_400) / 3_600;
    let minutes = (secs % 3_600) / 60;

    if days > 0 {
        if hours > 0 {
            format!("{days}d {hours}h")
        } else {
            format!("{days}d")
        }
    } else if hours > 0 {
        if minutes > 0 {
            format!("{hours}h {minutes}m")
        } else {
            format!("{hours}h")
        }
    } else if minutes > 0 {
        format!("{minutes}m")
    } else {
        "<1m".to_owned()
    }
}

/// Format both countdown and wall-clock reset timestamp for terminal display.
pub fn format_reset_display(now: DateTime<Utc>, target: DateTime<Utc>, use_utc: bool) -> String {
    let countdown = format_countdown(now, target);
    let wall = if use_utc {
        if now.date_naive() == target.date_naive() {
            target.format("%H:%M UTC").to_string()
        } else {
            target.format("%b %d %H:%M UTC").to_string()
        }
    } else {
        let local_now = now.with_timezone(&Local);
        let local_target = target.with_timezone(&Local);
        if local_now.date_naive() == local_target.date_naive() {
            local_target.format("%H:%M %Z").to_string()
        } else {
            local_target.format("%b %d %H:%M %Z").to_string()
        }
    };

    if countdown == "now" {
        format!("now ({wall})")
    } else {
        format!("in {countdown} ({wall})")
    }
}
