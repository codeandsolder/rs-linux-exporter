use crate::collection::CollectionReport;
use crate::metric_support::{RegisterMetricResultExt, prometheus_u64};
use crate::sysfs::AttributeAvailability::{Optional, Required};
use crate::sysfs::{numbered_name, observe_attribute, parse_signed_display_u32, scan_entries};
use prometheus::{GaugeVec, Registry};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

const WATCHDOG_PATH: &str = "/sys/class/watchdog";

struct WatchdogMetrics {
    bootstatus: GaugeVec,
    fw_version: GaugeVec,
    nowayout: GaugeVec,
    timeleft_seconds: GaugeVec,
    timeout_seconds: GaugeVec,
    pretimeout_seconds: GaugeVec,
    access_cs0: GaugeVec,
    info: GaugeVec,
}

impl WatchdogMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            bootstatus: gauge("watchdog_bootstatus", "Watchdog boot status.", registry),
            fw_version: gauge(
                "watchdog_fw_version",
                "Watchdog firmware version.",
                registry,
            ),
            nowayout: gauge("watchdog_nowayout", "Watchdog nowayout setting.", registry),
            timeleft_seconds: gauge(
                "watchdog_timeleft_seconds",
                "Watchdog time left in seconds.",
                registry,
            ),
            timeout_seconds: gauge(
                "watchdog_timeout_seconds",
                "Watchdog timeout in seconds.",
                registry,
            ),
            pretimeout_seconds: gauge(
                "watchdog_pretimeout_seconds",
                "Watchdog pretimeout in seconds.",
                registry,
            ),
            access_cs0: gauge(
                "watchdog_access_cs0",
                "Watchdog access_cs0 value.",
                registry,
            ),
            info: prometheus::register_gauge_vec_with_registry!(
                "watchdog_info",
                "Watchdog identity and status information.",
                &[
                    "name",
                    "options",
                    "identity",
                    "state",
                    "status",
                    "pretimeout_governor"
                ],
                registry
            )
            .or_exit("watchdog_info"),
        }
    }

    fn reset(&self) {
        self.bootstatus.reset();
        self.fw_version.reset();
        self.nowayout.reset();
        self.timeleft_seconds.reset();
        self.timeout_seconds.reset();
        self.pretimeout_seconds.reset();
        self.access_cs0.reset();
        self.info.reset();
    }

    fn collect_device(&self, path: &Path, name: &str, report: &mut CollectionReport) {
        for (attribute, metric) in [
            ("bootstatus", &self.bootstatus),
            ("nowayout", &self.nowayout),
            ("timeleft", &self.timeleft_seconds),
            ("timeout", &self.timeout_seconds),
            ("pretimeout", &self.pretimeout_seconds),
            ("access_cs0", &self.access_cs0),
        ] {
            if let Some(value) = observe_attribute(
                &path.join(attribute),
                Optional(&[]),
                |value| value.parse::<u64>().ok(),
                report,
            ) {
                metric.with_label_values(&[name]).set(prometheus_u64(value));
            }
        }
        // firmware_version is an unsigned field printed with a signed %d by
        // the kernel, just like network carrier change counts.
        if let Some(value) = observe_attribute(
            &path.join("fw_version"),
            Optional(&[]),
            parse_signed_display_u32,
            report,
        ) {
            self.fw_version
                .with_label_values(&[name])
                .set(f64::from(value));
        }
        let Some(identity) = observe_attribute(
            &path.join("identity"),
            Required,
            |value| (!value.is_empty()).then(|| value.to_owned()),
            report,
        ) else {
            return;
        };
        let errors_before = report.error_count();
        let mut text = |attribute: &str| {
            observe_attribute(
                &path.join(attribute),
                Optional(&[]),
                |value| Some(value.to_owned()),
                report,
            )
            .unwrap_or_default()
        };
        let options = text("options");
        let state = text("state");
        let status = text("status");
        let governor = text("pretimeout_governor");
        // Missing optional labels are allowed; unreadable labels are not
        // silently converted into a fabricated identity/status observation.
        if report.error_count() == errors_before {
            self.info
                .with_label_values(&[name, &options, &identity, &state, &status, &governor])
                .set(1.0);
        }
    }
}

fn gauge(name: &'static str, help: &'static str, registry: &Registry) -> GaugeVec {
    prometheus::register_gauge_vec_with_registry!(name, help, &["name"], registry).or_exit(name)
}

static METRICS: OnceLock<WatchdogMetrics> = OnceLock::new();

fn metrics() -> &'static WatchdogMetrics {
    METRICS.get_or_init(|| WatchdogMetrics::new(prometheus::default_registry()))
}

fn update_metrics_from_path(metrics: &WatchdogMetrics, root: &Path) -> CollectionReport {
    metrics.reset();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return CollectionReport::success(),
        Err(_) => return CollectionReport::error(),
    };
    scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            report.record_error();
            return;
        };
        if numbered_name(name, "watchdog") {
            metrics.collect_device(&entry.path(), name, report);
        }
    })
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new(WATCHDOG_PATH))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_watchdog_sysfs_shape_and_preserves_partial_devices() {
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("watchdog0");
        let second = temp.path().join("watchdog1");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        fs::create_dir(temp.path().join("watchdog-invalid")).unwrap();
        for (root, timeout, identity) in [
            (&first, "60", "Example watchdog"),
            (&second, "120", "Other watchdog"),
        ] {
            fs::write(root.join("timeout"), timeout).unwrap();
            fs::write(root.join("identity"), identity).unwrap();
            fs::write(root.join("options"), "0x8180").unwrap();
        }
        fs::write(first.join("timeleft"), "invalid").unwrap();
        fs::write(first.join("fw_version"), "-1").unwrap();
        fs::create_dir(second.join("bootstatus")).unwrap();
        let registry = Registry::new();
        let metrics = WatchdogMetrics::new(&registry);
        let report = update_metrics_from_path(&metrics, temp.path());
        assert_eq!(report.error_count(), 2);
        assert_eq!(
            metrics.fw_version.with_label_values(&["watchdog0"]).get(),
            f64::from(u32::MAX)
        );
        assert_eq!(
            metrics
                .timeout_seconds
                .with_label_values(&["watchdog0"])
                .get(),
            60.0
        );
        assert_eq!(
            metrics
                .timeout_seconds
                .with_label_values(&["watchdog1"])
                .get(),
            120.0
        );
        assert_eq!(
            registry
                .gather()
                .iter()
                .find(|f| f.get_name() == "watchdog_info")
                .unwrap()
                .get_metric()
                .len(),
            2
        );
        assert!(
            prometheus::core::Collector::collect(&metrics.timeleft_seconds)[0]
                .get_metric()
                .is_empty()
        );
        fs::remove_dir_all(first).unwrap();
        fs::remove_dir_all(second.join("bootstatus")).unwrap();
        fs::remove_file(second.join("identity")).unwrap();
        assert_eq!(
            update_metrics_from_path(&metrics, temp.path()).error_count(),
            1
        );
        assert!(
            registry
                .gather()
                .iter()
                .all(|f| f.get_name() != "watchdog_info")
        );
        assert_eq!(
            registry
                .gather()
                .iter()
                .find(|f| f.get_name() == "watchdog_timeout_seconds")
                .unwrap()
                .get_metric()
                .len(),
            1
        );
    }
}
