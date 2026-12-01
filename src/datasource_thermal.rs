use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::{prometheus_i64, prometheus_u64};
use crate::sysfs::{numbered_name, read_i64, read_trimmed, read_u64, scan_entries};
use prometheus::{Gauge, GaugeVec, Registry};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

struct ThermalMetrics {
    zone_temperature_celsius: GaugeVec,
    zone_trip_point_celsius: GaugeVec,
    cooling_device_cur_state: GaugeVec,
    cooling_device_max_state: GaugeVec,
    zone_count: Gauge,
    cooling_device_count: Gauge,
}

impl ThermalMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            zone_temperature_celsius: prometheus::register_gauge_vec_with_registry!(
                "thermal_zone_temperature_celsius",
                "Current temperature of the thermal zone in Celsius",
                &["zone", "type"],
                registry
            )
            .or_exit("thermal_zone_temperature_celsius"),

            zone_trip_point_celsius: prometheus::register_gauge_vec_with_registry!(
                "thermal_zone_trip_point_celsius",
                "Trip point temperature threshold in Celsius",
                &["zone", "type", "trip_point", "trip_type"],
                registry
            )
            .or_exit("thermal_zone_trip_point_celsius"),

            cooling_device_cur_state: prometheus::register_gauge_vec_with_registry!(
                "thermal_cooling_device_cur_state",
                "Current cooling state of the device",
                &["device", "type"],
                registry
            )
            .or_exit("thermal_cooling_device_cur_state"),

            cooling_device_max_state: prometheus::register_gauge_vec_with_registry!(
                "thermal_cooling_device_max_state",
                "Maximum cooling state of the device",
                &["device", "type"],
                registry
            )
            .or_exit("thermal_cooling_device_max_state"),

            zone_count: prometheus::register_gauge_with_registry!(
                "thermal_zone_count",
                "Number of thermal zones",
                registry
            )
            .or_exit("thermal_zone_count"),

            cooling_device_count: prometheus::register_gauge_with_registry!(
                "thermal_cooling_device_count",
                "Number of cooling devices",
                registry
            )
            .or_exit("thermal_cooling_device_count"),
        }
    }
}

static THERMAL_METRICS: OnceLock<ThermalMetrics> = OnceLock::new();

fn metrics() -> &'static ThermalMetrics {
    THERMAL_METRICS.get_or_init(|| ThermalMetrics::new(prometheus::default_registry()))
}

/// Extracts N from a `trip_point_N_temp` filename.
///
/// The prefix and suffix can overlap - `trip_point_temp` starts with one and
/// ends with the other - so slicing on fixed offsets can produce an inverted
/// range and panic. Strip both ends instead.
fn trip_point_index(file_name: &str) -> Option<&str> {
    file_name
        .strip_prefix("trip_point_")
        .and_then(|rest| rest.strip_suffix("_temp"))
        .filter(|index| !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit()))
}

fn update_thermal_zone(
    metrics: &ThermalMetrics,
    zone_path: &Path,
    zone_name: &str,
) -> CollectionReport {
    let Some(zone_type) = read_trimmed(&zone_path.join("type")).filter(|value| !value.is_empty())
    else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    if let Some(millidegrees) = read_i64(&zone_path.join("temp")) {
        metrics
            .zone_temperature_celsius
            .with_label_values(&[zone_name, &zone_type])
            .set(prometheus_i64(millidegrees) / 1_000.0);
    } else {
        report.record_error();
    }
    let Ok(entries) = fs::read_dir(zone_path) else {
        report.record_error();
        return report;
    };
    report.merge(scan_entries(entries, |entry, report| {
        let file_name = entry.file_name();
        let Some(index) = file_name.to_str().and_then(trip_point_index) else {
            return;
        };
        let Some(millidegrees) = read_i64(&entry.path()) else {
            report.record_error();
            return;
        };
        let Some(trip_type) = read_trimmed(&zone_path.join(format!("trip_point_{index}_type")))
            .filter(|value| !value.is_empty())
        else {
            report.record_error();
            return;
        };
        metrics
            .zone_trip_point_celsius
            .with_label_values(&[zone_name, &zone_type, index, &trip_type])
            .set(prometheus_i64(millidegrees) / 1_000.0);
    }));
    report
}

fn update_cooling_device(
    metrics: &ThermalMetrics,
    device_path: &Path,
    device_name: &str,
) -> CollectionReport {
    let Some(device_type) =
        read_trimmed(&device_path.join("type")).filter(|value| !value.is_empty())
    else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    for (attribute, metric) in [
        ("cur_state", &metrics.cooling_device_cur_state),
        ("max_state", &metrics.cooling_device_max_state),
    ] {
        if let Some(value) = read_u64(&device_path.join(attribute)) {
            metric
                .with_label_values(&[device_name, &device_type])
                .set(prometheus_u64(value));
        } else {
            report.record_error();
        }
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new("/sys/class/thermal"))
}

fn update_metrics_from_path(metrics: &ThermalMetrics, base: &Path) -> CollectionReport {
    for metric in [
        &metrics.zone_temperature_celsius,
        &metrics.zone_trip_point_celsius,
        &metrics.cooling_device_cur_state,
        &metrics.cooling_device_max_state,
    ] {
        metric.reset();
    }
    let Ok(entries) = fs::read_dir(base) else {
        metrics.zone_count.set(f64::NAN);
        metrics.cooling_device_count.set(f64::NAN);
        return CollectionReport::error();
    };
    let mut zones = 0;
    let mut devices = 0;
    let report = scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { return };
        let is_zone = numbered_name(name, "thermal_zone");
        if !is_zone && !numbered_name(name, "cooling_device") {
            return;
        }
        let Ok(path) = fs::canonicalize(entry.path()) else {
            report.record_error();
            return;
        };
        if is_zone {
            zones += 1;
            report.merge(update_thermal_zone(metrics, &path, name));
        } else {
            devices += 1;
            report.merge(update_cooling_device(metrics, &path, name));
        }
    });
    metrics.zone_count.set(prometheus_u64(zones));
    metrics.cooling_device_count.set(prometheus_u64(devices));
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn thermal_snapshot_reports_bad_attributes_and_keeps_good_measurements() {
        let dir = TempDir::new().unwrap();
        let zone = dir.path().join("thermal_zone7");
        let device = dir.path().join("cooling_device2");
        fs::create_dir(&zone).unwrap();
        fs::create_dir(&device).unwrap();
        for (path, fields) in [
            (
                &zone,
                &[
                    ("type", "x86_pkg_temp"),
                    ("temp", "55000"),
                    ("trip_point_0_temp", "100000"),
                    ("trip_point_0_type", "critical"),
                    ("trip_point_1_temp", "bad"),
                    ("trip_point_temp", "0"),
                ][..],
            ),
            (
                &device,
                &[
                    ("type", "Processor"),
                    ("cur_state", "2"),
                    ("max_state", "10"),
                ][..],
            ),
        ] {
            for (file, value) in fields {
                fs::write(path.join(file), value).unwrap();
            }
        }
        let metrics = ThermalMetrics::new(&Registry::new());
        assert_eq!(
            update_metrics_from_path(&metrics, dir.path()).error_count(),
            1
        );
        assert_eq!(
            metrics
                .zone_temperature_celsius
                .with_label_values(&["thermal_zone7", "x86_pkg_temp"])
                .get(),
            55.0
        );
        assert_eq!(
            metrics
                .zone_trip_point_celsius
                .with_label_values(&["thermal_zone7", "x86_pkg_temp", "0", "critical"])
                .get(),
            100.0
        );
        assert_eq!(
            metrics
                .cooling_device_cur_state
                .with_label_values(&["cooling_device2", "Processor"])
                .get(),
            2.0
        );
        assert_eq!(
            metrics
                .cooling_device_max_state
                .with_label_values(&["cooling_device2", "Processor"])
                .get(),
            10.0
        );
        assert_eq!(metrics.zone_count.get(), 1.0);
        assert_eq!(metrics.cooling_device_count.get(), 1.0);
        fs::remove_dir_all(zone).unwrap();
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        assert_eq!(metrics.zone_count.get(), 0.0);
        assert_eq!(
            prometheus::core::Collector::collect(&metrics.zone_temperature_celsius)[0].get_metric(),
            &[] as &[prometheus::proto::Metric]
        );
    }

    #[test]
    fn trip_point_index_requires_nonempty_numeric_channel() {
        assert_eq!(trip_point_index("trip_point_0_temp"), Some("0"));
        assert_eq!(trip_point_index("trip_point_12_temp"), Some("12"));
        for name in [
            "trip_point_temp",
            "trip_point__temp",
            "trip_point_x_temp",
            "trip_point_0_type",
            "temp",
        ] {
            assert_eq!(trip_point_index(name), None);
        }
    }
}
