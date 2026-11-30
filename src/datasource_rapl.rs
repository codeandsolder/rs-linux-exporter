use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::prometheus_u64;
use crate::sysfs::{read_trimmed, read_u64};
use prometheus::{GaugeVec, Registry};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

struct RaplMetrics {
    energy_joules: GaugeVec,
    max_energy_joules: GaugeVec,
}

impl RaplMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            energy_joules: prometheus::register_gauge_vec_with_registry!(
                "rapl_energy_joules",
                "Current energy counter in Joules (wraps at max_energy_joules)",
                &["zone", "name"],
                registry
            )
            .or_exit("rapl_energy_joules"),

            max_energy_joules: prometheus::register_gauge_vec_with_registry!(
                "rapl_max_energy_joules",
                "Maximum energy counter range in Joules before wrap",
                &["zone", "name"],
                registry
            )
            .or_exit("rapl_max_energy_joules"),
        }
    }
}

static RAPL_METRICS: OnceLock<RaplMetrics> = OnceLock::new();

fn metrics() -> &'static RaplMetrics {
    RAPL_METRICS.get_or_init(|| RaplMetrics::new(prometheus::default_registry()))
}

fn is_rapl_zone(name: &str) -> bool {
    let Some((driver, indices)) = name.split_once(':') else {
        return false;
    };
    let rapl_driver = driver == "intel-rapl"
        || driver.starts_with("intel-rapl-")
        || driver == "amd-rapl"
        || driver.starts_with("amd-rapl-");
    rapl_driver
        && indices
            .split(':')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

fn update_rapl_zone(metrics: &RaplMetrics, zone_path: &Path, zone_id: &str) -> CollectionReport {
    let Some(name) = read_trimmed(&zone_path.join("name")).filter(|name| !name.is_empty()) else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    // Energy counters are in microjoules; each independently readable field
    // remains useful when the other attribute is inaccessible.
    for (attribute, metric) in [
        ("energy_uj", &metrics.energy_joules),
        ("max_energy_range_uj", &metrics.max_energy_joules),
    ] {
        if let Some(value) = read_u64(&zone_path.join(attribute)) {
            metric
                .with_label_values(&[zone_id, &name])
                .set(prometheus_u64(value) / 1_000_000.0);
        } else {
            report.record_error();
        }
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new("/sys/class/powercap"))
}

fn update_metrics_from_path(metrics: &RaplMetrics, base: &Path) -> CollectionReport {
    metrics.energy_joules.reset();
    metrics.max_energy_joules.reset();

    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    // Every registered powercap zone has a flat sysfs class entry, including
    // subzones at arbitrary depth. Walking each entry exactly once avoids
    // duplicate reads and assumptions about nesting or transport.
    for entry in entries {
        let Ok(entry) = entry else {
            report.record_error();
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if is_rapl_zone(&name) {
            report.merge(update_rapl_zone(metrics, &entry.path(), &name));
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_rapl_zone(dir: &Path, zone_id: &str, name: &str, energy: u64) -> std::path::PathBuf {
        let zone_dir = dir.join(zone_id);
        fs::create_dir_all(&zone_dir).expect("zone directory");
        fs::write(zone_dir.join("name"), format!("{name}\n")).expect("zone name");
        fs::write(zone_dir.join("energy_uj"), format!("{energy}\n")).expect("energy");
        fs::write(zone_dir.join("max_energy_range_uj"), "262143328850\n").expect("range");
        zone_dir
    }

    #[test]
    fn every_flat_class_zone_is_read_once_including_deep_and_mmio_zones() {
        let dir = TempDir::new().expect("fixture");
        let registry = Registry::new();
        let metrics = RaplMetrics::new(&registry);
        for (id, name, energy) in [
            ("intel-rapl:0", "package-0", 1_000_000),
            ("intel-rapl:0:0", "core", 500_000),
            ("intel-rapl:0:0:0", "deep", 250_000),
            ("intel-rapl-mmio:0:1", "dram", 125_000),
            ("amd-rapl:0", "package-0", 2_000_000),
        ] {
            let _zone = create_rapl_zone(dir.path(), id, name, energy);
        }
        fs::create_dir_all(dir.path().join("intel-rapl")).expect("control type");
        fs::create_dir_all(dir.path().join("intel-rapl:0:")).expect("invalid zone");
        fs::create_dir_all(dir.path().join("other:0")).expect("other driver");
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        let families = registry.gather();
        let energy = families
            .iter()
            .find(|family| family.name() == "rapl_energy_joules")
            .expect("energy");
        assert_eq!(energy.get_metric().len(), 5);
        assert_eq!(
            metrics
                .energy_joules
                .with_label_values(&["intel-rapl:0:0:0", "deep"])
                .get(),
            0.25
        );
        assert_eq!(
            metrics
                .energy_joules
                .with_label_values(&["intel-rapl-mmio:0:1", "dram"])
                .get(),
            0.125
        );
        assert_eq!(
            metrics
                .max_energy_joules
                .with_label_values(&["amd-rapl:0", "package-0"])
                .get(),
            262_143.328_85
        );
    }

    #[test]
    fn malformed_fields_report_partial_failure_and_vanished_zones_are_removed() {
        let dir = TempDir::new().expect("fixture");
        let registry = Registry::new();
        let metrics = RaplMetrics::new(&registry);
        let first = create_rapl_zone(dir.path(), "intel-rapl:0", "package", 1_000_000);
        let second = create_rapl_zone(dir.path(), "intel-rapl:0:0", "core", 2_000_000);
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        fs::remove_dir_all(first).expect("removed zone");
        fs::write(second.join("energy_uj"), "invalid\n").expect("malformed field");
        assert_eq!(
            update_metrics_from_path(&metrics, dir.path()).error_count(),
            1
        );
        let families = registry.gather();
        assert!(
            !families
                .iter()
                .any(|family| family.name() == "rapl_energy_joules")
        );
        let max = families
            .iter()
            .find(|family| family.name() == "rapl_max_energy_joules")
            .expect("range");
        assert_eq!(max.get_metric().len(), 1);
    }
}
