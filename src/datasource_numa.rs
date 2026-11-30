use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::prometheus_u64;
use prometheus::{Gauge, GaugeVec};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

struct NumaMetrics {
    node_count: Gauge,
    meminfo: GaugeVec,
    hugepages: GaugeVec,
    numastat: GaugeVec,
}

impl NumaMetrics {
    fn new() -> Self {
        Self {
            node_count: prometheus::register_gauge!("numa_node_count", "Number of NUMA nodes")
                .or_exit("numa_node_count"),

            meminfo: prometheus::register_gauge_vec!(
                "numa_node_memory_bytes",
                "NUMA node memory information in bytes",
                &["node", "type"]
            )
            .or_exit("numa_node_memory_bytes"),

            hugepages: prometheus::register_gauge_vec!(
                "numa_node_hugepages",
                "NUMA node huge page counts",
                &["node", "type"]
            )
            .or_exit("numa_node_hugepages"),

            numastat: prometheus::register_gauge_vec!(
                "numa_node_stat_pages",
                "NUMA node hit/miss statistics in pages",
                &["node", "type"]
            )
            .or_exit("numa_node_stat_pages"),
        }
    }
}

static NUMA_METRICS: OnceLock<NumaMetrics> = OnceLock::new();

fn metrics() -> &'static NumaMetrics {
    NUMA_METRICS.get_or_init(NumaMetrics::new)
}

fn parse_meminfo_with(metrics: &NumaMetrics, content: &str, node_name: &str) -> CollectionReport {
    let mut report = CollectionReport::success();
    for line in content.lines().filter(|line| !line.trim().is_empty()) {
        let mut parts = line.split_whitespace();
        let (Some("Node"), Some(_node), Some(field_name), Some(value)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            report.record_error();
            continue;
        };
        let Some(field_name) = field_name.strip_suffix(':') else {
            report.record_error();
            continue;
        };
        let Ok(value) = value.parse::<u64>() else {
            report.record_error();
            continue;
        };

        // Linux reports memory amounts in kB but HugePages_* as page counts.
        match (parts.next(), parts.next()) {
            (Some("kB"), None) => metrics
                .meminfo
                .with_label_values(&[node_name, field_name])
                .set(prometheus_u64(value) * 1024.0),
            (None, None) if field_name.starts_with("HugePages_") => metrics
                .hugepages
                .with_label_values(&[node_name, field_name])
                .set(prometheus_u64(value)),
            _ => report.record_error(),
        }
    }
    report
}

fn parse_numastat_with(metrics: &NumaMetrics, content: &str, node_name: &str) -> CollectionReport {
    let mut report = CollectionReport::success();
    for line in content.lines().filter(|line| !line.trim().is_empty()) {
        let mut parts = line.split_whitespace();
        let (Some(stat_name), Some(value), None) = (parts.next(), parts.next(), parts.next())
        else {
            report.record_error();
            continue;
        };
        let Ok(value) = value.parse::<u64>() else {
            report.record_error();
            continue;
        };
        metrics
            .numastat
            .with_label_values(&[node_name, stat_name])
            .set(prometheus_u64(value));
    }
    report
}

fn update_numa_node_with(
    metrics: &NumaMetrics,
    node_path: &Path,
    node_name: &str,
) -> CollectionReport {
    let mut report = CollectionReport::success();
    match fs::read_to_string(node_path.join("meminfo")) {
        Ok(content) => report.merge(parse_meminfo_with(metrics, &content, node_name)),
        Err(_) => report.record_error(),
    }
    match fs::read_to_string(node_path.join("numastat")) {
        Ok(content) => report.merge(parse_numastat_with(metrics, &content, node_name)),
        Err(_) => report.record_error(),
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    update_metrics_from_path(Path::new("/sys/devices/system/node"))
}

fn update_metrics_from_path(base: &Path) -> CollectionReport {
    update_metrics_from_path_with(metrics(), base)
}

fn update_metrics_from_path_with(metrics: &NumaMetrics, base: &Path) -> CollectionReport {
    metrics.meminfo.reset();
    metrics.hugepages.reset();
    metrics.numastat.reset();
    metrics.node_count.set(0.0);

    let Ok(entries) = fs::read_dir(base) else {
        return CollectionReport::error();
    };

    let mut node_count = 0;
    let mut report = CollectionReport::success();

    for entry in entries {
        let Ok(entry) = entry else {
            report.record_error();
            continue;
        };
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };

        // Match node0, node1, etc.
        if name
            .strip_prefix("node")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit()))
        {
            report.merge(update_numa_node_with(metrics, &entry.path(), &name));
            node_count += 1;
        }
    }

    metrics.node_count.set(f64::from(node_count));

    report
}

#[cfg(test)]
mod tests {
    use super::*;

    fn local_metrics() -> NumaMetrics {
        NumaMetrics {
            node_count: Gauge::new("test_numa_node_count", "test").expect("valid test gauge"),
            meminfo: GaugeVec::new(
                prometheus::Opts::new("test_numa_node_memory_bytes", "test"),
                &["node", "type"],
            )
            .expect("valid test gauge vec"),
            hugepages: GaugeVec::new(
                prometheus::Opts::new("test_numa_node_hugepages", "test"),
                &["node", "type"],
            )
            .expect("valid test gauge vec"),
            numastat: GaugeVec::new(
                prometheus::Opts::new("test_numa_node_stat_pages", "test"),
                &["node", "type"],
            )
            .expect("valid test gauge vec"),
        }
    }
    use tempfile::TempDir;

    const MOCK_MEMINFO: &str = r"Node 0 MemTotal:       16384000 kB
Node 0 MemFree:         8192000 kB
Node 0 MemUsed:         8192000 kB
Node 0 Active:          4096000 kB
Node 0 Inactive:        2048000 kB
Node 0 Active(anon):    1024000 kB
Node 0 Inactive(anon):   512000 kB
Node 0 Active(file):    3072000 kB
Node 0 Inactive(file):  1536000 kB
Node 0 Unevictable:           0 kB
Node 0 Mlocked:               0 kB
Node 0 Dirty:              1024 kB
Node 0 Writeback:             0 kB
Node 0 FilePages:       4608000 kB
Node 0 Mapped:           256000 kB
Node 0 AnonPages:       1536000 kB
Node 0 Shmem:            128000 kB
Node 0 KernelStack:       16384 kB
Node 0 SReclaimable:     512000 kB
Node 0 SUnreclaim:       128000 kB
";

    const MOCK_NUMASTAT: &str = r"numa_hit 123456789
numa_miss 1234
numa_foreign 5678
interleave_hit 9012
local_node 123456000
other_node 789
";

    fn create_mock_node(dir: &Path, name: &str) -> std::path::PathBuf {
        let node_dir = dir.join(name);
        fs::create_dir_all(&node_dir).unwrap();
        fs::write(node_dir.join("meminfo"), MOCK_MEMINFO).unwrap();
        fs::write(node_dir.join("numastat"), MOCK_NUMASTAT).unwrap();
        node_dir
    }

    #[test]
    fn memory_units_are_not_confused() {
        let metrics = local_metrics();
        let content =
            "Node 0 MemTotal: 16 kB\nNode 0 HugePages_Total: 7\nNode 0 HugePages_Free: 3\n";
        assert!(parse_meminfo_with(&metrics, content, "node0").is_success());
        assert_eq!(
            metrics
                .meminfo
                .with_label_values(&["node0", "MemTotal"])
                .get(),
            16_384.0
        );
        assert_eq!(
            metrics
                .hugepages
                .with_label_values(&["node0", "HugePages_Total"])
                .get(),
            7.0
        );
        assert_eq!(
            metrics
                .hugepages
                .with_label_values(&["node0", "HugePages_Free"])
                .get(),
            3.0
        );
        use prometheus::core::Collector;
        assert_eq!(metrics.meminfo.collect()[0].get_metric().len(), 1);
    }

    #[test]
    fn malformed_fields_report_partial_failure() {
        let metrics = local_metrics();
        let report = parse_meminfo_with(
            &metrics,
            "Node 0 MemTotal: 12 kB\nNode 0 Bad: nope kB\nNode 0 Unknown: 1 MB",
            "node0",
        );
        assert_eq!(report.error_count(), 2);
        assert_eq!(
            metrics
                .meminfo
                .with_label_values(&["node0", "MemTotal"])
                .get(),
            12_288.0
        );
        let report = parse_numastat_with(&metrics, "numa_hit 123\ninvalid", "node0");
        assert_eq!(report.error_count(), 1);
        assert_eq!(
            metrics
                .numastat
                .with_label_values(&["node0", "numa_hit"])
                .get(),
            123.0
        );
    }

    #[test]
    fn missing_node_files_report_failure() {
        let metrics = local_metrics();
        let dir = TempDir::new().unwrap();
        assert_eq!(
            update_numa_node_with(&metrics, dir.path(), "node0").error_count(),
            2
        );
    }

    #[test]
    fn test_update_metrics_from_path() {
        let dir = TempDir::new().unwrap();
        let _node0 = create_mock_node(dir.path(), "node0");
        let _node1 = create_mock_node(dir.path(), "node1");
        assert!(update_metrics_from_path_with(&local_metrics(), dir.path()).is_success());
    }

    #[test]
    fn test_update_metrics_from_path_filters_non_nodes() {
        let dir = TempDir::new().unwrap();
        let _node0 = create_mock_node(dir.path(), "node0");
        fs::create_dir_all(dir.path().join("not_node")).unwrap();
        fs::create_dir_all(dir.path().join("possible")).unwrap();
        assert!(update_metrics_from_path_with(&local_metrics(), dir.path()).is_success());
    }

    #[test]
    fn test_update_metrics_from_path_handles_empty_dir() {
        let dir = TempDir::new().unwrap();
        assert!(update_metrics_from_path_with(&local_metrics(), dir.path()).is_success());
    }
    #[test]
    fn vanished_numa_tree_drops_previous_node_series() {
        const STALE_NODE: &str = "__stale_numa_regression__";
        let dir = TempDir::new().unwrap();
        let metrics = local_metrics();
        metrics
            .meminfo
            .with_label_values(&[STALE_NODE, "MemTotal"])
            .set(1.0);

        assert!(!update_metrics_from_path_with(&metrics, &dir.path().join("missing")).is_success());
        assert_eq!(metrics.node_count.get(), 0.0);
        assert_eq!(
            metrics
                .meminfo
                .with_label_values(&[STALE_NODE, "MemTotal"])
                .get(),
            0.0
        );
    }
}
