use crate::collection::CollectionReport;
use crate::metric_support::{RegisterMetricResultExt, prometheus_u64};
use crate::sysfs::AttributeAvailability::{Optional, Required};
use crate::sysfs::{observe_attribute, scan_entries};
use prometheus::{GaugeVec, Registry};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

const BLOCK_PATH: &str = "/sys/block";

struct MdraidMetrics {
    state: GaugeVec,
    disks: GaugeVec,
    degraded: GaugeVec,
    sync_state: GaugeVec,
    sync_progress: GaugeVec,
}

impl MdraidMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            state: prometheus::register_gauge_vec_with_registry!(
                "mdraid_array_state",
                "MD RAID array state (1 for current state label)",
                &["array", "state", "level"],
                registry
            )
            .or_exit("mdraid_array_state"),
            disks: prometheus::register_gauge_vec_with_registry!(
                "mdraid_array_disks",
                "MD RAID array disk counts by role",
                &["array", "role"],
                registry
            )
            .or_exit("mdraid_array_disks"),
            degraded: prometheus::register_gauge_vec_with_registry!(
                "mdraid_array_degraded",
                "MD RAID array degraded state (1 if degraded)",
                &["array"],
                registry
            )
            .or_exit("mdraid_array_degraded"),
            sync_state: prometheus::register_gauge_vec_with_registry!(
                "mdraid_array_sync_state",
                "MD RAID current synchronization action and phase",
                &["array", "action", "phase"],
                registry
            )
            .or_exit("mdraid_array_sync_state"),
            sync_progress: prometheus::register_gauge_vec_with_registry!(
                "mdraid_array_sync_progress",
                "MD RAID array sync action progress (0-1)",
                &["array", "action"],
                registry
            )
            .or_exit("mdraid_array_sync_progress"),
        }
    }

    fn reset(&self) {
        for metric in [
            &self.state,
            &self.disks,
            &self.degraded,
            &self.sync_state,
            &self.sync_progress,
        ] {
            metric.reset();
        }
    }

    fn set_disks(&self, array: &str, role: &str, count: u64) {
        self.disks
            .with_label_values(&[array, role])
            .set(prometheus_u64(count));
    }

    fn collect_array(&self, path: &Path, array: &str, report: &mut CollectionReport) {
        let state = observe_attribute(&path.join("array_state"), Required, nonempty, report);
        // level_show returns an empty file when no personality/level has
        // been configured. That is a real state, not a read error.
        let level = observe_attribute(
            &path.join("level"),
            Required,
            |value| {
                Some(if value.is_empty() {
                    "unset".to_owned()
                } else {
                    value.to_owned()
                })
            },
            report,
        );
        if let (Some(state), Some(level)) = (state, level) {
            self.state
                .with_label_values(&[array, &state, &level])
                .set(1.0);
        }
        if let Some(DiskGeometry::Configured { current, previous }) = observe_attribute(
            &path.join("raid_disks"),
            Required,
            parse_disk_geometry,
            report,
        ) {
            self.set_disks(array, "configured", current);
            if let Some(previous) = previous {
                self.set_disks(array, "previous_configured", previous);
            }
        }
        // Only active personalities supporting redundancy expose degraded.
        // Never manufacture a healthy value when that attribute is absent.
        if let Some(missing) = observe_attribute(
            &path.join("degraded"),
            Optional(&[]),
            |value| value.parse::<u64>().ok(),
            report,
        ) {
            self.set_disks(array, "degraded", missing);
            self.degraded
                .with_label_values(&[array])
                .set(f64::from(missing != 0));
        }
        self.collect_sync(path, array, report);
    }

    fn collect_sync(&self, path: &Path, array: &str, report: &mut CollectionReport) {
        let action_path = path.join("sync_action");
        let Some(action) = observe_attribute(&action_path, Optional(&[]), nonempty, report) else {
            return;
        };
        let progress = observe_attribute(
            &path.join("sync_completed"),
            Required,
            parse_sync_progress,
            report,
        );
        // A synchronization action can finish or change while reading the
        // separate sysfs attributes. Do not attach progress to a stale action.
        let Some(after) = observe_attribute(&action_path, Optional(&[]), nonempty, report) else {
            return;
        };
        if action != after {
            return;
        }
        let phase = match progress {
            Some(SyncProgress::None) => "none",
            Some(SyncProgress::Delayed) => "delayed",
            Some(SyncProgress::Running { completed, total }) => {
                if total != 0 {
                    self.sync_progress
                        .with_label_values(&[array, &action])
                        .set(prometheus_u64(completed) / prometheus_u64(total));
                }
                "running"
            }
            None => "unknown",
        };
        self.sync_state
            .with_label_values(&[array, &action, phase])
            .set(1.0);
    }
}

fn nonempty(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DiskGeometry {
    Unconfigured,
    Configured { current: u64, previous: Option<u64> },
}

fn parse_disk_geometry(value: &str) -> Option<DiskGeometry> {
    if value.is_empty() {
        return Some(DiskGeometry::Unconfigured);
    }
    let mut fields = value.split_whitespace();
    let current = fields.next()?.parse::<u64>().ok()?;
    let previous = match fields.next() {
        Some(value) => Some(
            value
                .strip_prefix('(')?
                .strip_suffix(')')?
                .parse::<u64>()
                .ok()?,
        ),
        None => None,
    };
    (fields.next().is_none() && current != 0 && previous != Some(0))
        .then_some(DiskGeometry::Configured { current, previous })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SyncProgress {
    None,
    Delayed,
    Running { completed: u64, total: u64 },
}

fn parse_sync_progress(value: &str) -> Option<SyncProgress> {
    match value {
        "none" => Some(SyncProgress::None),
        "delayed" => Some(SyncProgress::Delayed),
        _ => {
            let (completed, total) = value.split_once('/')?;
            let completed = completed.trim().parse::<u64>().ok()?;
            let total = total.trim().parse::<u64>().ok()?;
            (completed <= total).then_some(SyncProgress::Running { completed, total })
        }
    }
}

static MDRAID_METRICS: OnceLock<MdraidMetrics> = OnceLock::new();

fn metrics() -> &'static MdraidMetrics {
    MDRAID_METRICS.get_or_init(|| MdraidMetrics::new(prometheus::default_registry()))
}

fn update_metrics_from_path(metrics: &MdraidMetrics, base: &Path) -> CollectionReport {
    metrics.reset();
    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };
    scan_entries(entries, |entry, report| {
        let path = entry.path().join("md");
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    report.record_error();
                    return;
                };
                metrics.collect_array(&path, name, report);
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            _ => report.record_error(),
        }
    })
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new(BLOCK_PATH))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn create_array(base: &Path, name: &str, level: &str, disks: &str) -> std::path::PathBuf {
        let path = base.join(name).join("md");
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join("array_state"), "active").unwrap();
        fs::write(path.join("level"), level).unwrap();
        fs::write(path.join("raid_disks"), disks).unwrap();
        path
    }

    #[test]
    fn geometry_and_progress_parse_full_kernel_shapes() {
        assert_eq!(parse_disk_geometry(""), Some(DiskGeometry::Unconfigured));
        assert_eq!(
            parse_disk_geometry("5 (4)"),
            Some(DiskGeometry::Configured {
                current: 5,
                previous: Some(4)
            })
        );
        assert_eq!(parse_disk_geometry("5 (4) garbage"), None);
        assert_eq!(parse_disk_geometry("5 (0)"), None);
        assert_eq!(parse_sync_progress("none"), Some(SyncProgress::None));
        assert_eq!(parse_sync_progress("delayed"), Some(SyncProgress::Delayed));
        assert_eq!(
            parse_sync_progress("7 / 10"),
            Some(SyncProgress::Running {
                completed: 7,
                total: 10
            })
        );
        assert_eq!(parse_sync_progress("11 / 10"), None);
        assert_eq!(parse_sync_progress("NaN / 10"), None);
    }

    #[test]
    fn array_state_degradation_and_reshape_are_independent_observations() {
        let dir = TempDir::new().unwrap();
        fs::create_dir(dir.path().join("sda")).unwrap();
        let healthy = create_array(dir.path(), "md0", "raid1", "2");
        fs::write(healthy.join("degraded"), "0").unwrap();
        fs::write(healthy.join("sync_action"), "idle").unwrap();
        fs::write(healthy.join("sync_completed"), "none").unwrap();
        let degraded = create_array(dir.path(), "md127", "raid5", "5 (4)");
        fs::write(degraded.join("degraded"), "1").unwrap();
        fs::write(degraded.join("sync_action"), "reshape").unwrap();
        fs::write(degraded.join("sync_completed"), "25 / 100").unwrap();
        let _striped = create_array(dir.path(), "md2", "raid0", "2");
        let _unconfigured = create_array(dir.path(), "md3", "", "");
        let registry = Registry::new();
        let metrics = MdraidMetrics::new(&registry);
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        assert_eq!(
            metrics
                .disks
                .with_label_values(&["md127", "configured"])
                .get(),
            5.0
        );
        assert_eq!(
            metrics
                .disks
                .with_label_values(&["md127", "previous_configured"])
                .get(),
            4.0
        );
        assert_eq!(metrics.degraded.with_label_values(&["md127"]).get(), 1.0);
        assert_eq!(metrics.degraded.with_label_values(&["md0"]).get(), 0.0);
        assert_eq!(
            metrics
                .sync_progress
                .with_label_values(&["md127", "reshape"])
                .get(),
            0.25
        );
        assert_eq!(
            metrics
                .state
                .with_label_values(&["md3", "active", "unset"])
                .get(),
            1.0
        );
        let families = registry.gather();
        assert_eq!(
            families
                .iter()
                .find(|f| f.get_name() == "mdraid_array_degraded")
                .unwrap()
                .get_metric()
                .len(),
            2
        );
        fs::write(degraded.join("sync_completed"), "delayed").unwrap();
        fs::write(healthy.join("degraded"), "invalid").unwrap();
        assert_eq!(
            update_metrics_from_path(&metrics, dir.path()).error_count(),
            1
        );
        assert_eq!(
            metrics
                .sync_state
                .with_label_values(&["md127", "reshape", "delayed"])
                .get(),
            1.0
        );
        assert!(
            prometheus::core::Collector::collect(&metrics.sync_progress)[0]
                .get_metric()
                .is_empty()
        );
        fs::remove_dir_all(dir.path().join("md127")).unwrap();
        assert_eq!(
            update_metrics_from_path(&metrics, dir.path()).error_count(),
            1
        );
        assert!(
            registry
                .gather()
                .iter()
                .all(|f| f.get_name() != "mdraid_array_degraded")
        );
    }
}
