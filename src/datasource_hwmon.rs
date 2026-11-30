use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::prometheus_i64;
use crate::sysfs::{read_i64, read_trimmed};
use prometheus::{GaugeVec, Registry};
use std::path::Path;
use std::sync::OnceLock;
use std::{fs, io};

struct HwmonMetrics {
    temperature_celsius: GaugeVec,
    fan_rpm: GaugeVec,
    voltage_volts: GaugeVec,
    power_watts: GaugeVec,
    current_amps: GaugeVec,
    frequency_hertz: GaugeVec,
    temperature_threshold_celsius: GaugeVec,
    alarm: GaugeVec,
}

impl HwmonMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            temperature_celsius: prometheus::register_gauge_vec_with_registry!(
                "hwmon_temperature_celsius",
                "Hardware monitor temperature sensor reading in Celsius",
                &["chip", "chip_id", "sensor", "sensor_id"],
                registry
            )
            .or_exit("hwmon_temperature_celsius"),

            fan_rpm: prometheus::register_gauge_vec_with_registry!(
                "hwmon_fan_rpm",
                "Hardware monitor fan speed in RPM",
                &["chip", "chip_id", "sensor", "sensor_id"],
                registry
            )
            .or_exit("hwmon_fan_rpm"),

            voltage_volts: prometheus::register_gauge_vec_with_registry!(
                "hwmon_voltage_volts",
                "Hardware monitor voltage reading in Volts",
                &["chip", "chip_id", "sensor", "sensor_id"],
                registry
            )
            .or_exit("hwmon_voltage_volts"),

            power_watts: prometheus::register_gauge_vec_with_registry!(
                "hwmon_power_watts",
                "Hardware monitor power reading in Watts",
                &["chip", "chip_id", "sensor", "sensor_id"],
                registry
            )
            .or_exit("hwmon_power_watts"),

            current_amps: prometheus::register_gauge_vec_with_registry!(
                "hwmon_current_amps",
                "Hardware monitor current reading in Amps",
                &["chip", "chip_id", "sensor", "sensor_id"],
                registry
            )
            .or_exit("hwmon_current_amps"),

            frequency_hertz: prometheus::register_gauge_vec_with_registry!(
                "hwmon_frequency_hertz",
                "Hardware monitor frequency sensor reading in Hertz",
                &["chip", "chip_id", "sensor", "sensor_id"],
                registry
            )
            .or_exit("hwmon_frequency_hertz"),

            temperature_threshold_celsius: prometheus::register_gauge_vec_with_registry!(
                "hwmon_temperature_threshold_celsius",
                "Hardware monitor temperature threshold in Celsius",
                &["chip", "chip_id", "sensor", "sensor_id", "threshold"],
                registry
            )
            .or_exit("hwmon_temperature_threshold_celsius"),

            alarm: prometheus::register_gauge_vec_with_registry!(
                "hwmon_alarm",
                "Hardware monitor alarm state (1 = asserted)",
                &["chip", "chip_id", "sensor", "sensor_id", "kind"],
                registry
            )
            .or_exit("hwmon_alarm"),
        }
    }
}

static HWMON_METRICS: OnceLock<HwmonMetrics> = OnceLock::new();

fn metrics() -> &'static HwmonMetrics {
    HWMON_METRICS.get_or_init(|| HwmonMetrics::new(prometheus::default_registry()))
}

fn get_sensor_label(hwmon_dir: &Path, sensor_id: &str, report: &mut CollectionReport) -> String {
    // Linux's hwmon ABI uses temp1_label, in0_label, etc. There is no
    // underscore between the sensor type and its channel number.
    match fs::read_to_string(hwmon_dir.join(format!("{sensor_id}_label"))) {
        Ok(value) if !value.trim().is_empty() => value.trim().to_owned(),
        Ok(_) => sensor_id.to_owned(),
        Err(error) if error.kind() == io::ErrorKind::NotFound => sensor_id.to_owned(),
        Err(_) => {
            report.record_error();
            sensor_id.to_owned()
        }
    }
}

fn sensor_index<'a>(file_name: &'a str, prefix: &str, suffix: &str) -> Option<&'a str> {
    file_name
        .strip_prefix(prefix)
        .and_then(|value| value.strip_suffix(suffix))
        .filter(|index| !index.is_empty() && index.chars().all(|ch| ch.is_ascii_digit()))
}

fn temperature_threshold_kind(file_name: &str) -> Option<(&str, &str)> {
    const KINDS: &[&str] = &["min", "max", "crit", "lcrit", "emergency"];
    let rest = file_name.strip_prefix("temp")?;
    let split = rest.find('_')?;
    let (index, suffix) = rest.split_at(split);
    let kind = suffix.strip_prefix('_')?;
    (!index.is_empty() && index.chars().all(|ch| ch.is_ascii_digit()) && KINDS.contains(&kind))
        .then_some((index, kind))
}

fn alarm_parts(file_name: &str) -> Option<(&str, &str)> {
    let stem = file_name.strip_suffix("_alarm")?;
    for prefix in ["temp", "fan", "in", "power", "curr", "freq"] {
        if let Some(index) = stem.strip_prefix(prefix)
            && !index.is_empty()
            && index.chars().all(|ch| ch.is_ascii_digit())
        {
            return Some((prefix, index));
        }
    }
    None
}

enum Measurement<'a> {
    Input { metric: &'a GaugeVec, divisor: f64 },
    Threshold(&'a str),
    Alarm(&'a str),
}

fn classify<'a>(
    metrics: &'a HwmonMetrics,
    file_name: &'a str,
) -> Option<(String, Measurement<'a>)> {
    // ABI-defined units at the kernel boundary.
    let inputs = [
        ("temp", &metrics.temperature_celsius, 1_000.0),
        ("fan", &metrics.fan_rpm, 1.0),
        ("in", &metrics.voltage_volts, 1_000.0),
        ("power", &metrics.power_watts, 1_000_000.0),
        ("curr", &metrics.current_amps, 1_000.0),
        ("freq", &metrics.frequency_hertz, 1.0),
    ];
    for (prefix, metric, divisor) in inputs {
        if let Some(index) = sensor_index(file_name, prefix, "_input") {
            return Some((
                format!("{prefix}{index}"),
                Measurement::Input { metric, divisor },
            ));
        }
    }
    if let Some((index, kind)) = temperature_threshold_kind(file_name) {
        return Some((format!("temp{index}"), Measurement::Threshold(kind)));
    }
    alarm_parts(file_name)
        .map(|(prefix, index)| (format!("{prefix}{index}"), Measurement::Alarm(prefix)))
}

fn update_hwmon_device(metrics: &HwmonMetrics, hwmon_dir: &Path) -> CollectionReport {
    let Some(chip_name) = read_trimmed(&hwmon_dir.join("name")).filter(|name| !name.is_empty())
    else {
        return CollectionReport::error();
    };
    let Some(chip_id) = hwmon_dir.to_str() else {
        return CollectionReport::error();
    };
    let Ok(entries) = fs::read_dir(hwmon_dir) else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    for entry in entries {
        let Ok(entry) = entry else {
            report.record_error();
            continue;
        };
        let Ok(file_name) = entry.file_name().into_string() else {
            continue;
        };
        let Some((sensor_id, measurement)) = classify(metrics, &file_name) else {
            continue;
        };
        let Some(value) = read_i64(&entry.path()) else {
            report.record_error();
            continue;
        };
        let label = get_sensor_label(hwmon_dir, &sensor_id, &mut report);
        let labels = [
            chip_name.as_str(),
            chip_id,
            label.as_str(),
            sensor_id.as_str(),
        ];
        match measurement {
            Measurement::Input { metric, divisor } => metric
                .with_label_values(&labels)
                .set(prometheus_i64(value) / divisor),
            Measurement::Threshold(kind) => metrics
                .temperature_threshold_celsius
                .with_label_values(&[labels[0], labels[1], labels[2], labels[3], kind])
                .set(prometheus_i64(value) / 1_000.0),
            Measurement::Alarm(kind) => metrics
                .alarm
                .with_label_values(&[labels[0], labels[1], labels[2], labels[3], kind])
                .set(f64::from(value != 0)),
        }
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new("/sys/class/hwmon"))
}

fn update_metrics_from_path(metrics: &HwmonMetrics, base: &Path) -> CollectionReport {
    // Chips and sensors disappear when a module is unloaded or a device is
    // unplugged; clear first so an unreadable directory cannot freeze them.
    for family in [
        &metrics.temperature_celsius,
        &metrics.fan_rpm,
        &metrics.voltage_volts,
        &metrics.power_watts,
        &metrics.current_amps,
        &metrics.frequency_hertz,
        &metrics.temperature_threshold_celsius,
        &metrics.alarm,
    ] {
        family.reset();
    }
    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    for entry in entries {
        let Ok(entry) = entry else {
            report.record_error();
            continue;
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.strip_prefix("hwmon").is_some_and(|index| {
            !index.is_empty() && index.bytes().all(|byte| byte.is_ascii_digit())
        }) {
            continue;
        }
        let Ok(resolved) = fs::canonicalize(entry.path()) else {
            report.record_error();
            continue;
        };
        report.merge(update_hwmon_device(metrics, &resolved));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_mock_hwmon(dir: &Path, name: &str, chip_name: &str) -> std::path::PathBuf {
        let hwmon_dir = dir.join(name);
        fs::create_dir_all(&hwmon_dir).unwrap();
        fs::write(hwmon_dir.join("name"), format!("{chip_name}\n")).unwrap();
        hwmon_dir
    }

    #[test]
    fn correct_kernel_label_names_and_distinct_chip_and_channel_identity() {
        let dir = TempDir::new().unwrap();
        let registry = Registry::new();
        let metrics = HwmonMetrics::new(&registry);
        let first = create_mock_hwmon(dir.path(), "hwmon0", "coretemp");
        let second = create_mock_hwmon(dir.path(), "hwmon1", "coretemp");
        for (chip, channel, value) in [
            (&first, "temp1", "42000"),
            (&first, "temp2", "43000"),
            (&second, "temp1", "44000"),
        ] {
            fs::write(chip.join(format!("{channel}_input")), value).unwrap();
            fs::write(chip.join(format!("{channel}_label")), "Core 0\n").unwrap();
        }
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        let first_id = first.canonicalize().unwrap();
        let second_id = second.canonicalize().unwrap();
        for (chip, channel, expected) in [
            (&first_id, "temp1", 42.0),
            (&first_id, "temp2", 43.0),
            (&second_id, "temp1", 44.0),
        ] {
            assert_eq!(
                metrics
                    .temperature_celsius
                    .with_label_values(&["coretemp", chip.to_str().unwrap(), "Core 0", channel])
                    .get(),
                expected
            );
        }
        let families = registry.gather();
        let temperatures = families
            .iter()
            .find(|family| family.name() == "hwmon_temperature_celsius")
            .unwrap();
        assert_eq!(temperatures.get_metric().len(), 3);
    }

    #[test]
    fn measurements_use_kernel_units_and_report_bad_discovered_attributes() {
        let dir = TempDir::new().unwrap();
        let metrics = HwmonMetrics::new(&Registry::new());
        let hwmon = create_mock_hwmon(dir.path(), "hwmon0", "test");
        for (name, value) in [
            ("temp1_input", "45000"),
            ("fan1_input", "1200"),
            ("in0_input", "-1200"),
            ("power1_input", "2500000"),
            ("curr1_input", "-100"),
            ("freq1_input", "1230000000"),
            ("temp1_max", "95000"),
            ("temp1_alarm", "1"),
            ("temp2_input", "bad"),
            ("temperature_input", "999"),
            ("temp_input", "999"),
        ] {
            fs::write(hwmon.join(name), value).unwrap();
        }
        let report = update_metrics_from_path(&metrics, dir.path());
        assert_eq!(report.error_count(), 1);
        let id = hwmon.canonicalize().unwrap();
        let chip = id.to_str().unwrap();
        for (metric, channel, expected) in [
            (&metrics.temperature_celsius, "temp1", 45.0),
            (&metrics.fan_rpm, "fan1", 1200.0),
            (&metrics.voltage_volts, "in0", -1.2),
            (&metrics.power_watts, "power1", 2.5),
            (&metrics.current_amps, "curr1", -0.1),
            (&metrics.frequency_hertz, "freq1", 1_230_000_000.0),
        ] {
            assert!(
                (metric
                    .with_label_values(&["test", chip, channel, channel])
                    .get()
                    - expected)
                    .abs()
                    < f64::EPSILON
            );
        }
        assert_eq!(
            metrics
                .temperature_threshold_celsius
                .with_label_values(&["test", chip, "temp1", "temp1", "max"])
                .get(),
            95.0
        );
        assert_eq!(
            metrics
                .alarm
                .with_label_values(&["test", chip, "temp1", "temp1", "temp"])
                .get(),
            1.0
        );
        fs::remove_dir_all(hwmon).unwrap();
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        assert!(
            prometheus::core::Collector::collect(&metrics.temperature_celsius)[0]
                .get_metric()
                .is_empty()
        );
    }

    #[test]
    fn missing_required_chip_name_is_not_success() {
        let dir = TempDir::new().unwrap();
        let metrics = HwmonMetrics::new(&Registry::new());
        fs::create_dir(dir.path().join("hwmon0")).unwrap();
        assert_eq!(
            update_metrics_from_path(&metrics, dir.path()).error_count(),
            1
        );
    }

    #[test]
    fn helper_parsers_reject_lookalikes() {
        assert_eq!(sensor_index("freq1_input", "freq", "_input"), Some("1"));
        assert_eq!(sensor_index("frequency_input", "freq", "_input"), None);
        assert_eq!(
            temperature_threshold_kind("temp2_crit"),
            Some(("2", "crit"))
        );
        assert_eq!(temperature_threshold_kind("temp_crit"), None);
        assert_eq!(temperature_threshold_kind("temp2_offset"), None);
        assert_eq!(alarm_parts("fan3_alarm"), Some(("fan", "3")));
        assert_eq!(alarm_parts("intrusion0_alarm"), None);
    }
}
