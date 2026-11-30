use crate::collection::CollectionReport;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::prometheus_u64;
use prometheus::GaugeVec;
use std::collections::HashSet;
use std::fs;
use std::sync::OnceLock;

struct SoftnetMetrics {
    softnet: GaugeVec,
}

impl SoftnetMetrics {
    fn new() -> Self {
        Self {
            softnet: prometheus::register_gauge_vec!(
                "softnet",
                "Per-CPU counters from /proc/net/softnet_stat",
                &["cpu", "field"]
            )
            .or_exit("softnet"),
        }
    }
}

static SOFTNET_METRICS: OnceLock<SoftnetMetrics> = OnceLock::new();

fn metrics() -> &'static SoftnetMetrics {
    SOFTNET_METRICS.get_or_init(SoftnetMetrics::new)
}

const FIELDS: [(usize, &str); 9] = [
    (0, "softnet_processed_counter"),
    (1, "softnet_dropped_counter"),
    (2, "softnet_time_squeeze_counter"),
    (9, "softnet_received_rps_counter"),
    (10, "softnet_flow_limit_count_counter"),
    (11, "softnet_backlog_len_total"),
    (12, "softnet_cpu_index"),
    (13, "softnet_input_qlen"),
    (14, "softnet_process_qlen"),
];

const CPU_SLOT: usize = 6;

#[derive(Debug)]
struct SoftnetRow {
    cpu: u64,
    values: [Option<u64>; FIELDS.len()],
}

fn parse_row(line: &str, ordinal: usize) -> Result<SoftnetRow, String> {
    let mut columns = line.split_whitespace();
    let mut next_index = 0;
    let mut values = [None; FIELDS.len()];
    for (slot, (index, field)) in FIELDS.into_iter().enumerate() {
        values[slot] = columns
            .nth(index - next_index)
            .map(|column| {
                u64::from_str_radix(column, 16).map_err(|error| format!("{field}: {error}"))
            })
            .transpose()?;
        next_index = index + 1;
    }
    if values[..3].iter().any(Option::is_none) {
        return Err("missing mandatory softnet counters".to_string());
    }
    // Recent kernels include the actual CPU number in column 13. Rows for
    // offline CPUs are omitted, so their ordinal is not a valid CPU identity.
    // Older layouts without that column expose only the row ordinal.
    let cpu = values[CPU_SLOT].unwrap_or(ordinal as u64);
    values[CPU_SLOT] = Some(cpu);
    Ok(SoftnetRow { cpu, values })
}

pub fn update_metrics() -> CollectionReport {
    let metric = &metrics().softnet;
    metric.reset();

    let Ok(contents) = fs::read_to_string("/proc/net/softnet_stat") else {
        return CollectionReport::error();
    };
    let mut report = CollectionReport::success();
    let mut seen = HashSet::new();
    for (ordinal, line) in contents
        .lines()
        .filter(|line| !line.trim().is_empty())
        .enumerate()
    {
        let row = match parse_row(line, ordinal) {
            Ok(row) => row,
            Err(error) => {
                if crate::runtime::debug_enabled() {
                    eprintln!("softnet row {ordinal}: {error}");
                }
                report.record_error();
                continue;
            }
        };
        if !seen.insert(row.cpu) {
            report.record_error();
            continue;
        }
        let cpu = row.cpu.to_string();
        for ((_, field), value) in FIELDS.into_iter().zip(row.values) {
            if let Some(value) = value {
                metric
                    .with_label_values(&[cpu.as_str(), field])
                    .set(prometheus_u64(value));
            }
        }
    }
    if seen.is_empty() {
        report.record_error();
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_cpu_id_survives_cpu_hotplug_gaps() {
        let row = parse_row("a b c 0 0 0 0 0 0 d e f 17 10 11", 1).expect("valid row");
        assert_eq!(row.cpu, 23);
        assert_eq!(
            row.values,
            [
                Some(10),
                Some(11),
                Some(12),
                Some(13),
                Some(14),
                Some(15),
                Some(23),
                Some(16),
                Some(17)
            ]
        );
    }

    #[test]
    fn older_layout_uses_ordinal_and_rejects_malformed_counters() {
        let row = parse_row("1 2 3 0 0 0 0 0 0 4 5", 7).expect("valid older row");
        assert_eq!(row.cpu, 7);
        assert_eq!(row.values[CPU_SLOT], Some(7));
        assert!(parse_row("1 2", 0).is_err());
        assert!(parse_row("1 invalid 3", 0).is_err());
        assert!(parse_row("1 2 3 0 0 0 0 0 0 4 5 6 invalid", 0).is_err());
    }
}
