use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::sysfs::AttributeAvailability::{Optional, Required};
use crate::sysfs::{numbered_name, observe_attribute, scan_entries};
use prometheus::{Gauge, GaugeVec, Registry};
use std::path::Path;
use std::sync::OnceLock;
use std::{fs, io};

const LID_ROOT: &str = "/proc/acpi/button/lid";
const DRM_ROOT: &str = "/sys/class/drm";
const ACER_HEALTH_MODE: &str = "/sys/bus/wmi/drivers/acer-wmi-battery/health_mode";

struct LaptopMetrics {
    lid_closed: GaugeVec,
    external_display_connected: Gauge,
    charge_limit_enabled: GaugeVec,
}

impl LaptopMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            lid_closed: prometheus::register_gauge_vec_with_registry!(
                "laptop_lid_closed",
                "Laptop lid state (1 = closed, 0 = open).",
                &["lid"],
                registry
            )
            .or_exit("laptop_lid_closed"),
            external_display_connected: prometheus::register_gauge_with_registry!(
                "laptop_external_display_connected",
                "Whether at least one external DRM display connector is connected.",
                registry
            )
            .or_exit("laptop_external_display_connected"),
            charge_limit_enabled: prometheus::register_gauge_vec_with_registry!(
                "laptop_charge_limit_enabled",
                "Whether a battery charge-limit backend is enabled.",
                &["backend"],
                registry
            )
            .or_exit("laptop_charge_limit_enabled"),
        }
    }
}

static METRICS: OnceLock<LaptopMetrics> = OnceLock::new();

fn metrics() -> &'static LaptopMetrics {
    METRICS.get_or_init(|| LaptopMetrics::new(prometheus::default_registry()))
}

fn parse_lid_state(value: &str) -> Option<bool> {
    match value.split_once(':')? {
        ("state", state) => match state.trim() {
            "closed" => Some(true),
            "open" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn is_internal_connector(name: &str) -> bool {
    let uppercase = name.to_ascii_uppercase();
    ["-EDP-", "-LVDS-", "-DSI-"]
        .iter()
        .any(|marker| uppercase.contains(marker))
}

fn update_lids(root: &Path, metrics: &LaptopMetrics) -> CollectionReport {
    metrics.lid_closed.reset();
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return CollectionReport::success();
        }
        Err(_) => return CollectionReport::error(),
    };
    scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            report.record_error();
            return;
        };
        if let Some(state) = observe_attribute(
            &entry.path().join("state"),
            Required,
            parse_lid_state,
            report,
        ) {
            metrics
                .lid_closed
                .with_label_values(&[name])
                .set(f64::from(state));
        }
    })
}

fn is_external_connector(name: &str) -> bool {
    name.split_once('-').is_some_and(|(card, connector)| {
        numbered_name(card, "card")
            && !connector.is_empty()
            && !is_internal_connector(name)
            && !connector.to_ascii_lowercase().starts_with("writeback-")
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ConnectorState {
    Connected,
    Disconnected,
    Unknown,
}

fn parse_connector_state(value: &str) -> Option<ConnectorState> {
    match value {
        "connected" => Some(ConnectorState::Connected),
        "disconnected" => Some(ConnectorState::Disconnected),
        "unknown" => Some(ConnectorState::Unknown),
        _ => None,
    }
}

fn update_external_display(root: &Path, metrics: &LaptopMetrics) -> CollectionReport {
    metrics.external_display_connected.set(f64::NAN);
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return CollectionReport::success();
        }
        Err(_) => return CollectionReport::error(),
    };
    let mut connected = false;
    let mut unknown = false;
    let report = scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            report.record_error();
            return;
        };
        if !is_external_connector(name) {
            return;
        }
        match observe_attribute(
            &entry.path().join("status"),
            Required,
            parse_connector_state,
            report,
        ) {
            Some(ConnectorState::Connected) => connected = true,
            Some(ConnectorState::Disconnected) => {}
            Some(ConnectorState::Unknown) | None => unknown = true,
        }
    });
    // Existential aggregation: a single connected connector proves true.
    // False is justified only if discovery and every external status succeeded.
    if connected {
        metrics.external_display_connected.set(1.0);
    } else if !unknown && report.is_success() {
        metrics.external_display_connected.set(0.0);
    }
    report
}

fn update_charge_limit(metrics: &LaptopMetrics, acer_health_mode: &Path) -> CollectionReport {
    metrics.charge_limit_enabled.reset();
    let mut report = CollectionReport::success();
    if let Some(enabled) = observe_attribute(
        acer_health_mode,
        Optional(&[]),
        |value| match value {
            "0" => Some(false),
            "1" => Some(true),
            _ => None,
        },
        &mut report,
    ) {
        metrics
            .charge_limit_enabled
            .with_label_values(&["acer_health_mode"])
            .set(f64::from(enabled));
    }
    report
}

fn update_metrics_from_paths(
    metrics: &LaptopMetrics,
    lid_root: &Path,
    drm_root: &Path,
    acer_health_mode: &Path,
) -> CollectionReport {
    let mut report = update_lids(lid_root, metrics);
    report.merge(update_external_display(drm_root, metrics));
    report.merge(update_charge_limit(metrics, acer_health_mode));
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_paths(
        metrics(),
        Path::new(LID_ROOT),
        Path::new(DRM_ROOT),
        Path::new(ACER_HEALTH_MODE),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error;
    use tempfile::TempDir;

    #[test]
    fn parses_common_lid_state_strings() {
        assert_eq!(parse_lid_state("state:      open"), Some(false));
        assert_eq!(parse_lid_state("state:      closed"), Some(true));
        assert_eq!(parse_lid_state("unknown"), None);
    }

    #[test]
    fn detects_internal_drm_connectors_case_insensitively() {
        assert!(is_internal_connector("card1-eDP-1"));
        assert!(is_internal_connector("card0-LVDS-1"));
        assert!(is_internal_connector("card0-dsi-1"));
        assert!(!is_internal_connector("card1-HDMI-A-1"));
        assert!(!is_internal_connector("card0-DP-2"));
    }
    #[test]
    fn collects_platform_state_from_kernel_files() -> Result<(), Box<dyn Error>> {
        let root = TempDir::new()?;
        let lids = root.path().join("lid");
        let drm = root.path().join("drm");
        let lid = lids.join("LIDTEST");
        let internal = drm.join("card0-eDP-1");
        let external = drm.join("card0-HDMI-A-1");
        fs::create_dir_all(&lid)?;
        fs::create_dir_all(&internal)?;
        fs::create_dir_all(&external)?;
        fs::write(lid.join("state"), "state:      closed\n")?;
        fs::write(internal.join("status"), "connected\n")?;
        fs::write(external.join("status"), "connected\n")?;
        let health_mode = root.path().join("health_mode");
        fs::write(&health_mode, "1\n")?;

        let metrics = LaptopMetrics::new(&Registry::new());
        assert!(update_metrics_from_paths(&metrics, &lids, &drm, &health_mode).is_success());
        assert_eq!(
            metrics.lid_closed.with_label_values(&["LIDTEST"]).get(),
            1.0
        );
        assert_eq!(metrics.external_display_connected.get(), 1.0);
        assert_eq!(
            metrics
                .charge_limit_enabled
                .with_label_values(&["acer_health_mode"])
                .get(),
            1.0
        );
        Ok(())
    }
    #[test]
    fn unavailable_display_status_cannot_be_reported_as_disconnected() {
        let root = TempDir::new().unwrap();
        let metrics = LaptopMetrics::new(&Registry::new());
        let external = root.path().join("card0-HDMI-A-1");
        let second = root.path().join("card1-DP-2");
        fs::create_dir(&external).unwrap();
        fs::create_dir(&second).unwrap();
        fs::create_dir(root.path().join("card0")).unwrap();
        fs::create_dir(root.path().join("card0-eDP-1")).unwrap();
        fs::create_dir(root.path().join("card0-Writeback-1")).unwrap();
        fs::write(external.join("status"), "disconnected").unwrap();
        assert_eq!(
            update_external_display(root.path(), &metrics).error_count(),
            1
        );
        assert!(metrics.external_display_connected.get().is_nan());
        fs::write(second.join("status"), "unknown").unwrap();
        assert!(update_external_display(root.path(), &metrics).is_success());
        assert!(metrics.external_display_connected.get().is_nan());
        fs::write(second.join("status"), "disconnected").unwrap();
        assert!(update_external_display(root.path(), &metrics).is_success());
        assert_eq!(metrics.external_display_connected.get(), 0.0);
        fs::write(second.join("status"), "connected").unwrap();
        fs::remove_file(external.join("status")).unwrap();
        assert_eq!(
            update_external_display(root.path(), &metrics).error_count(),
            1
        );
        assert_eq!(metrics.external_display_connected.get(), 1.0);
    }

    #[test]
    fn optional_platform_absence_is_not_a_read_failure() {
        let root = TempDir::new().unwrap();
        let metrics = LaptopMetrics::new(&Registry::new());
        let absent = root.path().join("absent");
        assert!(update_metrics_from_paths(&metrics, &absent, &absent, &absent).is_success());
        assert!(metrics.external_display_connected.get().is_nan());
        fs::write(&absent, "not a boolean").unwrap();
        assert!(!update_charge_limit(&metrics, &absent).is_success());
        assert_eq!(parse_lid_state("state: reopened"), None);
    }
}
