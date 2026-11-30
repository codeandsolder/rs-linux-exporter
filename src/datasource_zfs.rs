use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::{
    RegisterMetricResultExt, monotonic_delta, prometheus_i64, prometheus_u64,
};
use crate::refresh::{RefreshState, poll_background};
use crate::runtime::debug_enabled;
use prometheus::{CounterVec, Gauge, GaugeVec};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const ARCSTATS_PATH: &str = "/proc/spl/kstat/zfs/arcstats";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum KstatValue {
    Signed(i64),
    Unsigned(u64),
}

impl KstatValue {
    const fn as_f64(self) -> f64 {
        match self {
            Self::Signed(value) => prometheus_i64(value),
            Self::Unsigned(value) => prometheus_u64(value),
        }
    }

    fn as_u64(self) -> Option<u64> {
        match self {
            Self::Signed(value) => value.try_into().ok(),
            Self::Unsigned(value) => Some(value),
        }
    }
}

struct ZfsMetrics {
    size_bytes: GaugeVec,
    memory_available_bytes: Gauge,
    accesses_total: CounterVec,
    hit_ratio: GaugeVec,
    previous_accesses: Mutex<BTreeMap<&'static str, u64>>,
}

impl ZfsMetrics {
    fn new() -> Self {
        Self {
            size_bytes: prometheus::register_gauge_vec!(
                "zfs_arc_size_bytes",
                "ZFS ARC sizes in bytes",
                &["kind"]
            )
            .or_exit("zfs_arc_size_bytes"),
            memory_available_bytes: prometheus::register_gauge!(
                "zfs_arc_memory_available_bytes",
                "Memory available to the ZFS ARC according to OpenZFS"
            )
            .or_exit("zfs_arc_memory_available_bytes"),
            accesses_total: prometheus::register_counter_vec!(
                "zfs_arc_accesses_total",
                "Cumulative ZFS ARC access counters",
                &["kind"]
            )
            .or_exit("zfs_arc_accesses_total"),
            hit_ratio: prometheus::register_gauge_vec!(
                "zfs_arc_hit_ratio",
                "ZFS ARC hit ratio since boot",
                &["cache"]
            )
            .or_exit("zfs_arc_hit_ratio"),
            previous_accesses: Mutex::new(BTreeMap::new()),
        }
    }
}

static ZFS_METRICS: OnceLock<ZfsMetrics> = OnceLock::new();

fn metrics() -> &'static ZfsMetrics {
    ZFS_METRICS.get_or_init(ZfsMetrics::new)
}

fn parse_arcstats(content: &str) -> Result<BTreeMap<String, KstatValue>, String> {
    let mut lines = content.lines();
    let Some(header) = lines.next() else {
        return Err("missing kstat header".to_string());
    };
    let Some(columns) = lines.next() else {
        return Err("missing kstat column header".to_string());
    };
    if header.split_whitespace().count() < 4 {
        return Err("malformed kstat header".to_string());
    }
    if columns.split_whitespace().collect::<Vec<_>>() != ["name", "type", "data"] {
        return Err("unexpected kstat column header".to_string());
    }

    let mut values = BTreeMap::new();
    for (line_index, line) in lines.enumerate() {
        let mut parts = line.split_whitespace();
        let Some(name) = parts.next() else { continue };
        let Some(value_type) = parts.next() else {
            return Err(format!("line {}: missing kstat type", line_index + 3));
        };
        let Some(raw_value) = parts.next() else {
            return Err(format!("line {}: missing kstat value", line_index + 3));
        };

        let value = match value_type {
            "3" => KstatValue::Signed(raw_value.parse::<i64>().map_err(|error| {
                format!(
                    "line {}: invalid i64 {raw_value:?}: {error}",
                    line_index + 3
                )
            })?),
            "4" => KstatValue::Unsigned(raw_value.parse::<u64>().map_err(|error| {
                format!(
                    "line {}: invalid u64 {raw_value:?}: {error}",
                    line_index + 3
                )
            })?),
            _ => continue,
        };
        if values.insert(name.to_string(), value).is_some() {
            return Err(format!(
                "line {}: duplicate numeric kstat {name:?}",
                line_index + 3
            ));
        }
    }

    if values.is_empty() {
        return Err("arcstats contained no numeric kstats".to_string());
    }
    Ok(values)
}

fn get_u64(values: &BTreeMap<String, KstatValue>, key: &str) -> Option<u64> {
    values.get(key).copied().and_then(KstatValue::as_u64)
}

fn set_hit_ratio(metric: &GaugeVec, cache: &str, hits: Option<u64>, misses: Option<u64>) {
    let (Some(hits), Some(misses)) = (hits, misses) else {
        return;
    };
    let hits = prometheus_u64(hits);
    let total = hits + prometheus_u64(misses);
    if total == 0.0 {
        return;
    }
    metric.with_label_values(&[cache]).set(hits / total);
}

fn update_access_counters(
    metrics: &ZfsMetrics,
    values: &BTreeMap<String, KstatValue>,
) -> CollectionReport {
    const ACCESS_FIELDS: &[&str] = &[
        "hits",
        "misses",
        "demand_data_hits",
        "demand_data_misses",
        "demand_metadata_hits",
        "demand_metadata_misses",
        "prefetch_data_hits",
        "prefetch_data_misses",
        "prefetch_metadata_hits",
        "prefetch_metadata_misses",
        "mru_hits",
        "mfu_hits",
        "mru_ghost_hits",
        "mfu_ghost_hits",
        "l2_hits",
        "l2_misses",
    ];

    let Ok(mut previous) = metrics.previous_accesses.lock() else {
        return CollectionReport::error();
    };
    for &field in ACCESS_FIELDS {
        let Some(current) = get_u64(values, field) else {
            continue;
        };
        let old = previous.insert(field, current).unwrap_or(0);
        let delta = monotonic_delta(old, current);
        metrics
            .accesses_total
            .with_label_values(&[field])
            .inc_by(prometheus_u64(delta));
    }
    CollectionReport::success()
}

fn update_arc_metrics() -> CollectionReport {
    let content = match fs::read_to_string(ARCSTATS_PATH) {
        Ok(content) => content,
        Err(error) => {
            if debug_enabled() {
                eprintln!("zfs: failed to read {ARCSTATS_PATH}: {error}");
            }
            return CollectionReport::error();
        }
    };
    let values = match parse_arcstats(&content) {
        Ok(values) => values,
        Err(error) => {
            if debug_enabled() {
                eprintln!("zfs: failed to parse {ARCSTATS_PATH}: {error}");
            }
            return CollectionReport::error();
        }
    };

    let metrics = metrics();
    metrics.size_bytes.reset();
    for (field, kind) in [
        ("size", "current"),
        ("c", "target"),
        ("c_min", "min"),
        ("c_max", "max"),
        ("compressed_size", "compressed"),
        ("uncompressed_size", "uncompressed"),
        ("l2_size", "l2"),
    ] {
        if let Some(value) = values.get(field) {
            metrics
                .size_bytes
                .with_label_values(&[kind])
                .set(value.as_f64());
        }
    }
    metrics.memory_available_bytes.set(
        values
            .get("memory_available_bytes")
            .map_or(f64::NAN, |value| value.as_f64()),
    );

    metrics.hit_ratio.reset();
    set_hit_ratio(
        &metrics.hit_ratio,
        "arc",
        get_u64(&values, "hits"),
        get_u64(&values, "misses"),
    );
    set_hit_ratio(
        &metrics.hit_ratio,
        "l2arc",
        get_u64(&values, "l2_hits"),
        get_u64(&values, "l2_misses"),
    );

    update_access_counters(metrics, &values)
}

struct ZpoolMetrics {
    info: GaugeVec,
    size_bytes: GaugeVec,
    fragmentation_ratio: GaugeVec,
    capacity_ratio: GaugeVec,
    iops: GaugeVec,
    bandwidth_bytes_per_second: GaugeVec,
    errors: GaugeVec,
    vdev_errors: GaugeVec,
}

impl ZpoolMetrics {
    fn new() -> Self {
        Self {
            info: prometheus::register_gauge_vec!(
                "zfs_pool_info",
                "ZFS pool identity and health state.",
                &["pool", "health"]
            )
            .or_exit("zfs_pool_info"),
            size_bytes: prometheus::register_gauge_vec!(
                "zfs_pool_size_bytes",
                "ZFS pool size values in bytes.",
                &["pool", "kind"]
            )
            .or_exit("zfs_pool_size_bytes"),
            fragmentation_ratio: prometheus::register_gauge_vec!(
                "zfs_pool_fragmentation_ratio",
                "ZFS pool fragmentation ratio from 0 to 1.",
                &["pool"]
            )
            .or_exit("zfs_pool_fragmentation_ratio"),
            capacity_ratio: prometheus::register_gauge_vec!(
                "zfs_pool_capacity_ratio",
                "ZFS pool allocated capacity ratio from 0 to 1.",
                &["pool"]
            )
            .or_exit("zfs_pool_capacity_ratio"),
            iops: prometheus::register_gauge_vec!(
                "zfs_pool_iops",
                "ZFS pool average operations per second reported by zpool iostat.",
                &["pool", "direction"]
            )
            .or_exit("zfs_pool_iops"),
            bandwidth_bytes_per_second: prometheus::register_gauge_vec!(
                "zfs_pool_bandwidth_bytes_per_second",
                "ZFS pool average bandwidth reported by zpool iostat.",
                &["pool", "direction"]
            )
            .or_exit("zfs_pool_bandwidth_bytes_per_second"),
            errors: prometheus::register_gauge_vec!(
                "zfs_pool_errors",
                "Current ZFS pool read/write/checksum error counters.",
                &["pool", "kind"]
            )
            .or_exit("zfs_pool_errors"),
            vdev_errors: prometheus::register_gauge_vec!(
                "zfs_vdev_errors",
                "Current ZFS vdev read/write/checksum error counters, keyed by stable vdev GUID.",
                &["pool", "vdev", "kind"]
            )
            .or_exit("zfs_vdev_errors"),
        }
    }

    fn reset(&self) {
        self.info.reset();
        self.size_bytes.reset();
        self.fragmentation_ratio.reset();
        self.capacity_ratio.reset();
        self.iops.reset();
        self.bandwidth_bytes_per_second.reset();
        self.errors.reset();
        self.vdev_errors.reset();
    }
}

static ZPOOL_METRICS: OnceLock<ZpoolMetrics> = OnceLock::new();
static ZPOOL_REFRESH: Mutex<RefreshState<PoolSnapshot>> = Mutex::new(RefreshState::new());

fn zpool_metrics() -> &'static ZpoolMetrics {
    ZPOOL_METRICS.get_or_init(ZpoolMetrics::new)
}

fn run_zpool(args: &[&str], description: &str) -> Result<String, crate::subprocess::CommandError> {
    let mut command = Command::new("zpool");
    let _command = command.args(args);
    crate::subprocess::run_bounded(
        command,
        Duration::from_secs(5),
        2 * 1024 * 1024,
        description,
    )
}

#[derive(Debug)]
struct PoolListRow {
    pool: String,
    sizes: [Option<u64>; 3],
    fragmentation: Option<u64>,
    capacity: Option<u64>,
    health: String,
}

#[derive(Debug)]
struct PoolIoRow {
    pool: String,
    iops: [Option<u64>; 2],
    bandwidth: [Option<u64>; 2],
}

#[derive(Debug)]
struct PoolStatusRow {
    pool: String,
    // A GUID is stable across device renames and unambiguous in nested vdevs.
    vdev: Option<u64>,
    errors: [Option<u64>; 3],
}

struct PoolSnapshot {
    list: Vec<PoolListRow>,
    iostat: Result<Vec<PoolIoRow>, String>,
    status: Result<Vec<PoolStatusRow>, String>,
}

fn parse_number(value: &str) -> Result<Option<u64>, String> {
    if value == "-" {
        Ok(None)
    } else {
        value
            .parse::<u64>()
            .map(Some)
            .map_err(|error| format!("invalid exact zpool numeric value {value:?}: {error}"))
    }
}

fn parse_percent(value: &str) -> Result<Option<u64>, String> {
    let parsed = parse_number(value)?;
    if parsed.is_some_and(|number| number > 100) {
        return Err(format!("invalid zpool percentage {value:?}"));
    }
    Ok(parsed)
}

fn parse_tab_rows<T>(
    output: &str,
    parse: impl Fn([&str; 7]) -> Result<T, String>,
) -> Result<Vec<T>, String> {
    let mut rows = Vec::new();
    let mut pools = HashSet::new();
    for line in output.lines().filter(|line| !line.trim().is_empty()) {
        let fields: [&str; 7] = line
            .split('\t')
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| format!("unexpected zpool table row: {line:?}"))?;
        if fields[0].is_empty() || !pools.insert(fields[0]) {
            return Err(format!("empty or duplicate zpool identity {:?}", fields[0]));
        }
        rows.push(parse(fields)?);
    }
    Ok(rows)
}

fn parse_pool_list(output: &str) -> Result<Vec<PoolListRow>, String> {
    parse_tab_rows(
        output,
        |[pool, size, alloc, free, fragmentation, capacity, health]| {
            Ok(PoolListRow {
                pool: pool.to_owned(),
                sizes: [
                    parse_number(size)?,
                    parse_number(alloc)?,
                    parse_number(free)?,
                ],
                fragmentation: parse_percent(fragmentation)?,
                capacity: parse_percent(capacity)?,
                health: health.to_owned(),
            })
        },
    )
}

fn parse_pool_iostat(output: &str) -> Result<Vec<PoolIoRow>, String> {
    parse_tab_rows(
        output,
        |[pool, _, _, read_iops, write_iops, read_bw, write_bw]| {
            Ok(PoolIoRow {
                pool: pool.to_owned(),
                iops: [parse_number(read_iops)?, parse_number(write_iops)?],
                bandwidth: [parse_number(read_bw)?, parse_number(write_bw)?],
            })
        },
    )
}

fn parse_pool_status(output: &str) -> Result<Vec<PoolStatusRow>, String> {
    let mut pool = None;
    let mut in_config = false;
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    let mut roots = HashSet::new();
    let mut pools = HashSet::new();
    for line in output.lines() {
        let trimmed = line.trim();
        if let Some(name) = trimmed.strip_prefix("pool:") {
            let name = name.trim();
            if name.is_empty() || !pools.insert(name) {
                return Err(format!("empty or duplicate zpool status pool {name:?}"));
            }
            pool = Some(name);
            in_config = false;
            continue;
        }
        if trimmed == "config:" {
            in_config = true;
            continue;
        }
        if !in_config || trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with("errors:") || trimmed.starts_with("scan:") {
            in_config = false;
            continue;
        }
        let mut fields = trimmed.split_whitespace();
        let Some(name) = fields.next() else { continue };
        let Some(state) = fields.next() else {
            // Vdev allocation-class headings are not devices.
            if matches!(name, "logs" | "cache" | "spares" | "special" | "dedup") {
                continue;
            }
            return Err(format!("unexpected zpool status row: {line:?}"));
        };
        if name == "NAME" && state == "STATE" {
            continue;
        }
        let Some(pool_name) = pool else {
            return Err("zpool config without pool identity".to_owned());
        };
        // Available/in-use spare entries have no read/write/checksum columns.
        if matches!(state, "AVAIL" | "INUSE") {
            continue;
        }
        let vdev = if name == pool_name {
            let _inserted = roots.insert(pool_name);
            None
        } else {
            Some(
                name.parse::<u64>()
                    .map_err(|error| format!("invalid zpool vdev GUID {name:?}: {error}"))?,
            )
        };
        if !seen.insert((pool_name, vdev)) {
            return Err(format!(
                "duplicate zpool status identity {pool_name}/{name}"
            ));
        }
        let errors = [fields.next(), fields.next(), fields.next()].map(|field| {
            field
                .ok_or_else(|| format!("missing zpool error counter: {line:?}"))
                .and_then(parse_number)
        });
        let [read, write, checksum] = errors;
        rows.push(PoolStatusRow {
            pool: pool_name.to_owned(),
            vdev,
            errors: [read?, write?, checksum?],
        });
    }
    if roots != pools
        || (pools.is_empty() && !output.trim().is_empty() && output.trim() != "no pools available")
    {
        return Err("zpool status did not contain complete pool configuration roots".to_owned());
    }
    Ok(rows)
}

fn collect_pools() -> Result<PoolSnapshot, String> {
    let list = match run_zpool(
        &[
            "list",
            "-Hp",
            "-o",
            "name,size,alloc,free,fragmentation,capacity,health",
        ],
        "zpool list",
    ) {
        Ok(output) => parse_pool_list(&output)?,
        Err(error) if error.spawn_not_found() => Vec::new(),
        Err(error) => return Err(error.to_string()),
    };
    let (iostat, status) = if list.is_empty() {
        (Ok(Vec::new()), Ok(Vec::new()))
    } else {
        (
            run_zpool(&["iostat", "-Hp"], "zpool iostat")
                .map_err(|error| error.to_string())
                .and_then(|output| parse_pool_iostat(&output)),
            run_zpool(&["status", "-pg"], "zpool status")
                .map_err(|error| error.to_string())
                .and_then(|output| parse_pool_status(&output)),
        )
    };
    Ok(PoolSnapshot {
        list,
        iostat,
        status,
    })
}

fn publish_values<const N: usize>(
    metric: &GaugeVec,
    pool: &str,
    kinds: [&str; N],
    values: [Option<u64>; N],
) {
    for (kind, value) in kinds.into_iter().zip(values) {
        if let Some(value) = value {
            metric
                .with_label_values(&[pool, kind])
                .set(prometheus_u64(value));
        }
    }
}

fn apply_pools(snapshot: PoolSnapshot) -> CollectionReport {
    let metrics = zpool_metrics();
    metrics.reset();
    let mut report = CollectionReport::success();
    for row in snapshot.list {
        metrics
            .info
            .with_label_values(&[&row.pool, &row.health])
            .set(1.0);
        publish_values(
            &metrics.size_bytes,
            &row.pool,
            ["total", "allocated", "free"],
            row.sizes,
        );
        for (metric, value) in [
            (&metrics.fragmentation_ratio, row.fragmentation),
            (&metrics.capacity_ratio, row.capacity),
        ] {
            if let Some(value) = value {
                metric
                    .with_label_values(&[&row.pool])
                    .set(prometheus_u64(value) / 100.0);
            }
        }
    }
    match snapshot.iostat {
        Ok(rows) => {
            for row in rows {
                publish_values(&metrics.iops, &row.pool, ["read", "write"], row.iops);
                publish_values(
                    &metrics.bandwidth_bytes_per_second,
                    &row.pool,
                    ["read", "write"],
                    row.bandwidth,
                );
            }
        }
        Err(error) => {
            if debug_enabled() {
                eprintln!("zfs: {error}");
            }
            report.record_error();
        }
    }
    match snapshot.status {
        Ok(rows) => {
            for row in rows {
                if let Some(guid) = row.vdev {
                    let guid = guid.to_string();
                    for (kind, value) in ["read", "write", "checksum"].into_iter().zip(row.errors) {
                        if let Some(value) = value {
                            metrics
                                .vdev_errors
                                .with_label_values(&[&row.pool, &guid, kind])
                                .set(prometheus_u64(value));
                        }
                    }
                } else {
                    publish_values(
                        &metrics.errors,
                        &row.pool,
                        ["read", "write", "checksum"],
                        row.errors,
                    );
                }
            }
        }
        Err(error) => {
            if debug_enabled() {
                eprintln!("zfs: {error}");
            }
            report.record_error();
        }
    }
    report
}

fn update_pool_metrics() -> CollectionReport {
    poll_background(
        &ZPOOL_REFRESH,
        Duration::from_secs(30),
        "zfs_pool",
        || collect_pools,
        |snapshot, _| apply_pools(snapshot),
    )
}

pub fn update_metrics(_config: &AppConfig) -> CollectionReport {
    let mut report = update_arc_metrics();
    report.merge(update_pool_metrics());
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "21 1 0x01 4 100 1 2\nname type data\nhits 4 90\nmisses 4 10\nsize 4 4096\nmemory_available_bytes 3 -512\n";

    #[test]
    fn parses_signed_and_unsigned_kstats() {
        let parsed = parse_arcstats(SAMPLE).unwrap();
        assert_eq!(parsed.get("hits"), Some(&KstatValue::Unsigned(90)));
        assert_eq!(
            parsed.get("memory_available_bytes"),
            Some(&KstatValue::Signed(-512))
        );
    }

    #[test]
    fn malformed_header_is_rejected() {
        assert!(parse_arcstats("broken\nname type data\nhits 4 1\n").is_err());
    }

    #[test]
    fn duplicate_numeric_kstats_are_rejected() {
        let input = "21 1 0x01 4 100 1 2\nname type data\nhits 4 1\nhits 4 2\n";
        let error = parse_arcstats(input).expect_err("duplicate kstats must fail");
        assert!(error.contains("duplicate numeric kstat"), "{error}");
    }

    #[test]
    fn parses_exact_pool_stats_and_missing_values_without_fabricating_zero() {
        let list =
            parse_pool_list("tank\t18446744073709551615\t1\t2\t-\t99\tONLINE\n").expect("pool");
        assert_eq!(list[0].sizes, [Some(u64::MAX), Some(1), Some(2)]);
        assert_eq!(list[0].fragmentation, None);
        assert_eq!(list[0].capacity, Some(99));
        assert!(parse_pool_list("tank\t1\t1\t0\t101\t1\tONLINE").is_err());
        assert!(
            parse_pool_list("tank\t1\t1\t0\t0\t1\tONLINE\ntank\t1\t1\t0\t0\t1\tONLINE").is_err()
        );
        let io = parse_pool_iostat("tank\t1\t2\t3\t4\t-\t6").expect("I/O");
        assert_eq!(io[0].iops, [Some(3), Some(4)]);
        assert_eq!(io[0].bandwidth, [None, Some(6)]);
        assert!(parse_pool_iostat("tank\t1\t2\tNaN\t4\t5\t6").is_err());
    }

    #[test]
    fn status_uses_guid_identity_and_distinguishes_unavailable_counters() {
        let status = "  pool: tank\n state: DEGRADED\nconfig:\n\n NAME STATE READ WRITE CKSUM\n tank DEGRADED 0 1 2\n   11 DEGRADED 3 4 5\n     22 UNAVAIL - - - was /dev/disk/by-id/a\n     33 ONLINE 6 7 8\n logs\n   44 ONLINE 0 0 0\n spares\n   55 AVAIL\nerrors: No known data errors\n";
        let rows = parse_pool_status(status).expect("status");
        assert_eq!(rows.len(), 5);
        assert_eq!(rows[0].vdev, None);
        assert_eq!(rows[1].vdev, Some(11));
        assert_eq!(rows[2].errors, [None, None, None]);
        assert_eq!(rows[3].errors, [Some(6), Some(7), Some(8)]);
        assert!(parse_pool_status("pool: tank\nconfig:\n").is_err());
        assert!(
            parse_pool_status(
                "pool: tank\nconfig:\ntank ONLINE 0 0 0\n11 ONLINE 0 0 0\n11 ONLINE 0 0 0"
            )
            .is_err()
        );
    }

    #[test]
    fn hit_ratio_uses_hits_plus_misses() {
        let gauge = GaugeVec::new(
            prometheus::Opts::new("test_zfs_hit_ratio", "test"),
            &["cache"],
        )
        .unwrap();
        set_hit_ratio(&gauge, "arc", Some(90), Some(10));
        assert!((gauge.with_label_values(&["arc"]).get() - 0.9).abs() < f64::EPSILON);
        set_hit_ratio(&gauge, "arc", Some(u64::MAX), Some(u64::MAX));
        assert!((gauge.with_label_values(&["arc"]).get() - 0.5).abs() < f64::EPSILON);
    }
}
