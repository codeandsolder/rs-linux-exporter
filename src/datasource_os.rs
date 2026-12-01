use crate::collection::CollectionReport;
use crate::metric_support::{RegisterMetricResultExt, prometheus_i64, prometheus_u64};
use crate::runtime::debug_enabled;
use etc_os_release::OsRelease;
use prometheus::{GaugeVec, Registry};
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

struct OsMetrics {
    info: GaugeVec,
    version: GaugeVec,
    support_end: GaugeVec,
}

impl OsMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            info: prometheus::register_gauge_vec_with_registry!(
                "os_info",
                "Operating system information from os-release.",
                &[
                    "build_id",
                    "id",
                    "id_like",
                    "image_id",
                    "image_version",
                    "name",
                    "pretty_name",
                    "variant",
                    "variant_id",
                    "version",
                    "version_codename",
                    "version_id"
                ],
                registry
            )
            .or_exit("os_info"),
            version: prometheus::register_gauge_vec_with_registry!(
                "os_version_component",
                "Numeric component of the leading dot-separated operating-system VERSION_ID, indexed from zero.",
                &["id", "id_like", "name", "component"],
                registry
            )
            .or_exit("os_version_component"),
            support_end: prometheus::register_gauge_vec_with_registry!(
                "os_support_end_timestamp_seconds",
                "End-of-life date of the operating system as a Unix timestamp.",
                &[],
                registry
            )
            .or_exit("os_support_end_timestamp_seconds"),
        }
    }

    fn reset(&self) {
        self.info.reset();
        self.version.reset();
        self.support_end.reset();
    }

    fn apply(&self, release: &OsRelease) -> CollectionReport {
        self.reset();
        let value = |key| release.get_value(key).unwrap_or_default();
        let labels = [
            "BUILD_ID",
            "ID",
            "ID_LIKE",
            "IMAGE_ID",
            "IMAGE_VERSION",
            "NAME",
            "PRETTY_NAME",
            "VARIANT",
            "VARIANT_ID",
            "VERSION",
            "VERSION_CODENAME",
            "VERSION_ID",
        ]
        .map(value);
        self.info.with_label_values(&labels).set(1.0);
        let mut report = CollectionReport::success();
        for (index, component) in version_components(value("VERSION_ID")).enumerate() {
            match component {
                Ok(component) => self
                    .version
                    .with_label_values(&[
                        value("ID"),
                        value("ID_LIKE"),
                        value("NAME"),
                        &index.to_string(),
                    ])
                    .set(prometheus_u64(component)),
                Err(error) => {
                    report.record_error();
                    if debug_enabled() {
                        eprintln!("os: invalid numeric version component: {error}");
                    }
                    break;
                }
            }
        }
        match support_end(release) {
            Ok(Some(timestamp)) => self
                .support_end
                .with_label_values(&[] as &[&str])
                .set(prometheus_i64(timestamp)),
            Ok(None) => {}
            Err(error) => {
                report.record_error();
                if debug_enabled() {
                    eprintln!("os: invalid SUPPORT_END: {error}");
                }
            }
        }
        report
    }
}

static METRICS: OnceLock<OsMetrics> = OnceLock::new();

fn metrics() -> &'static OsMetrics {
    METRICS.get_or_init(|| OsMetrics::new(prometheus::default_registry()))
}

fn version_components(version: &str) -> impl Iterator<Item = Result<u64, std::num::ParseIntError>> {
    // VERSION_ID is not required to be semver. Expose only its leading
    // numeric dot-separated components; never encode them as a decimal.
    version
        .split(|c: char| !c.is_ascii_digit() && c != '.')
        .next()
        .unwrap_or_default()
        .split('.')
        .take_while(|component| !component.is_empty())
        .map(str::parse)
}

fn support_end(release: &OsRelease) -> Result<Option<i64>, jiff::Error> {
    release
        .get_value_as_date("SUPPORT_END")?
        .map(|date| {
            date.to_zoned_datetime(jiff::tz::TimeZone::UTC)
                .map(|datetime| datetime.timestamp().as_second())
        })
        .transpose()
}

fn open_release(
    primary: &Path,
    fallback: &Path,
) -> Result<Option<OsRelease>, etc_os_release::Error> {
    // Only absence allows fallback. Permission or read errors must not be
    // reported as a successful read of a different distribution identity.
    for path in [primary, fallback] {
        match File::open(path) {
            Ok(file) => return OsRelease::from_reader(file).map(Some),
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(err) => {
                return Err(etc_os_release::Error::Open {
                    path: path.to_owned(),
                    err,
                });
            }
        }
    }
    Ok(None)
}

pub fn update_metrics() -> CollectionReport {
    match open_release(
        Path::new("/etc/os-release"),
        Path::new("/usr/lib/os-release"),
    ) {
        Ok(Some(release)) => metrics().apply(&release),
        Ok(None) => {
            metrics().reset();
            CollectionReport::success()
        }
        Err(error) => {
            if debug_enabled() {
                eprintln!("os: failed to read os-release: {error}");
            }
            metrics().reset();
            CollectionReport::error()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::str::FromStr;

    #[test]
    fn numeric_components_preserve_version_identity_and_bad_dates_are_reported() {
        let registry = Registry::new();
        let metrics = OsMetrics::new(&registry);
        let release = OsRelease::from_str("NAME=Example\nID=example\nID_LIKE=debian\nVERSION_ID=12.10.3\nSUPPORT_END=2030-01-02\n").unwrap();
        assert!(metrics.apply(&release).is_success());
        for (index, expected) in [12.0, 10.0, 3.0].into_iter().enumerate() {
            assert_eq!(
                metrics
                    .version
                    .with_label_values(&["example", "debian", "Example", &index.to_string()])
                    .get(),
                expected
            );
        }
        assert_eq!(
            metrics.support_end.with_label_values(&[] as &[&str]).get(),
            1_893_542_400.0
        );
        let release = OsRelease::from_str(
            "NAME=Example\nID=example\nVERSION_ID=rolling\nSUPPORT_END=invalid\n",
        )
        .unwrap();
        assert_eq!(metrics.apply(&release).error_count(), 1);
        assert!(registry.gather().iter().all(|f| !matches!(
            f.name(),
            "os_version_component" | "os_support_end_timestamp_seconds"
        )));
        assert_eq!(
            registry
                .gather()
                .iter()
                .find(|f| f.name() == "os_info")
                .unwrap()
                .get_metric()
                .len(),
            1
        );
    }

    #[test]
    fn version_prefix_does_not_invent_missing_components() {
        for (value, expected) in [
            ("12.3.4", vec![12, 3, 4]),
            ("12", vec![12]),
            ("12.10rc1", vec![12, 10]),
            ("rolling", vec![]),
            ("12..4", vec![12]),
        ] {
            assert_eq!(
                version_components(value)
                    .collect::<Result<Vec<_>, _>>()
                    .unwrap(),
                expected
            );
        }
    }

    #[test]
    fn release_fallback_is_used_only_for_missing_primary() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("primary");
        let fallback = dir.path().join("fallback");
        assert!(open_release(&primary, &fallback).unwrap().is_none());
        std::fs::write(&fallback, "ID=fallback\n").unwrap();
        assert_eq!(
            open_release(&primary, &fallback)
                .unwrap()
                .unwrap()
                .get_value("ID"),
            Some("fallback")
        );
        std::fs::create_dir(&primary).unwrap();
        assert!(open_release(&primary, &fallback).is_err());
        std::fs::remove_dir(&primary).unwrap();
        std::fs::write(&primary, "ID=primary\n").unwrap();
        assert_eq!(
            open_release(&primary, &fallback)
                .unwrap()
                .unwrap()
                .get_value("ID"),
            Some("primary")
        );
    }
}
