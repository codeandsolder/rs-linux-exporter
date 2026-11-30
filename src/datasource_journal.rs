use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::{RegisterMetricResultExt, prometheus_i64};
use crate::refresh::{RefreshState, poll_background};
use crate::runtime::debug_enabled;
use crate::subprocess::{CommandPrefix, run_bounded_prefix};
use prometheus::{CounterVec, GaugeVec};
use serde_json::Value;
use std::collections::HashSet;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

struct JournalMetrics {
    events_total: CounterVec,
    critical_total: CounterVec,
    last_critical_timestamp: GaugeVec,
    remote_events_total: CounterVec,
    remote_last_event_timestamp: GaugeVec,
}

impl JournalMetrics {
    fn new() -> Self {
        Self {
            events_total: prometheus::register_counter_vec!(
                "journal_events_total",
                "Incremental journal events collected at warning priority or higher.",
                &["priority", "transport"]
            )
            .or_exit("journal_events_total"),
            critical_total: prometheus::register_counter_vec!(
                "journal_critical_events_total",
                "Classified critical operating-system events observed in the journal.",
                &["kind"]
            )
            .or_exit("journal_critical_events_total"),
            last_critical_timestamp: prometheus::register_gauge_vec!(
                "journal_last_critical_event_timestamp_seconds",
                "Unix timestamp of the most recently observed classified critical event.",
                &["kind"]
            )
            .or_exit("journal_last_critical_event_timestamp_seconds"),
            remote_events_total: prometheus::register_counter_vec!(
                "journal_remote_syslog_events_total",
                "Remote syslog events ingested by udp514-journal.",
                &["sender", "priority"]
            )
            .or_exit("journal_remote_syslog_events_total"),
            remote_last_event_timestamp: prometheus::register_gauge_vec!(
                "journal_remote_syslog_last_event_timestamp_seconds",
                "Unix timestamp of the most recent remote syslog event by sender.",
                &["sender"]
            )
            .or_exit("journal_remote_syslog_last_event_timestamp_seconds"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Cursor {
    Beginning,
    After(String),
}

#[derive(Clone)]
struct Cursors {
    local: Cursor,
    remote: Cursor,
}

struct JournalSettings {
    binary: String,
    timeout: Duration,
}

impl JournalSettings {
    fn from_config(config: &AppConfig) -> Self {
        Self {
            binary: config.journalctl_binary.clone(),
            timeout: Duration::from_millis(config.journal_timeout_ms),
        }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(&self.binary);
        let _command = command.args(args);
        command
    }
}

struct JournalBatch {
    cursors: Cursors,
    local_events: Vec<Value>,
    remote_events: Vec<Value>,
    report: CollectionReport,
}

static METRICS: OnceLock<JournalMetrics> = OnceLock::new();
static CURSORS: Mutex<Option<Cursors>> = Mutex::new(None);
static REFRESH: Mutex<RefreshState<JournalBatch>> = Mutex::new(RefreshState::new());
const MAX_OUTPUT_BYTES: u64 = 4 * 1024 * 1024;

fn metrics() -> &'static JournalMetrics {
    METRICS.get_or_init(JournalMetrics::new)
}

fn extract_cursor(output: &str) -> Option<String> {
    output.lines().rev().find_map(|line| {
        line.trim()
            .strip_prefix("-- cursor: ")
            .map(str::trim)
            .filter(|cursor| !cursor.is_empty())
            .map(ToOwned::to_owned)
    })
}

fn classify(message: &str) -> Option<&'static str> {
    let message = message.to_ascii_lowercase();
    let patterns: &[(&str, &[&str])] = &[
        ("oom", &["out of memory", "oom-kill", "killed process"]),
        (
            "io_error",
            &[
                "i/o error",
                "buffer i/o error",
                "blk_update_request",
                "end_request: i/o",
            ],
        ),
        (
            "filesystem_error",
            &[
                "filesystem error",
                "ext4-fs error",
                "xfs.*corruption",
                "btrfs error",
                "zfs.*error",
            ],
        ),
        (
            "machine_check",
            &["machine check", "hardware error", "mce:"],
        ),
        ("kernel_panic", &["kernel panic", "kernel oops", "oops:"]),
        ("segfault", &["segfault at", "general protection fault"]),
        ("watchdog", &["watchdog", "soft lockup", "hard lockup"]),
        ("hung_task", &["blocked for more than", "hung task"]),
        ("thermal", &["critical temperature", "thermal thrott"]),
        (
            "service_failure",
            &["failed with result", "failed to start"],
        ),
    ];
    patterns.iter().find_map(|(kind, needles)| {
        needles
            .iter()
            .any(|needle| {
                if needle.contains(".*") {
                    let mut parts = needle.split(".*");
                    let first = parts.next().unwrap_or_default();
                    let second = parts.next().unwrap_or_default();
                    message.contains(first) && message.contains(second)
                } else {
                    message.contains(needle)
                }
            })
            .then_some(*kind)
    })
}

fn event_timestamp_seconds(value: &Value) -> Option<f64> {
    value
        .get("__REALTIME_TIMESTAMP")
        .and_then(Value::as_str)
        .and_then(|raw| raw.parse::<i64>().ok())
        .map(|micros| prometheus_i64(micros) / 1_000_000.0)
}

fn apply_remote_event(value: &Value) {
    let sender = value
        .get("SYSLOG_IDENTIFIER")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let priority = value
        .get("PRIORITY")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    metrics()
        .remote_events_total
        .with_label_values(&[sender, priority])
        .inc();
    if let Some(timestamp) = event_timestamp_seconds(value) {
        metrics()
            .remote_last_event_timestamp
            .with_label_values(&[sender])
            .set(timestamp);
    }
}

fn apply_event(value: &Value) {
    let priority = value
        .get("PRIORITY")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    let transport = value
        .get("_TRANSPORT")
        .and_then(Value::as_str)
        .unwrap_or("unknown");
    metrics()
        .events_total
        .with_label_values(&[priority, transport])
        .inc();
    let message = value
        .get("MESSAGE")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let Some(kind) = classify(message) else {
        return;
    };
    metrics().critical_total.with_label_values(&[kind]).inc();
    if let Some(timestamp) = event_timestamp_seconds(value) {
        metrics()
            .last_critical_timestamp
            .with_label_values(&[kind])
            .set(timestamp);
    }
}

fn initialize_cursor(settings: &JournalSettings) -> Result<Cursor, String> {
    let output = crate::subprocess::run_bounded(
        settings.command(&["-n", "0", "--show-cursor", "--no-pager"]),
        settings.timeout,
        MAX_OUTPUT_BYTES,
        "journalctl cursor",
    )
    .map_err(|error| error.to_string())?;
    extract_cursor(&output).map_or_else(
        || {
            if output.trim().is_empty() || output.trim() == "-- No entries --" {
                // A genuinely empty journal has no tail cursor. The first later
                // entry must be read, rather than discarded by tail initialization.
                Ok(Cursor::Beginning)
            } else {
                Err("journalctl returned no cursor".to_owned())
            }
        },
        |cursor| Ok(Cursor::After(cursor)),
    )
}

struct StreamBatch {
    cursor: Cursor,
    events: Vec<Value>,
    report: CollectionReport,
}

fn parse_prefix(cursor: Cursor, stdout: &[u8]) -> StreamBatch {
    let mut batch = StreamBatch {
        cursor,
        events: Vec::new(),
        report: CollectionReport::success(),
    };
    let mut seen = HashSet::new();
    if let Cursor::After(previous) = &batch.cursor {
        let _inserted = seen.insert(previous.clone());
    }
    // Only newline-terminated JSON records are committed. The byte cap or
    // timeout can interrupt an arbitrary UTF-8 code point or JSON object.
    for line in stdout.split_inclusive(|byte| *byte == b'\n') {
        if !line.ends_with(b"\n") {
            batch.report.record_error();
            break;
        }
        let line = line.trim_ascii();
        if line.is_empty() || line == b"-- No entries --" {
            continue;
        }
        let Ok(value) = serde_json::from_slice::<Value>(line) else {
            batch.report.record_error();
            break;
        };
        let Some(cursor) = value
            .get("__CURSOR")
            .and_then(Value::as_str)
            .filter(|cursor| !cursor.is_empty())
        else {
            batch.report.record_error();
            break;
        };
        if !seen.insert(cursor.to_owned()) {
            batch.report.record_error();
            break;
        }
        batch.cursor = Cursor::After(cursor.to_owned());
        batch.events.push(value);
    }
    batch
}

fn read_stream(settings: &JournalSettings, cursor: Cursor, remote: bool) -> StreamBatch {
    let mut command = settings.command(&[
        "-o",
        "json",
        "--no-pager",
        "--output-fields=PRIORITY,_TRANSPORT,MESSAGE,SYSLOG_IDENTIFIER",
    ]);
    if let Cursor::After(value) = &cursor {
        let _command = command.arg(format!("--after-cursor={value}"));
    }
    if remote {
        let _command = command.arg("_COMM=udp514-journal");
    } else {
        let _command = command.args(["-p", "warning"]);
    }
    let output = run_bounded_prefix(
        command,
        settings.timeout,
        MAX_OUTPUT_BYTES,
        "journalctl incremental read",
    );
    let (stdout, completion) = match output {
        Ok(CommandPrefix { stdout, completion }) => (stdout, completion),
        Err(error) => (Vec::new(), Err(error)),
    };
    let mut batch = parse_prefix(cursor, &stdout);
    if let Err(error) = completion {
        if debug_enabled() {
            eprintln!("journal: incremental read failed: {error}");
        }
        batch.report.record_error();
    }
    batch
}

fn collect(settings: &JournalSettings, cursors: Option<Cursors>) -> Result<JournalBatch, String> {
    let Some(cursors) = cursors else {
        let cursor = initialize_cursor(settings)?;
        return Ok(JournalBatch {
            cursors: Cursors {
                local: cursor.clone(),
                remote: cursor,
            },
            local_events: Vec::new(),
            remote_events: Vec::new(),
            report: CollectionReport::success(),
        });
    };
    // These are independent streams. Failure to read one must not prevent
    // the other from advancing its cursor.
    let local = read_stream(settings, cursors.local, false);
    let remote = read_stream(settings, cursors.remote, true);
    let mut report = local.report;
    report.merge(remote.report);
    Ok(JournalBatch {
        cursors: Cursors {
            local: local.cursor,
            remote: remote.cursor,
        },
        local_events: local.events,
        remote_events: remote.events,
        report,
    })
}

fn apply_batch(batch: JournalBatch) -> CollectionReport {
    for event in &batch.local_events {
        apply_event(event);
    }
    for event in &batch.remote_events {
        apply_remote_event(event);
    }
    // Commit the cursors only after the corresponding events have been
    // applied. The refresh handoff guarantees this runs before new work.
    *CURSORS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(batch.cursors);
    batch.report
}

pub fn update_metrics(config: &AppConfig) -> CollectionReport {
    poll_background(
        &REFRESH,
        Duration::from_secs(config.journal_interval_seconds),
        "journal",
        || {
            let settings = JournalSettings::from_config(config);
            let cursors = CURSORS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone();
            move || collect(&settings, cursors)
        },
        |batch, _| apply_batch(batch),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_commits_only_complete_valid_records() {
        let previous = Cursor::After("old".to_owned());
        let batch = parse_prefix(
            previous.clone(),
            br#"{"__CURSOR":"first","MESSAGE":"a"}
{"__CURSOR":"second","MESSAGE":"b"}
{"__CURSOR":"incomplete""#,
        );
        assert_eq!(batch.events.len(), 2);
        assert_eq!(batch.cursor, Cursor::After("second".to_owned()));
        assert_eq!(batch.report.error_count(), 1);
        let batch = parse_prefix(previous.clone(), b"not-json\n{\"__CURSOR\":\"later\"}\n");
        assert!(batch.events.is_empty());
        assert_eq!(batch.cursor, previous);
        assert_eq!(batch.report.error_count(), 1);
    }

    #[test]
    fn duplicate_or_missing_cursor_does_not_skip_unprocessed_entries() {
        let batch = parse_prefix(
            Cursor::Beginning,
            br#"{"__CURSOR":"first"}
{"__CURSOR":"first"}
{"__CURSOR":"later"}
"#,
        );
        assert_eq!(batch.events.len(), 1);
        assert_eq!(batch.cursor, Cursor::After("first".to_owned()));
        assert!(!batch.report.is_success());
        let batch = parse_prefix(Cursor::Beginning, b"{}\n");
        assert!(batch.events.is_empty());
        assert_eq!(batch.cursor, Cursor::Beginning);
        assert!(!batch.report.is_success());
    }

    #[test]
    fn empty_success_does_not_advance_cursor() {
        let previous = Cursor::After("old".to_owned());
        let batch = parse_prefix(previous.clone(), b"-- No entries --\n");
        assert_eq!(batch.cursor, previous);
        assert!(batch.events.is_empty());
        assert!(batch.report.is_success());
    }

    #[test]
    fn classifies_high_value_failure_messages() {
        assert_eq!(
            classify("kernel: Out of memory: Killed process 42"),
            Some("oom")
        );
        assert_eq!(
            classify("EXT4-fs error (device sda2)"),
            Some("filesystem_error")
        );
        assert_eq!(classify("watchdog: BUG: soft lockup"), Some("watchdog"));
        assert_eq!(classify("ordinary informational message"), None);
    }

    #[test]
    fn extracts_last_cursor() {
        assert_eq!(
            extract_cursor("{}\n-- cursor: s=abc\n"),
            Some("s=abc".to_string())
        );
    }

    #[test]
    fn converts_journal_realtime_timestamp() {
        let value = serde_json::json!({"__REALTIME_TIMESTAMP": "1234567"});
        assert_eq!(event_timestamp_seconds(&value), Some(1.234567));
    }
}
