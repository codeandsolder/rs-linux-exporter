use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::prometheus_u64;
use crate::sysfs::{numbered_name, read_optional_number, scan_entries};
use prometheus::{GaugeVec, Registry};
use std::path::Path;
use std::sync::OnceLock;
use std::{fs, io};

struct CpuFreqMetrics {
    cpu_frequency_hz: GaugeVec,
}

impl CpuFreqMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            cpu_frequency_hz: prometheus::register_gauge_vec_with_registry!(
                "cpu_frequency_hz",
                "Current CPU frequency per core",
                &["cpu", "source"],
                registry
            )
            .or_exit("cpu_frequency_hz"),
        }
    }
}

static CPUFREQ_METRICS: OnceLock<CpuFreqMetrics> = OnceLock::new();

fn metrics() -> &'static CpuFreqMetrics {
    CPUFREQ_METRICS.get_or_init(|| CpuFreqMetrics::new(prometheus::default_registry()))
}

fn update_cpu(metrics: &CpuFreqMetrics, cpu_name: &str, cpufreq_dir: &Path) -> CollectionReport {
    let mut report = CollectionReport::success();
    // scaling_cur_freq may be the only available source; cpuinfo_cur_freq
    // is optional and its absence does not invalidate a valid scaling reading.
    for source in ["scaling_cur_freq", "cpuinfo_cur_freq"] {
        match read_optional_number::<u64>(&cpufreq_dir.join(source)) {
            Ok(Some(khz)) => {
                metrics
                    .cpu_frequency_hz
                    .with_label_values(&[cpu_name, source])
                    .set(prometheus_u64(khz) * 1_000.0);
                return report;
            }
            Ok(None) => {}
            Err(_) => report.record_error(),
        }
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(metrics(), Path::new("/sys/devices/system/cpu"))
}

fn update_metrics_from_path(metrics: &CpuFreqMetrics, base: &Path) -> CollectionReport {
    metrics.cpu_frequency_hz.reset();
    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };
    scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { return };
        if !numbered_name(name, "cpu") {
            return;
        }
        let cpufreq_dir = entry.path().join("cpufreq");
        match fs::metadata(&cpufreq_dir) {
            Ok(metadata) if metadata.is_dir() => {
                report.merge(update_cpu(metrics, name, &cpufreq_dir));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            _ => report.record_error(),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_frequency_conversion_handles_large_values_and_failed_primary_read() {
        let dir = tempfile::tempdir().unwrap();
        let cpufreq = dir.path().join("cpu7/cpufreq");
        fs::create_dir_all(&cpufreq).unwrap();
        fs::write(cpufreq.join("scaling_cur_freq"), "malformed").unwrap();
        fs::write(cpufreq.join("cpuinfo_cur_freq"), u64::MAX.to_string()).unwrap();
        let registry = Registry::new();
        let metrics = CpuFreqMetrics::new(&registry);
        let report = update_metrics_from_path(&metrics, dir.path());
        assert_eq!(report.error_count(), 1);
        assert_eq!(
            metrics
                .cpu_frequency_hz
                .with_label_values(&["cpu7", "cpuinfo_cur_freq"])
                .get(),
            prometheus_u64(u64::MAX) * 1_000.0
        );
        fs::remove_dir_all(dir.path().join("cpu7")).unwrap();
        assert!(update_metrics_from_path(&metrics, dir.path()).is_success());
        assert_eq!(
            registry.gather(),
            [] as [prometheus::proto::MetricFamily; 0]
        );
    }
}
