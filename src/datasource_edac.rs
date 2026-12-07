use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::{prometheus_u64, publish_absolute_integer};
use crate::sysfs::{
    numbered_name, read_optional_number, read_optional_text, read_trimmed, scan_entries,
};
use prometheus::{GaugeVec, IntCounterVec, Registry};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

struct EdacMetrics {
    mc_info: GaugeVec,
    mc_ce_count: IntCounterVec,
    mc_ue_count: IntCounterVec,
    mc_ce_noinfo_count: IntCounterVec,
    mc_ue_noinfo_count: IntCounterVec,
    mc_size_mb: GaugeVec,
    mc_seconds_since_reset: GaugeVec,
    dimm_ce_count: IntCounterVec,
    dimm_ue_count: IntCounterVec,
    dimm_size_mb: GaugeVec,
}

impl EdacMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            mc_info: prometheus::register_gauge_vec_with_registry!(
                "edac_mc_info",
                "Memory controller information",
                &["controller", "mc_name"],
                registry
            )
            .or_exit("edac_mc_info"),

            mc_ce_count: prometheus::register_int_counter_vec_with_registry!(
                "edac_mc_correctable_errors_total",
                "Total correctable memory errors on this controller",
                &["controller"],
                registry
            )
            .or_exit("edac_mc_correctable_errors_total"),

            mc_ue_count: prometheus::register_int_counter_vec_with_registry!(
                "edac_mc_uncorrectable_errors_total",
                "Total uncorrectable memory errors on this controller",
                &["controller"],
                registry
            )
            .or_exit("edac_mc_uncorrectable_errors_total"),

            mc_ce_noinfo_count: prometheus::register_int_counter_vec_with_registry!(
                "edac_mc_correctable_errors_noinfo_total",
                "Correctable errors without DIMM slot info",
                &["controller"],
                registry
            )
            .or_exit("edac_mc_correctable_errors_noinfo_total"),

            mc_ue_noinfo_count: prometheus::register_int_counter_vec_with_registry!(
                "edac_mc_uncorrectable_errors_noinfo_total",
                "Uncorrectable errors without DIMM slot info",
                &["controller"],
                registry
            )
            .or_exit("edac_mc_uncorrectable_errors_noinfo_total"),

            mc_size_mb: prometheus::register_gauge_vec_with_registry!(
                "edac_mc_size_mb",
                "Total memory managed by this controller in MB",
                &["controller"],
                registry
            )
            .or_exit("edac_mc_size_mb"),

            mc_seconds_since_reset: prometheus::register_gauge_vec_with_registry!(
                "edac_mc_seconds_since_reset",
                "Seconds since error counters were reset",
                &["controller"],
                registry
            )
            .or_exit("edac_mc_seconds_since_reset"),

            dimm_ce_count: prometheus::register_int_counter_vec_with_registry!(
                "edac_dimm_correctable_errors_total",
                "Correctable errors on this DIMM",
                &["controller", "dimm", "dimm_label"],
                registry
            )
            .or_exit("edac_dimm_correctable_errors_total"),

            dimm_ue_count: prometheus::register_int_counter_vec_with_registry!(
                "edac_dimm_uncorrectable_errors_total",
                "Uncorrectable errors on this DIMM",
                &["controller", "dimm", "dimm_label"],
                registry
            )
            .or_exit("edac_dimm_uncorrectable_errors_total"),

            dimm_size_mb: prometheus::register_gauge_vec_with_registry!(
                "edac_dimm_size_mb",
                "DIMM size in MB",
                &["controller", "dimm", "dimm_label"],
                registry
            )
            .or_exit("edac_dimm_size_mb"),
        }
    }
}

static EDAC_METRICS: OnceLock<EdacMetrics> = OnceLock::new();

fn metrics() -> &'static EdacMetrics {
    EDAC_METRICS.get_or_init(|| EdacMetrics::new(prometheus::default_registry()))
}

enum NumericMetric<'a> {
    Gauge(&'a GaugeVec),
    Counter(&'a IntCounterVec),
}

fn publish_optional_values(
    path: &Path,
    labels: &[&str],
    attributes: &[(&str, NumericMetric<'_>)],
    report: &mut CollectionReport,
) {
    for (attribute, metric) in attributes {
        match read_optional_number::<u64>(&path.join(attribute)) {
            Ok(Some(value)) => match metric {
                NumericMetric::Gauge(metric) => {
                    metric.with_label_values(labels).set(prometheus_u64(value));
                }
                NumericMetric::Counter(metric) => {
                    publish_absolute_integer(metric, labels, value, report);
                }
            },
            Ok(None) => {}
            Err(_) => report.record_error(),
        }
    }
}

fn update_dimm(
    metrics: &EdacMetrics,
    dimm_path: &Path,
    mc_name: &str,
    dimm_name: &str,
) -> CollectionReport {
    let mut report = CollectionReport::success();
    let dimm_label = read_optional_text(&dimm_path.join("dimm_label"))
        .unwrap_or_else(|_| {
            report.record_error();
            None
        })
        .unwrap_or_default();
    publish_optional_values(
        dimm_path,
        &[mc_name, dimm_name, dimm_label.trim()],
        &[
            (
                "dimm_ce_count",
                NumericMetric::Counter(&metrics.dimm_ce_count),
            ),
            (
                "dimm_ue_count",
                NumericMetric::Counter(&metrics.dimm_ue_count),
            ),
            ("size", NumericMetric::Gauge(&metrics.dimm_size_mb)),
        ],
        &mut report,
    );
    report
}

fn update_memory_controller(
    metrics: &EdacMetrics,
    mc_path: &Path,
    mc_name: &str,
) -> CollectionReport {
    let mut report = CollectionReport::success();
    if let Some(controller_type) =
        read_trimmed(&mc_path.join("mc_name")).filter(|name| !name.is_empty())
    {
        metrics
            .mc_info
            .with_label_values(&[mc_name, &controller_type])
            .set(1.0);
    } else {
        report.record_error();
    }
    publish_optional_values(
        mc_path,
        &[mc_name],
        &[
            ("ce_count", NumericMetric::Counter(&metrics.mc_ce_count)),
            ("ue_count", NumericMetric::Counter(&metrics.mc_ue_count)),
            (
                "ce_noinfo_count",
                NumericMetric::Counter(&metrics.mc_ce_noinfo_count),
            ),
            (
                "ue_noinfo_count",
                NumericMetric::Counter(&metrics.mc_ue_noinfo_count),
            ),
            ("size_mb", NumericMetric::Gauge(&metrics.mc_size_mb)),
            (
                "seconds_since_reset",
                NumericMetric::Gauge(&metrics.mc_seconds_since_reset),
            ),
        ],
        &mut report,
    );
    let Ok(entries) = fs::read_dir(mc_path) else {
        report.record_error();
        return report;
    };
    report.merge(scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { return };
        if !numbered_name(name, "dimm") && !numbered_name(name, "rank") {
            return;
        }
        let path = entry.path();
        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {
                report.merge(update_dimm(metrics, &path, mc_name, name));
            }
            _ => report.record_error(),
        }
    }));
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new("/sys/devices/system/edac/mc"))
}

fn update_metrics_from_path(metrics: &EdacMetrics, base: &Path) -> CollectionReport {
    for family in [
        &metrics.mc_info,
        &metrics.mc_size_mb,
        &metrics.mc_seconds_since_reset,
        &metrics.dimm_size_mb,
    ] {
        family.reset();
    }
    for family in [
        &metrics.mc_ce_count,
        &metrics.mc_ue_count,
        &metrics.mc_ce_noinfo_count,
        &metrics.mc_ue_noinfo_count,
        &metrics.dimm_ce_count,
        &metrics.dimm_ue_count,
    ] {
        family.reset();
    }
    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };
    scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { return };
        if !numbered_name(name, "mc") {
            return;
        }
        let Ok(path) = fs::canonicalize(entry.path()) else {
            report.record_error();
            return;
        };
        report.merge(update_memory_controller(metrics, &path, name));
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn memory_controller_and_rank_values_are_independent_and_disappear_on_removal() {
        let dir = TempDir::new().unwrap();
        let mc = dir.path().join("mc7");
        let dimm = mc.join("dimm2");
        let rank = mc.join("rank3");
        fs::create_dir_all(&dimm).unwrap();
        fs::create_dir_all(&rank).unwrap();
        fs::create_dir(dir.path().join("mc")).unwrap();
        fs::create_dir(mc.join("dimm_label")).unwrap();
        for (path, fields) in [
            (
                &mc,
                &[
                    ("mc_name", "controller"),
                    ("ce_count", "13"),
                    ("ue_count", "2"),
                    ("size_mb", "32768"),
                    ("ce_noinfo_count", "invalid"),
                ][..],
            ),
            (
                &dimm,
                &[
                    ("dimm_label", "A1"),
                    ("dimm_ce_count", "4"),
                    ("size", "8192"),
                ][..],
            ),
            (
                &rank,
                &[
                    ("dimm_label", "B1"),
                    ("dimm_ue_count", "3"),
                    ("size", "16384"),
                ][..],
            ),
        ] {
            for (file, value) in fields {
                fs::write(path.join(file), value).unwrap();
            }
        }
        let registry = Registry::new();
        let metrics = EdacMetrics::new(&registry);
        assert_eq!(
            update_metrics_from_path(&metrics, dir.path()).error_count(),
            1
        );
        assert_eq!(metrics.mc_ce_count.with_label_values(&["mc7"]).get(), 13);
        assert_eq!(metrics.mc_ue_count.with_label_values(&["mc7"]).get(), 2);
        assert_eq!(
            metrics
                .dimm_ce_count
                .with_label_values(&["mc7", "dimm2", "A1"])
                .get(),
            4
        );
        assert_eq!(
            metrics
                .dimm_ue_count
                .with_label_values(&["mc7", "rank3", "B1"])
                .get(),
            3
        );
        assert_eq!(
            metrics
                .dimm_size_mb
                .with_label_values(&["mc7", "rank3", "B1"])
                .get(),
            16384.0
        );
        fs::write(mc.join("ce_count"), "1").unwrap();
        assert_eq!(
            update_metrics_from_path(&metrics, dir.path()).error_count(),
            1
        );
        assert_eq!(metrics.mc_ce_count.with_label_values(&["mc7"]).get(), 1);
        let families = registry.gather();
        let correctable = families
            .iter()
            .find(|f| f.name() == "edac_mc_correctable_errors_total")
            .unwrap();
        assert_eq!(
            correctable.get_field_type(),
            prometheus::proto::MetricType::COUNTER
        );
        fs::remove_dir_all(mc).unwrap();
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        assert_eq!(
            prometheus::core::Collector::collect(&metrics.mc_ce_count)[0].get_metric(),
            &[] as &[prometheus::proto::Metric]
        );
    }
}
