use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::sysfs::AttributeAvailability::Optional;
use crate::sysfs::{AttributeAvailability, observe_attribute};
use prometheus::{GaugeVec, Registry};
use rustix::io::Errno;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const DMI_PATH: &str = "/sys/class/dmi/id";
const FIELDS: [(&str, &str); 20] = [
    ("bios_date", "bios_date"),
    ("bios_release", "bios_release"),
    ("bios_vendor", "bios_vendor"),
    ("bios_version", "bios_version"),
    ("board_asset_tag", "board_asset_tag"),
    ("board_name", "board_name"),
    ("board_serial", "board_serial"),
    ("board_vendor", "board_vendor"),
    ("board_version", "board_version"),
    ("chassis_asset_tag", "chassis_asset_tag"),
    ("chassis_serial", "chassis_serial"),
    ("chassis_vendor", "chassis_vendor"),
    ("chassis_version", "chassis_version"),
    ("product_family", "product_family"),
    ("product_name", "product_name"),
    ("product_serial", "product_serial"),
    ("product_sku", "product_sku"),
    ("product_uuid", "product_uuid"),
    ("product_version", "product_version"),
    ("sys_vendor", "system_vendor"),
];

struct DmiMetrics {
    info: GaugeVec,
}

impl DmiMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            info: prometheus::register_gauge_vec_with_registry!(
                "dmi_info",
                "DMI information exposed by /sys/class/dmi/id.",
                &[
                    "bios_date",
                    "bios_release",
                    "bios_vendor",
                    "bios_version",
                    "board_asset_tag",
                    "board_name",
                    "board_serial",
                    "board_vendor",
                    "board_version",
                    "chassis_asset_tag",
                    "chassis_serial",
                    "chassis_vendor",
                    "chassis_version",
                    "product_family",
                    "product_name",
                    "product_serial",
                    "product_sku",
                    "product_uuid",
                    "product_version",
                    "system_vendor"
                ],
                registry
            )
            .or_exit("dmi_info"),
        }
    }
}

static METRICS: OnceLock<DmiMetrics> = OnceLock::new();

fn metrics() -> &'static DmiMetrics {
    METRICS.get_or_init(|| DmiMetrics::new(prometheus::default_registry()))
}

// These are the only mode-0400 fields in Linux drivers/firmware/dmi-id.c.
// They are optional when the exporter lacks the privilege to read them.
fn field_availability(filename: &str) -> AttributeAvailability<'static> {
    match filename {
        "board_serial" | "chassis_serial" | "product_serial" | "product_uuid" => {
            Optional(&[Errno::ACCESS, Errno::PERM])
        }
        _ => Optional(&[]),
    }
}

fn update_metrics_from_path(metrics: &DmiMetrics, root: &Path) -> CollectionReport {
    metrics.info.reset();
    match fs::metadata(root) {
        Ok(metadata) if metadata.is_dir() => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CollectionReport::success();
        }
        _ => return CollectionReport::error(),
    }
    let mut report = CollectionReport::success();
    let values = FIELDS.map(|(filename, _)| {
        observe_attribute(
            &root.join(filename),
            field_availability(filename),
            |value| Some(value.to_owned()),
            &mut report,
        )
        .unwrap_or_default()
    });
    if values.iter().any(|value| !value.is_empty()) {
        let labels = values.each_ref().map(String::as_str);
        metrics.info.with_label_values(&labels).set(1.0);
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new(DMI_PATH))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dmi_retains_good_fields_and_reports_invalid_public_data() {
        let temp = tempfile::tempdir().unwrap();
        let registry = Registry::new();
        let metrics = DmiMetrics::new(&registry);
        let root = temp.path();
        fs::write(root.join("product_name"), "Example Box\n").unwrap();
        fs::write(root.join("bios_vendor"), [0xff]).unwrap();
        fs::create_dir(root.join("board_name")).unwrap();
        assert_eq!(update_metrics_from_path(&metrics, root).error_count(), 2);
        let families = registry.gather();
        let info = families.iter().find(|f| f.name() == "dmi_info").unwrap();
        let labels = info.get_metric()[0].get_label();
        assert!(
            labels
                .iter()
                .any(|label| label.name() == "product_name" && label.value() == "Example Box")
        );
        assert!(
            labels
                .iter()
                .any(|label| label.name() == "board_name" && label.value().is_empty())
        );
        assert!(update_metrics_from_path(&metrics, &root.join("absent")).is_success());
        assert_eq!(
            registry.gather(),
            [] as [prometheus::proto::MetricFamily; 0]
        );
    }

    #[test]
    fn permission_absence_is_limited_to_kernel_restricted_fields() {
        for (filename, _) in FIELDS {
            let Optional(errnos) = field_availability(filename) else {
                panic!("DMI fields are optional");
            };
            let restricted = matches!(
                filename,
                "board_serial" | "chassis_serial" | "product_serial" | "product_uuid"
            );
            assert_eq!(errnos.contains(&Errno::ACCESS), restricted);
        }
    }
}
