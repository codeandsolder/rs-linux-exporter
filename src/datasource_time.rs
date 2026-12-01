use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::sysfs::AttributeAvailability::{Optional, Required};
use crate::sysfs::{numbered_name, observe_attribute, scan_named_directory};
use prometheus::{Gauge, GaugeVec, Registry};
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

const CLOCKSOURCE_PATH: &str = "/sys/devices/system/clocksource";

struct TimeMetrics {
    seconds: Gauge,
    clocksource_available: GaugeVec,
    clocksource_current: GaugeVec,
}

impl TimeMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            seconds: prometheus::register_gauge_with_registry!(
                "time_seconds",
                "System time in seconds since the Unix epoch.",
                registry
            )
            .or_exit("time_seconds"),
            clocksource_available: prometheus::register_gauge_vec_with_registry!(
                "time_clocksource_available_info",
                "Available kernel clocksources.",
                &["device", "clocksource"],
                registry
            )
            .or_exit("time_clocksource_available_info"),
            clocksource_current: prometheus::register_gauge_vec_with_registry!(
                "time_clocksource_current_info",
                "Current kernel clocksource.",
                &["device", "clocksource"],
                registry
            )
            .or_exit("time_clocksource_current_info"),
        }
    }

    fn collect_device(&self, path: &Path, device: &str, report: &mut CollectionReport) {
        if let Some(current) = observe_attribute(
            &path.join("current_clocksource"),
            Required,
            |value| {
                let mut fields = value.split_whitespace();
                let name = fields.next()?;
                fields.next().is_none().then(|| name.to_owned())
            },
            report,
        ) {
            self.clocksource_current
                .with_label_values(&[device, &current])
                .set(1.0);
        }
        if let Some(available) = observe_attribute(
            &path.join("available_clocksource"),
            Required,
            |value| {
                Some(
                    value
                        .split_whitespace()
                        .map(str::to_owned)
                        .collect::<Vec<_>>(),
                )
            },
            report,
        ) {
            for source in available {
                self.clocksource_available
                    .with_label_values(&[device, &source])
                    .set(1.0);
            }
        }
    }
}

static METRICS: OnceLock<TimeMetrics> = OnceLock::new();

fn metrics() -> &'static TimeMetrics {
    METRICS.get_or_init(|| TimeMetrics::new(prometheus::default_registry()))
}

fn update_clocksources(metrics: &TimeMetrics, root: &Path) -> CollectionReport {
    metrics.clocksource_available.reset();
    metrics.clocksource_current.reset();
    scan_named_directory(root, Optional(&[]), |name, path, report| {
        if numbered_name(name, "clocksource") {
            metrics.collect_device(path, name, report);
        }
    })
}

fn epoch_seconds(time: SystemTime) -> f64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_secs_f64(),
        Err(error) => -error.duration().as_secs_f64(),
    }
}

pub fn update_metrics() -> CollectionReport {
    let metrics = metrics();
    metrics.seconds.set(epoch_seconds(SystemTime::now()));
    update_clocksources(metrics, Path::new(CLOCKSOURCE_PATH))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::Duration;

    #[test]
    fn clocksource_fields_and_devices_survive_independent_failures() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::new();
        let metrics = TimeMetrics::new(&registry);
        let first = temp.path().join("clocksource0");
        let second = temp.path().join("clocksource1");
        fs::create_dir(&first).unwrap();
        fs::create_dir(&second).unwrap();
        fs::create_dir(temp.path().join("clocksource-invalid")).unwrap();
        fs::write(first.join("current_clocksource"), "tsc").unwrap();
        fs::write(first.join("available_clocksource"), "tsc hpet acpi_pm").unwrap();
        fs::write(second.join("current_clocksource"), "broken value").unwrap();
        fs::write(second.join("available_clocksource"), "arch_timer").unwrap();
        assert_eq!(update_clocksources(&metrics, temp.path()).error_count(), 1);
        assert_eq!(
            metrics
                .clocksource_current
                .with_label_values(&["clocksource0", "tsc"])
                .get(),
            1.0
        );
        assert_eq!(
            metrics
                .clocksource_available
                .with_label_values(&["clocksource1", "arch_timer"])
                .get(),
            1.0
        );
        assert_eq!(
            registry
                .gather()
                .iter()
                .find(|f| f.name() == "time_clocksource_available_info")
                .unwrap()
                .get_metric()
                .len(),
            4
        );
        fs::remove_dir_all(first).unwrap();
        fs::write(second.join("current_clocksource"), "arch_timer").unwrap();
        fs::remove_file(second.join("available_clocksource")).unwrap();
        assert_eq!(update_clocksources(&metrics, temp.path()).error_count(), 1);
        assert_eq!(
            metrics
                .clocksource_current
                .with_label_values(&["clocksource1", "arch_timer"])
                .get(),
            1.0
        );
        assert_eq!(
            prometheus::core::Collector::collect(&metrics.clocksource_available)[0].get_metric(),
            &[] as &[prometheus::proto::Metric]
        );
    }

    #[test]
    fn unix_time_preserves_pre_epoch_values() {
        assert_eq!(epoch_seconds(UNIX_EPOCH + Duration::from_millis(1500)), 1.5);
        assert_eq!(
            epoch_seconds(UNIX_EPOCH - Duration::from_millis(1500)),
            -1.5
        );
    }
}
