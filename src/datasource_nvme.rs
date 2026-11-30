use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::sysfs::read_trimmed;
use prometheus::{GaugeVec, Registry};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

struct NvmeMetrics {
    info: GaugeVec,
    state: GaugeVec,
}

impl NvmeMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            info: prometheus::register_gauge_vec_with_registry!(
                "nvme_info",
                "NVMe device information",
                &["device", "model", "serial", "firmware_rev"],
                registry
            )
            .or_exit("nvme_info"),

            state: prometheus::register_gauge_vec_with_registry!(
                "nvme_state",
                "NVMe device state (1 = active for given state)",
                &["device", "state"],
                registry
            )
            .or_exit("nvme_state"),
        }
    }
}

static NVME_METRICS: OnceLock<NvmeMetrics> = OnceLock::new();

fn metrics() -> &'static NvmeMetrics {
    NVME_METRICS.get_or_init(|| NvmeMetrics::new(prometheus::default_registry()))
}

const KNOWN_STATES: &[&str] = &[
    "new",
    "live",
    "resetting",
    "connecting",
    "deleting",
    "deleting (no IO)",
    "dead",
];

fn update_nvme_device(
    metrics: &NvmeMetrics,
    device_path: &Path,
    device_name: &str,
) -> CollectionReport {
    let mut report = CollectionReport::success();
    // An empty string returned by a virtual controller is distinct from a
    // missing attribute. Never fabricate identity labels from failed reads.
    match (
        read_trimmed(&device_path.join("model")),
        read_trimmed(&device_path.join("serial")),
        read_trimmed(&device_path.join("firmware_rev")),
    ) {
        (Some(model), Some(serial), Some(firmware_rev)) => metrics
            .info
            .with_label_values(&[device_name, &model, &serial, &firmware_rev])
            .set(1.0),
        _ => report.record_error(),
    }

    if let Some(state) = read_trimmed(&device_path.join("state")).filter(|state| !state.is_empty())
    {
        for &known in KNOWN_STATES {
            metrics
                .state
                .with_label_values(&[device_name, known])
                .set(if state == known { 1.0 } else { 0.0 });
        }
        // A newer kernel may add states. Preserve the observed state rather
        // than publishing an all-zero state vector.
        if !KNOWN_STATES.contains(&state.as_str()) {
            metrics
                .state
                .with_label_values(&[device_name, &state])
                .set(1.0);
        }
    } else {
        report.record_error();
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new("/sys/class/nvme"))
}

fn update_metrics_from_path(metrics: &NvmeMetrics, base: &Path) -> CollectionReport {
    // Drop vanished controllers and stale identity or state labels.
    metrics.info.reset();
    metrics.state.reset();

    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    for entry in entries {
        let Ok(entry) = entry else {
            report.record_error();
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if !name
            .strip_prefix("nvme")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
        {
            continue;
        }
        // sysfs class entries are symlinks to the device directory; no
        // canonicalization is needed to read the attributes through them.
        report.merge(update_nvme_device(metrics, &entry.path(), &name));
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_mock_nvme(dir: &Path, name: &str, state: &str) -> std::path::PathBuf {
        let nvme_dir = dir.join(name);
        fs::create_dir_all(&nvme_dir).expect("controller directory");
        for (attr, value) in [
            ("model", "Model1"),
            ("serial", "SN1"),
            ("firmware_rev", "FW1"),
            ("state", state),
        ] {
            fs::write(nvme_dir.join(attr), format!("{value}\n")).expect("controller attribute");
        }
        nvme_dir
    }

    #[test]
    fn nvme_states_and_device_identity_are_actual_samples() {
        let dir = TempDir::new().expect("fixture");
        let registry = Registry::new();
        let metrics = NvmeMetrics::new(&registry);
        let first = create_mock_nvme(dir.path(), "nvme0", "deleting (no IO)");
        let _second = create_mock_nvme(dir.path(), "nvme1", "future state");
        fs::create_dir_all(dir.path().join("nvme-fabrics")).expect("non-controller");
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        assert_eq!(
            metrics
                .info
                .with_label_values(&["nvme0", "Model1", "SN1", "FW1"])
                .get(),
            1.0
        );
        assert_eq!(
            metrics
                .state
                .with_label_values(&["nvme0", "deleting (no IO)"])
                .get(),
            1.0
        );
        assert_eq!(
            metrics.state.with_label_values(&["nvme0", "live"]).get(),
            0.0
        );
        assert_eq!(
            metrics
                .state
                .with_label_values(&["nvme1", "future state"])
                .get(),
            1.0
        );

        fs::remove_dir_all(first).expect("remove controller");
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        let families = registry.gather();
        let info = families
            .iter()
            .find(|family| family.name() == "nvme_info")
            .expect("info");
        assert_eq!(info.get_metric().len(), 1);
    }

    #[test]
    fn partial_attribute_failures_do_not_fabricate_metrics() {
        let dir = TempDir::new().expect("fixture");
        let registry = Registry::new();
        let metrics = NvmeMetrics::new(&registry);
        let first = create_mock_nvme(dir.path(), "nvme0", "live");
        let second = create_mock_nvme(dir.path(), "nvme1", "new");
        fs::remove_file(first.join("serial")).expect("missing identity attribute");
        fs::remove_file(second.join("state")).expect("missing state");
        let report = update_metrics_from_path(&metrics, dir.path());
        assert_eq!(report.error_count(), 2);
        let families = registry.gather();
        let info = families
            .iter()
            .find(|family| family.name() == "nvme_info")
            .expect("info");
        let states = families
            .iter()
            .find(|family| family.name() == "nvme_state")
            .expect("state");
        assert_eq!(info.get_metric().len(), 1);
        assert_eq!(states.get_metric().len(), KNOWN_STATES.len());
        assert_eq!(
            metrics
                .info
                .with_label_values(&["nvme1", "Model1", "SN1", "FW1"])
                .get(),
            1.0
        );
        assert_eq!(
            metrics.state.with_label_values(&["nvme0", "live"]).get(),
            1.0
        );
    }
}
