use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::prometheus_i64;
use crate::sysfs::AttributeAvailability::{Optional, Required};
use crate::sysfs::{observe_attribute, scan_entries};
use prometheus::{GaugeVec, Registry};
use rustix::io::Errno;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

struct PowerSupplyMetrics {
    info: GaugeVec,
    online: GaugeVec,
    status: GaugeVec,
    capacity_percent: GaugeVec,
    voltage_volts: GaugeVec,
    current_amps: GaugeVec,
    power_watts: GaugeVec,
    energy_wh: GaugeVec,
    charge_ah: GaugeVec,
    temperature_celsius: GaugeVec,
    cycle_count: GaugeVec,
    charge_limit_percent: GaugeVec,
}

impl PowerSupplyMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            info: prometheus::register_gauge_vec_with_registry!(
                "power_supply_info",
                "Power supply information",
                &["name", "type"],
                registry
            )
            .or_exit("power_supply_info"),

            online: prometheus::register_gauge_vec_with_registry!(
                "power_supply_online",
                "Power supply online status (1 = online, 0 = offline)",
                &["name", "type"],
                registry
            )
            .or_exit("power_supply_online"),

            status: prometheus::register_gauge_vec_with_registry!(
                "power_supply_status",
                "Battery status (1 = active for given state)",
                &["name", "status"],
                registry
            )
            .or_exit("power_supply_status"),

            capacity_percent: prometheus::register_gauge_vec_with_registry!(
                "power_supply_capacity_percent",
                "Battery capacity in percent",
                &["name"],
                registry
            )
            .or_exit("power_supply_capacity_percent"),

            voltage_volts: prometheus::register_gauge_vec_with_registry!(
                "power_supply_voltage_volts",
                "Power supply voltage in Volts",
                &["name", "measurement"],
                registry
            )
            .or_exit("power_supply_voltage_volts"),

            current_amps: prometheus::register_gauge_vec_with_registry!(
                "power_supply_current_amps",
                "Power supply current in Amps (batteries: positive charging, negative discharging)",
                &["name", "measurement"],
                registry
            )
            .or_exit("power_supply_current_amps"),

            power_watts: prometheus::register_gauge_vec_with_registry!(
                "power_supply_power_watts",
                "Power supply power in Watts",
                &["name"],
                registry
            )
            .or_exit("power_supply_power_watts"),

            energy_wh: prometheus::register_gauge_vec_with_registry!(
                "power_supply_energy_wh",
                "Battery energy in Watt-hours",
                &["name", "measurement"],
                registry
            )
            .or_exit("power_supply_energy_wh"),

            charge_ah: prometheus::register_gauge_vec_with_registry!(
                "power_supply_charge_ah",
                "Battery charge in Amp-hours",
                &["name", "measurement"],
                registry
            )
            .or_exit("power_supply_charge_ah"),

            temperature_celsius: prometheus::register_gauge_vec_with_registry!(
                "power_supply_temperature_celsius",
                "Power supply temperature in Celsius",
                &["name"],
                registry
            )
            .or_exit("power_supply_temperature_celsius"),

            cycle_count: prometheus::register_gauge_vec_with_registry!(
                "power_supply_cycle_count",
                "Battery charge/discharge cycle count when reported by the kernel",
                &["name"],
                registry
            )
            .or_exit("power_supply_cycle_count"),
            charge_limit_percent: prometheus::register_gauge_vec_with_registry!(
                "power_supply_charge_limit_percent",
                "Configured battery charge ceiling when exposed by power_supply sysfs",
                &["name"],
                registry
            )
            .or_exit("power_supply_charge_limit_percent"),
        }
    }
}

static POWER_SUPPLY_METRICS: OnceLock<PowerSupplyMetrics> = OnceLock::new();

fn metrics() -> &'static PowerSupplyMetrics {
    POWER_SUPPLY_METRICS.get_or_init(|| PowerSupplyMetrics::new(prometheus::default_registry()))
}

fn supply_current_amps(
    supply_type: &str,
    status: Option<&str>,
    current_microamps: Option<i64>,
    power_microwatts: Option<i64>,
    voltage_microvolts: Option<i64>,
) -> Option<f64> {
    if supply_type != "Battery" {
        return current_microamps.map(|current| prometheus_i64(current) / 1_000_000.0);
    }

    // Some batteries (including the ASUS G14) provide power_now and
    // voltage_now but no current_now. µW / µV already gives amperes.
    let current = if let Some(current) = current_microamps {
        prometheus_i64(current) / 1_000_000.0
    } else if matches!(status, Some("Charging" | "Discharging")) {
        let voltage = voltage_microvolts?;
        if voltage <= 0 {
            return None;
        }
        prometheus_i64(power_microwatts?) / prometheus_i64(voltage)
    } else {
        // An unsigned power_now cannot reveal direction by itself.
        return None;
    };

    // Different battery drivers expose current_now with different polarities.
    // The battery's status supplies the direction; retain raw readings when
    // the kernel does not report a charging/discharging direction.
    match status {
        Some("Charging") => Some(current.abs()),
        Some("Discharging") => Some(-current.abs()),
        _ => Some(current),
    }
}

// The power_supply core permits drivers to have no current data for a
// property, including an unplugged battery. Malformed returned data and
// transient I/O failures remain collection errors.
const OPTIONAL_PROPERTY: crate::sysfs::AttributeAvailability<'static> =
    Optional(&[Errno::NODATA, Errno::NODEV, Errno::INVAL, Errno::NOTSUP]);

fn read_property(path: &Path, report: &mut CollectionReport) -> Option<i64> {
    observe_attribute(
        path,
        OPTIONAL_PROPERTY,
        |value| value.parse::<i64>().ok(),
        report,
    )
}

fn update_battery_policy(
    metrics: &PowerSupplyMetrics,
    supply_path: &Path,
    supply_name: &str,
    report: &mut CollectionReport,
) {
    if let Some(cycles) = read_property(&supply_path.join("cycle_count"), report) {
        if cycles >= 0 {
            metrics
                .cycle_count
                .with_label_values(&[supply_name])
                .set(prometheus_i64(cycles));
        } else if cycles != -1 {
            report.record_error();
        }
    }
    if let Some(limit) = read_property(&supply_path.join("charge_control_end_threshold"), report) {
        if (0..=100).contains(&limit) {
            metrics
                .charge_limit_percent
                .with_label_values(&[supply_name])
                .set(prometheus_i64(limit));
        } else {
            report.record_error();
        }
    }
}

fn update_electrical_measurements(
    metrics: &PowerSupplyMetrics,
    supply_path: &Path,
    supply_name: &str,
    supply_type: &str,
    status: Option<&str>,
    report: &mut CollectionReport,
) {
    // Voltage (microvolts -> volts)
    let voltage_now = read_property(&supply_path.join("voltage_now"), report);
    if let Some(voltage) = voltage_now {
        metrics
            .voltage_volts
            .with_label_values(&[supply_name, "now"])
            .set(prometheus_i64(voltage) / 1_000_000.0);
    }
    if let Some(voltage) = read_property(&supply_path.join("voltage_min_design"), report) {
        metrics
            .voltage_volts
            .with_label_values(&[supply_name, "min_design"])
            .set(prometheus_i64(voltage) / 1_000_000.0);
    }

    let power_now = read_property(&supply_path.join("power_now"), report);
    // Battery current is positive when charging and negative when discharging;
    // other supplies retain the kernel's raw sign and measurement semantics.
    if let Some(current) = supply_current_amps(
        supply_type,
        status,
        read_property(&supply_path.join("current_now"), report),
        power_now,
        voltage_now,
    ) {
        metrics
            .current_amps
            .with_label_values(&[supply_name, "now"])
            .set(current);
    }

    // Power (microwatts -> watts)
    if let Some(power) = power_now {
        metrics
            .power_watts
            .with_label_values(&[supply_name])
            .set(prometheus_i64(power) / 1_000_000.0);
    }
}

fn update_power_supply(
    metrics: &PowerSupplyMetrics,
    supply_path: &Path,
    supply_name: &str,
) -> CollectionReport {
    let mut report = CollectionReport::success();

    // Read supply type (Battery, Mains, UPS, USB)
    let Some(supply_type) = observe_attribute(
        &supply_path.join("type"),
        Required,
        |value| (!value.is_empty()).then(|| value.to_owned()),
        &mut report,
    ) else {
        return report;
    };

    // Set info metric
    metrics
        .info
        .with_label_values(&[supply_name, &supply_type])
        .set(1.0);

    // Online status (for AC/Mains)
    if let Some(online) = observe_attribute(
        &supply_path.join("online"),
        OPTIONAL_PROPERTY,
        |value| match value {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        },
        &mut report,
    ) {
        metrics
            .online
            .with_label_values(&[supply_name, &supply_type])
            .set(f64::from(online));
    }

    // Battery status (Charging, Discharging, Not charging, Full)
    let status = observe_attribute(
        &supply_path.join("status"),
        OPTIONAL_PROPERTY,
        |value| (!value.is_empty()).then(|| value.to_owned()),
        &mut report,
    );
    if let Some(status) = status.as_deref() {
        let known = ["Charging", "Discharging", "Not charging", "Full", "Unknown"];
        for state in known {
            metrics
                .status
                .with_label_values(&[supply_name, state])
                .set(f64::from(status == state));
        }
        if !known.contains(&status) {
            metrics
                .status
                .with_label_values(&[supply_name, status])
                .set(1.0);
        }
    }

    // Capacity (0-100%)
    if let Some(capacity) = read_property(&supply_path.join("capacity"), &mut report) {
        if (0..=100).contains(&capacity) {
            metrics
                .capacity_percent
                .with_label_values(&[supply_name])
                .set(prometheus_i64(capacity));
        } else {
            report.record_error();
        }
    }

    update_electrical_measurements(
        metrics,
        supply_path,
        supply_name,
        &supply_type,
        status.as_deref(),
        &mut report,
    );

    for (prefix, metric) in [
        ("energy", &metrics.energy_wh),
        ("charge", &metrics.charge_ah),
    ] {
        for kind in ["now", "full", "full_design"] {
            if let Some(value) =
                read_property(&supply_path.join(format!("{prefix}_{kind}")), &mut report)
            {
                metric
                    .with_label_values(&[supply_name, kind])
                    .set(prometheus_i64(value) / 1_000_000.0);
            }
        }
    }

    update_battery_policy(metrics, supply_path, supply_name, &mut report);

    // Temperature (tenths of degree Celsius -> Celsius)
    if let Some(temp) = read_property(&supply_path.join("temp"), &mut report) {
        metrics
            .temperature_celsius
            .with_label_values(&[supply_name])
            .set(prometheus_i64(temp) / 10.0);
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    // Batteries and USB supplies are hot-pluggable. Clear first so a sysfs
    // failure cannot keep a removed supply alive in the registry.
    let metrics = metrics();
    metrics.info.reset();
    metrics.online.reset();
    metrics.status.reset();
    metrics.capacity_percent.reset();
    metrics.voltage_volts.reset();
    metrics.current_amps.reset();
    metrics.power_watts.reset();
    metrics.energy_wh.reset();
    metrics.charge_ah.reset();
    metrics.temperature_celsius.reset();
    metrics.cycle_count.reset();
    metrics.charge_limit_percent.reset();

    let base = Path::new("/sys/class/power_supply");
    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };

    scan_entries(entries, |entry, report| {
        let Ok(name) = entry.file_name().into_string() else {
            report.record_error();
            return;
        };
        let Ok(path) = fs::canonicalize(entry.path()) else {
            report.record_error();
            return;
        };
        report.merge(update_power_supply(metrics, &path, &name));
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_battery(dir: &Path, name: &str, capacity: i64, status: &str) -> std::path::PathBuf {
        let supply_dir = dir.join(name);
        fs::create_dir_all(&supply_dir).unwrap();
        fs::write(supply_dir.join("type"), "Battery\n").unwrap();
        fs::write(supply_dir.join("capacity"), format!("{capacity}\n")).unwrap();
        fs::write(supply_dir.join("status"), format!("{status}\n")).unwrap();
        supply_dir
    }

    fn create_ac_adapter(dir: &Path, name: &str, online: i64) -> std::path::PathBuf {
        let supply_dir = dir.join(name);
        fs::create_dir_all(&supply_dir).unwrap();
        fs::write(supply_dir.join("type"), "Mains\n").unwrap();
        fs::write(supply_dir.join("online"), format!("{online}\n")).unwrap();
        supply_dir
    }

    #[test]
    fn test_battery_current_direction_normalizes_both_raw_polarities() {
        for (status, expected) in [("Charging", 1.5), ("Discharging", -1.5)] {
            for raw in [-1_500_000, 1_500_000] {
                assert_eq!(
                    supply_current_amps("Battery", Some(status), Some(raw), None, None),
                    Some(expected)
                );
            }
        }
    }

    #[test]
    fn test_battery_current_from_power_and_voltage() {
        assert_eq!(
            supply_current_amps(
                "Battery",
                Some("Charging"),
                None,
                Some(12_000_000),
                Some(12_000_000)
            ),
            Some(1.0)
        );
        assert_eq!(
            supply_current_amps(
                "Battery",
                Some("Discharging"),
                None,
                Some(12_000_000),
                Some(12_000_000)
            ),
            Some(-1.0)
        );
        assert_eq!(
            supply_current_amps(
                "Battery",
                Some("Discharging"),
                None,
                Some(12_000_000),
                Some(0)
            ),
            None
        );
        assert_eq!(
            supply_current_amps("Battery", None, None, Some(12_000_000), Some(12_000_000)),
            None
        );
    }

    #[test]
    fn test_current_fallback_does_not_change_other_supply_semantics() {
        assert_eq!(
            supply_current_amps(
                "USB",
                Some("Discharging"),
                Some(3_250_000),
                Some(12_000_000),
                Some(12_000_000)
            ),
            Some(3.25)
        );
        assert_eq!(
            supply_current_amps("USB", None, None, Some(12_000_000), Some(12_000_000)),
            None
        );
        assert_eq!(
            supply_current_amps("Battery", None, Some(-123_000), None, None),
            Some(-0.123)
        );
    }

    #[test]
    fn test_battery_current_emitted_from_sysfs_power_without_current_file() {
        let dir = TempDir::new().unwrap();
        let supply = create_battery(dir.path(), "BAT_SIGNED", 85, "Discharging");
        fs::write(supply.join("voltage_now"), "12000000\n").unwrap();
        fs::write(supply.join("power_now"), "12000000\n").unwrap();
        let metrics = PowerSupplyMetrics::new(&Registry::new());
        assert!(update_power_supply(&metrics, &supply, "BAT_SIGNED").is_success());
        assert_eq!(
            metrics
                .current_amps
                .with_label_values(&["BAT_SIGNED", "now"])
                .get(),
            -1.0
        );
    }

    #[test]
    fn battery_and_ac_publish_values_and_report_invalid_capacity() {
        let dir = TempDir::new().unwrap();
        let metrics = PowerSupplyMetrics::new(&Registry::new());
        let supply = create_battery(dir.path(), "BAT0", 85, "Charging");
        let ac = create_ac_adapter(dir.path(), "AC0", 1);
        for (file, value) in [
            ("voltage_now", "12500000"),
            ("current_now", "1500000"),
            ("energy_now", "30000000"),
            ("energy_full", "40000000"),
            ("energy_full_design", "45000000"),
            ("charge_now", "2500000"),
            ("charge_control_end_threshold", "80"),
        ] {
            fs::write(supply.join(file), value).unwrap();
        }
        assert!(update_power_supply(&metrics, &supply, "BAT0").is_success());
        assert!(update_power_supply(&metrics, &ac, "AC0").is_success());
        assert_eq!(
            metrics
                .voltage_volts
                .with_label_values(&["BAT0", "now"])
                .get(),
            12.5
        );
        assert_eq!(
            metrics
                .current_amps
                .with_label_values(&["BAT0", "now"])
                .get(),
            1.5
        );
        assert_eq!(
            metrics.energy_wh.with_label_values(&["BAT0", "now"]).get(),
            30.0
        );
        assert_eq!(
            metrics.energy_wh.with_label_values(&["BAT0", "full"]).get(),
            40.0
        );
        assert_eq!(
            metrics
                .energy_wh
                .with_label_values(&["BAT0", "full_design"])
                .get(),
            45.0
        );
        assert_eq!(
            metrics.charge_ah.with_label_values(&["BAT0", "now"]).get(),
            2.5
        );
        assert_eq!(
            metrics
                .charge_limit_percent
                .with_label_values(&["BAT0"])
                .get(),
            80.0
        );
        assert_eq!(
            metrics.online.with_label_values(&["AC0", "Mains"]).get(),
            1.0
        );
        fs::write(supply.join("capacity"), "101").unwrap();
        assert_eq!(
            update_power_supply(&metrics, &supply, "BAT0").error_count(),
            1
        );
    }

    #[test]
    fn missing_type_does_not_fabricate_supply_identity() {
        let dir = TempDir::new().unwrap();
        let registry = Registry::new();
        let metrics = PowerSupplyMetrics::new(&registry);
        assert!(!update_power_supply(&metrics, dir.path(), "BAT0").is_success());
        assert_eq!(
            registry.gather(),
            [] as [prometheus::proto::MetricFamily; 0]
        );
    }
    #[test]
    fn malformed_optional_properties_report_errors_without_losing_valid_values() {
        let dir = TempDir::new().unwrap();
        let supply = create_battery(dir.path(), "BAT0", 81, "Charging");
        fs::write(supply.join("current_now"), "broken").unwrap();
        fs::write(supply.join("voltage_now"), "10000000").unwrap();
        fs::write(supply.join("power_now"), "15000000").unwrap();
        fs::write(supply.join("online"), "2").unwrap();
        fs::write(supply.join("charge_control_end_threshold"), "101").unwrap();
        fs::write(supply.join("cycle_count"), "-1").unwrap();
        fs::create_dir(supply.join("energy_now")).unwrap();
        let registry = Registry::new();
        let metrics = PowerSupplyMetrics::new(&registry);
        let report = update_power_supply(&metrics, &supply, "BAT0");
        assert_eq!(report.error_count(), 4);
        assert_eq!(
            metrics.capacity_percent.with_label_values(&["BAT0"]).get(),
            81.0
        );
        assert_eq!(
            metrics
                .current_amps
                .with_label_values(&["BAT0", "now"])
                .get(),
            1.5
        );
        let families = registry.gather();
        assert!(families.iter().all(|family| !matches!(
            family.name(),
            "power_supply_online"
                | "power_supply_charge_limit_percent"
                | "power_supply_cycle_count"
                | "power_supply_energy_wh"
        )));
    }
}
