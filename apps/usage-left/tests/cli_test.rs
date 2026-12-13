use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU32, Ordering};

static COUNTER: AtomicU32 = AtomicU32::new(0);

fn temp_home() -> PathBuf {
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("usage-left-cli-test-{}-{n}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn run(args: &[&str]) -> Output {
    let base = temp_home();
    let missing = |name: &str| base.join(name);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_usage-left"));
    cmd.env_clear()
        .env("HOME", &base)
        .env("PATH", "/usr/bin:/bin")
        .env("NO_COLOR", "1")
        .arg("--timeout")
        .arg("2")
        .arg("--agy-bin")
        .arg(missing("no-agy"))
        .arg("--opencode-bin")
        .arg(missing("no-opencode"))
        .arg("--gh-bin")
        .arg(missing("no-gh"))
        .arg("--codex-auth")
        .arg(missing("no-codex-auth.json"))
        .arg("--grok-auth")
        .arg(missing("no-grok-auth.json"))
        .arg("--opencode-db")
        .arg(missing("no-opencode.db"))
        .arg("--claude-credentials")
        .arg(missing("no-claude-credentials.json"))
        .arg("--cursor-auth")
        .arg(missing("no-cursor-auth.json"))
        .arg("--copilot-hosts")
        .arg(missing("no-copilot-hosts.json"))
        .args(args);
    let out = cmd.output().unwrap();
    let _ = std::fs::remove_dir_all(&base);
    out
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn assert_no_cyan(text: &str) {
    assert!(!text.contains("\x1b[36m"), "{text:?}");
    assert!(!text.contains("\x1b[96m"), "{text:?}");
    assert!(!text.contains("cyan"), "{text:?}");
}

#[test]
fn schema_outputs_valid_json() {
    let out = run(&["--schema"]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(v["$schema"].as_str().unwrap().contains("2020-12"));
    assert!(text.contains("schema_version"));
    assert_eq!(v["properties"]["schema_version"]["const"], "1");
    assert_no_cyan(&text);
}

#[test]
fn positional_unwrap_json_compact() {
    let out = run(&["gemini", "--json", "--unwrap", "--json-compact"]);
    let text = stdout(&out);
    assert_eq!(
        text.trim().lines().count(),
        1,
        "expected single line: {text:?}"
    );
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(v["schema_version"], "1");
    assert_eq!(v["provider"], "gemini");
    assert!(v["fetched_at"].is_string());
    assert!(v.get("providers").is_none(), "{v}");
    assert_no_cyan(&text);
}

#[test]
fn format_waybar() {
    let out = run(&["gemini", "--format", "waybar"]);
    let text = stdout(&out);
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["percentage"], 0);
    assert_eq!(v["class"], "error");
    assert!(v["text"].as_str().unwrap().contains("gemini"));
    assert!(v["tooltip"].is_string());
    assert_no_cyan(&text);
}

#[test]
fn format_tmux() {
    let out = run(&["gemini", "--format", "tmux"]);
    let text = stdout(&out);
    assert!(text.contains("gemini"), "{text}");
    assert!(text.contains("#[default]"), "{text}");
    assert_no_cyan(&text);
}

#[test]
fn format_bar() {
    let out = run(&["gemini", "--format", "bar"]);
    let text = stdout(&out);
    assert!(text.contains("gemini"), "{text}");
    assert_no_cyan(&text);
}

#[test]
fn format_jsonl_single_line() {
    let out = run(&["gemini", "--format", "jsonl"]);
    let text = stdout(&out);
    assert_eq!(text.trim().lines().count(), 1, "{text:?}");
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["schema_version"], "1");
    assert!(v["providers"].is_array());
}

#[test]
fn bar_style_blocks_width() {
    let out = run(&[
        "gemini",
        "--format",
        "table",
        "--bar-style",
        "blocks",
        "--bar-width",
        "10",
    ]);
    let text = stdout(&out);
    assert!(text.contains("Gemini"), "{text}");
    assert_no_cyan(&text);
}

#[test]
fn value_status_single_provider() {
    let out = run(&["gemini", "--value", "status"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert_eq!(stdout(&out).trim(), "not-configured");
}

#[test]
fn value_status_rejects_multiple_providers() {
    let out = run(&["gemini", "openai", "--value", "status"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("exactly 1"), "{}", stderr(&out));
}

#[test]
fn unwrap_rejects_multiple_providers() {
    let out = run(&["gemini", "openai", "--json", "--unwrap"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("exactly 1"), "{}", stderr(&out));
}

#[test]
fn json_and_format_conflict() {
    let out = run(&["gemini", "--json", "--format", "json"]);
    assert!(!out.status.success());
    assert_ne!(stderr(&out), "");
}

#[test]
fn unwrap_without_json_fails_loudly() {
    let out = run(&["gemini", "--unwrap"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--unwrap"), "{}", stderr(&out));
}

#[test]
fn raw_without_json_fails_loudly() {
    let out = run(&["gemini", "--raw"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--raw"), "{}", stderr(&out));
    let out2 = run(&["gemini", "--format", "table", "--raw"]);
    assert!(!out2.status.success());
    assert!(stderr(&out2).contains("--raw"), "{}", stderr(&out2));
}

#[test]
fn window_without_value_fails_loudly() {
    let out = run(&["gemini", "--window", "weekly"]);
    assert!(!out.status.success());
    assert_ne!(stderr(&out), "");
}

#[test]
fn json_compact_implies_json() {
    // Exit code is failure here (gemini is not configured in the isolated
    // HOME), but stdout must still be single-line JSON, not a table.
    let out = run(&["gemini", "--json-compact"]);
    let text = stdout(&out);
    assert_eq!(text.trim().lines().count(), 1, "{text:?}");
    let v: serde_json::Value = serde_json::from_str(text.trim()).unwrap();
    assert_eq!(v["schema_version"], "1");
    assert!(v["providers"].is_array());
}

#[test]
fn json_compact_conflicts_with_non_json_format() {
    let out = run(&["gemini", "--json-compact", "--format", "table"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("--json-compact"), "{}", stderr(&out));
}

#[test]
fn value_conflicts_with_json() {
    let out = run(&["gemini", "--value", "status", "--json"]);
    assert!(!out.status.success());
    assert_ne!(stderr(&out), "");
}
