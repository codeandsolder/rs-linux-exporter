use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::{RegisterMetricResultExt, prometheus_u64, publish_absolute_integer};
use crate::refresh::{RefreshState, poll_background};
use crate::runtime::debug_enabled;
use prometheus::{GaugeVec, IntCounterVec, Registry};
use serde::Deserialize;
use serde_json::Value;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

#[derive(Debug, Deserialize)]
struct ScanOutput {
    #[serde(default)]
    devices: Vec<ScanDevice>,
}

#[derive(Debug, Deserialize)]
struct ScanDevice {
    name: String,
    #[serde(rename = "type")]
    device_type: String,
    #[serde(default)]
    protocol: String,
}

struct SmartMetrics {
    info: GaugeVec,
    passed: GaugeVec,
    temperature_celsius: GaugeVec,
    power_on_hours: GaugeVec,
    power_cycles: IntCounterVec,
    percentage_used: GaugeVec,
    available_spare_ratio: GaugeVec,
    unsafe_shutdowns: IntCounterVec,
    media_errors: IntCounterVec,
    attribute_raw: GaugeVec,
    attribute_value: GaugeVec,
    attribute_worst: GaugeVec,
    attribute_threshold: GaugeVec,
    attribute_failed: GaugeVec,
}

impl SmartMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            info: prometheus::register_gauge_vec_with_registry!(
                "smart_device_info",
                "SMART device identity.",
                &["device", "device_type", "model", "serial", "protocol"],
                registry
            )
            .or_exit("smart_device_info"),
            passed: prometheus::register_gauge_vec_with_registry!(
                "smart_status_passed",
                "Whether the device SMART health assessment passed.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_status_passed"),
            temperature_celsius: prometheus::register_gauge_vec_with_registry!(
                "smart_temperature_celsius",
                "Current SMART-reported device temperature.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_temperature_celsius"),
            power_on_hours: prometheus::register_gauge_vec_with_registry!(
                "smart_power_on_hours",
                "SMART-reported power-on hours.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_power_on_hours"),
            power_cycles: prometheus::register_int_counter_vec_with_registry!(
                "smart_power_cycles_total",
                "SMART-reported power-cycle count.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_power_cycles_total"),
            percentage_used: prometheus::register_gauge_vec_with_registry!(
                "smart_percentage_used",
                "NVMe endurance percentage used.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_percentage_used"),
            available_spare_ratio: prometheus::register_gauge_vec_with_registry!(
                "smart_available_spare_ratio",
                "NVMe available spare as a ratio from 0 to 1.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_available_spare_ratio"),
            unsafe_shutdowns: prometheus::register_int_counter_vec_with_registry!(
                "smart_unsafe_shutdowns_total",
                "NVMe unsafe shutdown count.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_unsafe_shutdowns_total"),
            media_errors: prometheus::register_int_counter_vec_with_registry!(
                "smart_media_errors_total",
                "NVMe media/data integrity error count.",
                &["device", "device_type"],
                registry
            )
            .or_exit("smart_media_errors_total"),
            attribute_raw: prometheus::register_gauge_vec_with_registry!(
                "smart_attribute_raw",
                "Raw ATA SMART attribute value.",
                &["device", "device_type", "id", "name"],
                registry
            )
            .or_exit("smart_attribute_raw"),
            attribute_value: prometheus::register_gauge_vec_with_registry!(
                "smart_attribute_value",
                "Normalized ATA SMART attribute value.",
                &["device", "device_type", "id", "name"],
                registry
            )
            .or_exit("smart_attribute_value"),
            attribute_worst: prometheus::register_gauge_vec_with_registry!(
                "smart_attribute_worst",
                "Worst normalized ATA SMART attribute value.",
                &["device", "device_type", "id", "name"],
                registry
            )
            .or_exit("smart_attribute_worst"),
            attribute_threshold: prometheus::register_gauge_vec_with_registry!(
                "smart_attribute_threshold",
                "ATA SMART attribute failure threshold.",
                &["device", "device_type", "id", "name"],
                registry
            )
            .or_exit("smart_attribute_threshold"),
            attribute_failed: prometheus::register_gauge_vec_with_registry!(
                "smart_attribute_failed",
                "Whether an ATA SMART attribute is currently or previously failed.",
                &["device", "device_type", "id", "name"],
                registry
            )
            .or_exit("smart_attribute_failed"),
        }
    }

    fn reset(&self) {
        self.info.reset();
        self.passed.reset();
        self.temperature_celsius.reset();
        self.power_on_hours.reset();
        self.power_cycles.reset();
        self.percentage_used.reset();
        self.available_spare_ratio.reset();
        self.unsafe_shutdowns.reset();
        self.media_errors.reset();
        self.attribute_raw.reset();
        self.attribute_value.reset();
        self.attribute_worst.reset();
        self.attribute_threshold.reset();
        self.attribute_failed.reset();
    }
}

static METRICS: OnceLock<SmartMetrics> = OnceLock::new();
static REFRESH: Mutex<RefreshState<Snapshot>> = Mutex::new(RefreshState::new());

fn metrics() -> &'static SmartMetrics {
    METRICS.get_or_init(|| SmartMetrics::new(prometheus::default_registry()))
}

struct SmartSettings {
    binary: String,
    timeout: Duration,
}

impl SmartSettings {
    fn from_config(config: &AppConfig) -> Self {
        Self {
            binary: config.smartctl_binary.clone(),
            timeout: Duration::from_millis(config.smartctl_timeout_ms),
        }
    }
}

struct DeviceSnapshot {
    device: ScanDevice,
    value: Value,
}

struct Snapshot {
    devices: Vec<DeviceSnapshot>,
    report: CollectionReport,
}

struct SmartOutput {
    text: String,
    incomplete: bool,
    device_unavailable: bool,
}

fn run_smartctl(
    settings: &SmartSettings,
    args: &[&str],
    description: &str,
) -> Result<SmartOutput, String> {
    let mut command = Command::new(&settings.binary);
    let _command = command.args(args);
    let output = crate::subprocess::run_bounded_output(
        command,
        settings.timeout,
        4 * 1024 * 1024,
        description,
    )
    .map_err(|error| error.to_string())?;
    // smartctl uses a bitmask: bits 0–2 describe command/collection errors;
    // bits 3–7 report drive health findings and must not hide valid telemetry.
    let Some(status) = output.status.code() else {
        return Err(output.into_exit_error(description).to_string());
    };
    if status & 1 != 0 {
        return Err(output.into_exit_error(description).to_string());
    }
    Ok(SmartOutput {
        text: output
            .into_stdout(description)
            .map_err(|error| error.to_string())?,
        incomplete: status & 0b110 != 0,
        device_unavailable: status & 0b010 != 0,
    })
}

fn number(value: &Value, path: &[&str]) -> Option<f64> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_f64()
}

fn integer(value: &Value, path: &[&str]) -> Option<u64> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_u64()
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn apply_ata_attributes(metrics: &SmartMetrics, device: &ScanDevice, value: &Value) {
    let Some(attributes) = value
        .pointer("/ata_smart_attributes/table")
        .and_then(Value::as_array)
    else {
        return;
    };
    for attribute in attributes {
        let Some(id) = attribute.get("id").and_then(Value::as_u64) else {
            continue;
        };
        let name = text(attribute, "name");
        let id_text = id.to_string();
        let labels = [
            device.name.as_str(),
            device.device_type.as_str(),
            id_text.as_str(),
            name,
        ];
        if let Some(raw) = integer(attribute, &["raw", "value"]) {
            metrics
                .attribute_raw
                .with_label_values(&labels)
                .set(prometheus_u64(raw));
        }
        if let Some(current) = attribute.get("value").and_then(Value::as_f64) {
            metrics
                .attribute_value
                .with_label_values(&labels)
                .set(current);
        }
        if let Some(worst) = attribute.get("worst").and_then(Value::as_f64) {
            metrics
                .attribute_worst
                .with_label_values(&labels)
                .set(worst);
        }
        if let Some(threshold) = attribute.get("thresh").and_then(Value::as_f64) {
            metrics
                .attribute_threshold
                .with_label_values(&labels)
                .set(threshold);
        }
        let failed = !text(attribute, "when_failed").is_empty();
        metrics
            .attribute_failed
            .with_label_values(&labels)
            .set(f64::from(failed));
    }
}

fn apply_device(
    metrics: &SmartMetrics,
    scan: &ScanDevice,
    value: &Value,
    report: &mut CollectionReport,
) {
    // The scan's command selector is the identity. Controller-backed drives
    // can share /dev paths but differ in their smartctl -d selectors.
    let labels = [scan.name.as_str(), scan.device_type.as_str()];
    let model = text(value, "model_name");
    let serial = text(value, "serial_number");
    let protocol = value
        .pointer("/device/protocol")
        .and_then(Value::as_str)
        .unwrap_or(&scan.protocol);
    metrics
        .info
        .with_label_values(&[labels[0], labels[1], model, serial, protocol])
        .set(1.0);

    if let Some(passed) = value
        .pointer("/smart_status/passed")
        .and_then(Value::as_bool)
    {
        metrics
            .passed
            .with_label_values(&labels)
            .set(f64::from(passed));
    }
    if let Some(temp) = number(value, &["temperature", "current"]) {
        metrics
            .temperature_celsius
            .with_label_values(&labels)
            .set(temp);
    }
    if let Some(hours) = number(value, &["power_on_time", "hours"]) {
        metrics.power_on_hours.with_label_values(&labels).set(hours);
    }
    let nvme = value.get("nvme_smart_health_information_log");
    if let Some(cycles) = nvme
        .and_then(|data| integer(data, &["power_cycles"]))
        .or_else(|| integer(value, &["power_cycle_count"]))
    {
        publish_absolute_integer(&metrics.power_cycles, &labels, cycles, report);
    }

    if let Some(nvme) = nvme {
        if let Some(percentage) = nvme.get("percentage_used").and_then(Value::as_f64) {
            metrics
                .percentage_used
                .with_label_values(&labels)
                .set(percentage);
        }
        if let Some(spare) = nvme.get("available_spare").and_then(Value::as_f64) {
            metrics
                .available_spare_ratio
                .with_label_values(&labels)
                .set(spare / 100.0);
        }
        for (field, metric) in [
            ("unsafe_shutdowns", &metrics.unsafe_shutdowns),
            ("media_errors", &metrics.media_errors),
        ] {
            if let Some(value) = integer(nvme, &[field]) {
                publish_absolute_integer(metric, &labels, value, report);
            }
        }
        if let Some(hours) = nvme.get("power_on_hours").and_then(Value::as_u64) {
            metrics
                .power_on_hours
                .with_label_values(&labels)
                .set(prometheus_u64(hours));
        }
    }
    apply_ata_attributes(metrics, scan, value);
}

fn collect_device(
    settings: &SmartSettings,
    device: &ScanDevice,
    report: &mut CollectionReport,
) -> Result<Value, String> {
    let args = [
        "-a",
        "-j",
        "-d",
        device.device_type.as_str(),
        "--",
        device.name.as_str(),
    ];
    let output = run_smartctl(settings, &args, "smartctl device")?;
    if output.device_unavailable {
        return Err("smartctl could not open device".to_owned());
    }
    if output.incomplete {
        report.record_error();
    }
    let value = serde_json::from_str::<Value>(&output.text)
        .map_err(|error| format!("parse smartctl device JSON: {error}"))?;
    if !value.is_object() {
        return Err("smartctl device JSON is not an object".to_owned());
    }
    Ok(value)
}

fn unique_devices(devices: &mut Vec<ScanDevice>) {
    devices.sort_unstable_by(|a, b| {
        (&a.name, &a.device_type, &a.protocol).cmp(&(&b.name, &b.device_type, &b.protocol))
    });
    devices.dedup_by(|a, b| a.name == b.name && a.device_type == b.device_type);
}

fn collect(settings: &SmartSettings) -> Result<Snapshot, String> {
    let mut report = CollectionReport::success();
    let output = run_smartctl(settings, &["--scan-open", "-j"], "smartctl scan")?;
    if output.incomplete {
        report.record_error();
    }
    let mut scan = serde_json::from_str::<ScanOutput>(&output.text)
        .map_err(|error| format!("parse smartctl scan JSON: {error}"))?;
    unique_devices(&mut scan.devices);

    // Probe controller-backed drives sequentially in the background. This
    // avoids issuing simultaneous SMART commands through one controller.
    let mut devices = Vec::with_capacity(scan.devices.len());
    for device in scan.devices {
        match collect_device(settings, &device, &mut report) {
            Ok(value) => devices.push(DeviceSnapshot { device, value }),
            Err(error) => {
                if debug_enabled() {
                    eprintln!("smart {} ({}): {error}", device.name, device.device_type);
                }
                report.record_error();
            }
        }
    }
    Ok(Snapshot { devices, report })
}

pub fn update_metrics(config: &AppConfig) -> CollectionReport {
    poll_background(
        &REFRESH,
        Duration::from_secs(config.smart_interval_seconds),
        "smart",
        || {
            let settings = SmartSettings::from_config(config);
            move || collect(&settings)
        },
        |snapshot, _| {
            let metrics = metrics();
            metrics.reset();
            let mut report = snapshot.report;
            for entry in snapshot.devices {
                apply_device(metrics, &entry.device, &entry.value, &mut report);
            }
            report
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smartctl_health_bits_preserve_data_but_collection_bits_are_reported() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("test directory");
        let binary = dir.path().join("smartctl");
        let settings = SmartSettings {
            binary: binary.to_str().expect("UTF-8 path").to_owned(),
            timeout: Duration::from_secs(1),
        };
        for (code, incomplete, unavailable) in [
            (0, false, false),
            (2, true, true),
            (4, true, false),
            (8, false, false),
            (128, false, false),
            (132, true, false),
        ] {
            std::fs::write(&binary, format!("#!/bin/sh\nprintf '{{}}'\nexit {code}\n"))
                .expect("write fixture");
            std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700))
                .expect("executable fixture");
            let output = run_smartctl(&settings, &[], "test smartctl").expect("JSON output");
            assert_eq!(output.text, "{}");
            assert_eq!(output.incomplete, incomplete);
            assert_eq!(output.device_unavailable, unavailable);
        }
        std::fs::write(&binary, "#!/bin/sh\nexit 1\n").expect("write fixture");
        assert!(run_smartctl(&settings, &[], "test smartctl").is_err());
    }

    #[test]
    fn parses_scan_json() {
        let parsed: ScanOutput = serde_json::from_str(
            r#"{"devices":[{"name":"/dev/sda","type":"sat","protocol":"ATA"}]}"#,
        )
        .unwrap();
        assert_eq!(parsed.devices.len(), 1);
        assert_eq!(parsed.devices[0].device_type, "sat");
    }

    #[test]
    fn scan_preserves_distinct_controller_selectors_and_deduplicates_repeated_entries() {
        let mut scan: ScanOutput = serde_json::from_str(
            r#"{"devices":[{"name":"/dev/sda","type":"megaraid,0"},{"name":"/dev/sda","type":"megaraid,1"},{"name":"/dev/sda","type":"megaraid,0"}]}"#,
        ).unwrap();
        unique_devices(&mut scan.devices);
        assert_eq!(scan.devices.len(), 2);
        assert_eq!(scan.devices[0].device_type, "megaraid,0");
        assert_eq!(scan.devices[1].device_type, "megaraid,1");
    }

    #[test]
    fn refresh_preserves_successful_drives_and_reports_collection_failures() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("test directory");
        let binary = dir.path().join("smartctl");
        std::fs::write(&binary, r#"#!/bin/sh
if [ "$1" = "--scan-open" ]; then
    printf '%s' '{"devices":[{"name":"/dev/sda","type":"megaraid,0"},{"name":"/dev/sda","type":"megaraid,1"},{"name":"/dev/sda","type":"megaraid,2"}]}'
    exit 0
fi
case "$4" in
    megaraid,0) printf '%s' '{"temperature":{"current":31}}'; exit 8 ;;
    megaraid,1) printf '%s' '{"temperature":{"current":42}}'; exit 4 ;;
    *) exit 2 ;;
esac
"#).expect("write fixture");
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700))
            .expect("executable fixture");
        let settings = SmartSettings {
            binary: binary.to_str().expect("UTF-8 path").to_owned(),
            timeout: Duration::from_secs(1),
        };
        let snapshot = collect(&settings).expect("partial device snapshot");
        assert!(!snapshot.report.is_success());
        assert_eq!(snapshot.devices.len(), 2);
        let metrics = &SmartMetrics::new(&Registry::new());
        let mut report = snapshot.report;
        for entry in &snapshot.devices {
            apply_device(metrics, &entry.device, &entry.value, &mut report);
        }
        assert_eq!(
            metrics
                .temperature_celsius
                .with_label_values(&["/dev/sda", "megaraid,0"])
                .get(),
            31.0
        );
        assert_eq!(
            metrics
                .temperature_celsius
                .with_label_values(&["/dev/sda", "megaraid,1"])
                .get(),
            42.0
        );
    }

    #[test]
    fn cumulative_smart_counts_keep_device_resets_and_integer_precision() {
        let registry = Registry::new();
        let metrics = SmartMetrics::new(&registry);
        let device = ScanDevice {
            name: "/dev/nvme0".to_owned(),
            device_type: "nvme".to_owned(),
            protocol: "NVMe".to_owned(),
        };
        let mut report = CollectionReport::success();
        for expected in [u64::MAX, 3] {
            let value = serde_json::json!({
                "power_cycle_count": 1,
                "nvme_smart_health_information_log": {
                    "power_cycles": expected,
                    "unsafe_shutdowns": 2,
                    "media_errors": 4
                }
            });
            apply_device(&metrics, &device, &value, &mut report);
            assert_eq!(
                metrics
                    .power_cycles
                    .with_label_values(&["/dev/nvme0", "nvme"])
                    .get(),
                expected
            );
        }
        assert!(report.is_success());
        assert_eq!(
            metrics
                .unsafe_shutdowns
                .with_label_values(&["/dev/nvme0", "nvme"])
                .get(),
            2
        );
        let families = registry.gather();
        let media = families
            .iter()
            .find(|f| f.get_name() == "smart_media_errors_total")
            .unwrap();
        assert_eq!(
            media.get_field_type(),
            prometheus::proto::MetricType::COUNTER
        );
        assert_eq!(media.get_metric()[0].get_counter().get_value(), 4.0);
        metrics.reset();
        assert!(registry.gather().is_empty());
    }

    #[test]
    fn nested_numeric_lookup_is_tolerant() {
        let value: Value = serde_json::from_str(r#"{"temperature":{"current":42}}"#).unwrap();
        assert_eq!(number(&value, &["temperature", "current"]), Some(42.0));
        assert_eq!(number(&value, &["missing"]), None);
    }
}
