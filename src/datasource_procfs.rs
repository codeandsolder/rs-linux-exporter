use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::{prometheus_i64, prometheus_u64};
use crate::runtime::debug_enabled;
use procfs::net::{TcpState, UdpState};
use procfs::prelude::Current;
use procfs::{LoadAverage, Meminfo, Uptime};
use prometheus::{CounterVec, Gauge, GaugeVec, IntCounterVec, Registry};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

struct ProcfsMetrics {
    uptime_seconds: Gauge,
    uptime_idle_seconds: Gauge,
    load_average: GaugeVec,
    load_processes: GaugeVec,
    cpu_seconds_total: CounterVec,
    cpu_guest_seconds_total: CounterVec,
    cpu_iowait_seconds: GaugeVec,
    cpu_context_switches_total: IntCounterVec,
    cpu_boot_time_seconds: Gauge,
    processes_forked_total: IntCounterVec,
    processes_running: Gauge,
    processes_blocked: Gauge,
    meminfo: GaugeVec,
    vmstat: GaugeVec,
    diskstats: GaugeVec,
    netdev: GaugeVec,
    tcp_sockets: GaugeVec,
    udp_sockets: GaugeVec,
    udp_queues: GaugeVec,
    arp_entries: GaugeVec,
    snmp: GaugeVec,
    netstat: GaugeVec,
}

impl ProcfsMetrics {
    #[expect(
        clippy::too_many_lines,
        reason = "flat Prometheus descriptor registration is easier to audit as one table"
    )]
    fn new(registry: &Registry) -> Self {
        Self {
            uptime_seconds: prometheus::register_gauge_with_registry!(
                "uptime_seconds",
                "System uptime in seconds",
                registry
            )
            .or_exit("uptime_seconds"),
            uptime_idle_seconds: prometheus::register_gauge_with_registry!(
                "uptime_idle_seconds",
                "Sum of idle time across all CPUs in seconds",
                registry
            )
            .or_exit("uptime_idle_seconds"),
            load_average: prometheus::register_gauge_vec_with_registry!(
                "load_average",
                "System load averages",
                &["interval"],
                registry
            )
            .or_exit("load_average"),
            load_processes: prometheus::register_gauge_vec_with_registry!(
                "load_processes",
                "Runnable and total scheduling entities from /proc/loadavg",
                &["kind"],
                registry
            )
            .or_exit("load_processes"),
            cpu_seconds_total: prometheus::register_counter_vec_with_registry!(
                "cpu_seconds_total",
                "CPU time spent in seconds",
                &["cpu", "mode"],
                registry
            )
            .or_exit("cpu_seconds_total"),
            cpu_guest_seconds_total: prometheus::register_counter_vec_with_registry!(
                "cpu_guest_seconds_total",
                "Guest CPU time in seconds, already included in the primary user and nice CPU counters",
                &["cpu", "mode"],
                registry
            )
            .or_exit("cpu_guest_seconds_total"),
            cpu_iowait_seconds: prometheus::register_gauge_vec_with_registry!(
                "cpu_iowait_seconds",
                "Raw CPU I/O wait time in seconds; the Linux kernel may decrease this value",
                &["cpu"],
                registry
            )
            .or_exit("cpu_iowait_seconds"),
            cpu_context_switches_total: prometheus::register_int_counter_vec_with_registry!(
                "cpu_context_switches_total",
                "Number of context switches since boot",
                &[],
                registry
            )
            .or_exit("cpu_context_switches_total"),
            cpu_boot_time_seconds: prometheus::register_gauge_with_registry!(
                "cpu_boot_time_seconds",
                "Boot time, in seconds since the epoch",
                registry
            )
            .or_exit("cpu_boot_time_seconds"),
            processes_forked_total: prometheus::register_int_counter_vec_with_registry!(
                "processes_forked_total",
                "Number of forks since boot",
                &[],
                registry
            )
            .or_exit("processes_forked_total"),
            processes_running: prometheus::register_gauge_with_registry!(
                "processes_running",
                "Number of processes currently runnable",
                registry
            )
            .or_exit("processes_running"),
            processes_blocked: prometheus::register_gauge_with_registry!(
                "processes_blocked",
                "Number of processes blocked waiting for I/O",
                registry
            )
            .or_exit("processes_blocked"),
            meminfo: prometheus::register_gauge_vec_with_registry!(
                "meminfo",
                "Raw values from /proc/meminfo (bytes unless otherwise noted)",
                &["field"],
                registry
            )
            .or_exit("meminfo"),
            vmstat: prometheus::register_gauge_vec_with_registry!(
                "vmstat",
                "Raw values from /proc/vmstat",
                &["field"],
                registry
            )
            .or_exit("vmstat"),
            diskstats: prometheus::register_gauge_vec_with_registry!(
                "diskstats",
                "Raw disk statistics from /proc/diskstats",
                &["device", "field"],
                registry
            )
            .or_exit("diskstats"),
            netdev: prometheus::register_gauge_vec_with_registry!(
                "netdev",
                "Raw network device stats from /proc/net/dev",
                &["interface", "field"],
                registry
            )
            .or_exit("netdev"),
            tcp_sockets: prometheus::register_gauge_vec_with_registry!(
                "tcp_sockets",
                "TCP socket counts by state from /proc/net/tcp",
                &["state"],
                registry
            )
            .or_exit("tcp_sockets"),
            udp_sockets: prometheus::register_gauge_vec_with_registry!(
                "udp_sockets",
                "UDP socket counts by state from /proc/net/udp",
                &["state"],
                registry
            )
            .or_exit("udp_sockets"),
            udp_queues: prometheus::register_gauge_vec_with_registry!(
                "udp_queues",
                "Number of queued UDP datagram bytes in the kernel.",
                &["queue", "ip"],
                registry
            )
            .or_exit("udp_queues"),
            arp_entries: prometheus::register_gauge_vec_with_registry!(
                "arp_entries",
                "ARP table entries by device from /proc/net/arp",
                &["device"],
                registry
            )
            .or_exit("arp_entries"),
            snmp: prometheus::register_gauge_vec_with_registry!(
                "snmp",
                "SNMP counters from /proc/net/snmp",
                &["field"],
                registry
            )
            .or_exit("snmp"),
            netstat: prometheus::register_gauge_vec_with_registry!(
                "netstat",
                "Extended netstat counters from /proc/net/netstat",
                &["field"],
                registry
            )
            .or_exit("netstat"),
        }
    }

    fn reset_dynamic(&self) {
        self.load_average.reset();
        self.load_processes.reset();
        self.cpu_seconds_total.reset();
        self.cpu_guest_seconds_total.reset();
        self.cpu_iowait_seconds.reset();
        self.cpu_context_switches_total.reset();
        self.processes_forked_total.reset();
        self.meminfo.reset();
        self.vmstat.reset();
        self.diskstats.reset();
        self.netdev.reset();
        self.tcp_sockets.reset();
        self.udp_sockets.reset();
        self.udp_queues.reset();
        self.arp_entries.reset();
        self.snmp.reset();
        self.netstat.reset();
    }
}

static PROCFS_METRICS: OnceLock<ProcfsMetrics> = OnceLock::new();

fn metrics() -> &'static ProcfsMetrics {
    PROCFS_METRICS.get_or_init(|| ProcfsMetrics::new(prometheus::default_registry()))
}

const CPU_MODES: [&str; 10] = [
    "user",
    "nice",
    "system",
    "idle",
    "iowait",
    "irq",
    "softirq",
    "steal",
    "guest",
    "guest_nice",
];

struct CpuTimes<'a> {
    label: &'a str,
    ticks: [Option<u64>; CPU_MODES.len()],
}

struct KernelSnapshot<'a> {
    cpus: Vec<CpuTimes<'a>>,
    context_switches: u64,
    boot_time: u64,
    forks: u64,
    running: Option<u64>,
    blocked: Option<u64>,
}

fn parse_cpu_times<'a>(
    label: &'a str,
    fields: impl Iterator<Item = &'a str>,
) -> Result<CpuTimes<'a>, String> {
    let mut ticks = [None; CPU_MODES.len()];
    for (index, value) in fields.enumerate() {
        let value = value
            .parse::<u64>()
            .map_err(|error| format!("{label} invalid CPU tick count {value:?}: {error}"))?;
        if let Some(slot) = ticks.get_mut(index) {
            *slot = Some(value);
        }
    }
    if ticks[..4].iter().any(Option::is_none) {
        return Err(format!("{label} missing mandatory CPU time fields"));
    }
    Ok(CpuTimes { label, ticks })
}

fn parse_kernel_stats(contents: &str) -> Result<KernelSnapshot<'_>, String> {
    let mut cpus = Vec::new();
    let mut labels = HashSet::new();
    let mut scalars = HashMap::new();
    for line in contents.lines() {
        let mut fields = line.split_whitespace();
        let Some(key) = fields.next() else { continue };
        if let Some(suffix) = key.strip_prefix("cpu") {
            if !suffix.is_empty() {
                if !suffix.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(format!("invalid CPU identity {key:?}"));
                }
                let number = suffix
                    .parse::<u32>()
                    .map_err(|error| format!("invalid CPU identity {key:?}: {error}"))?;
                if !labels.insert(Some(number)) {
                    return Err(format!("duplicate CPU identity {key:?}"));
                }
            } else if !labels.insert(None) {
                return Err("duplicate aggregate CPU time".to_owned());
            }
            cpus.push(parse_cpu_times(
                if suffix.is_empty() { "total" } else { key },
                fields,
            )?);
        } else if matches!(
            key,
            "ctxt" | "btime" | "processes" | "procs_running" | "procs_blocked"
        ) {
            let value = fields
                .next()
                .ok_or_else(|| format!("{key}: missing value"))?
                .parse::<u64>()
                .map_err(|error| format!("{key}: {error}"))?;
            if fields.next().is_some() || scalars.insert(key, value).is_some() {
                return Err(format!("{key}: duplicate or extra values"));
            }
        }
    }
    if !labels.contains(&None) {
        return Err("missing aggregate CPU time".to_owned());
    }
    let required = |key| {
        scalars
            .get(key)
            .copied()
            .ok_or_else(|| format!("missing /proc/stat {key}"))
    };
    Ok(KernelSnapshot {
        cpus,
        context_switches: required("ctxt")?,
        boot_time: required("btime")?,
        forks: required("processes")?,
        running: scalars.get("procs_running").copied(),
        blocked: scalars.get("procs_blocked").copied(),
    })
}

fn set_cpu_time(
    counters: &CounterVec,
    guest: &CounterVec,
    iowait: &GaugeVec,
    cpu: &CpuTimes<'_>,
    ticks_per_second: f64,
) -> Result<(), prometheus::Error> {
    for (mode, ticks) in CPU_MODES.into_iter().zip(cpu.ticks) {
        if let Some(ticks) = ticks {
            // Convert at the exposition boundary: integer milliseconds per
            // tick would truncate non-divisor frequencies or overflow.
            let seconds = prometheus_u64(ticks) / ticks_per_second;
            match mode {
                "iowait" => {
                    // Linux explicitly permits iowait to decrease.
                    iowait.with_label_values(&[cpu.label]).set(seconds);
                }
                "guest" | "guest_nice" => {
                    // This is a subset of the kernel's user/nice time. Keep
                    // the original counters rather than subtracting two
                    // independently rounded cumulative observations.
                    guest
                        .with_label_values(&[cpu.label, mode])
                        .set_absolute(seconds)?;
                }
                _ => counters
                    .with_label_values(&[cpu.label, mode])
                    .set_absolute(seconds)?,
            }
        }
    }
    Ok(())
}

fn set_meminfo_value(metrics: &GaugeVec, name: &str, value: u64) {
    metrics
        .with_label_values(&[name])
        .set(prometheus_u64(value));
}

fn set_meminfo_optional(metrics: &GaugeVec, name: &str, value: Option<u64>) {
    if let Some(value) = value {
        set_meminfo_value(metrics, name, value);
    }
}

fn update_meminfo(metrics: &ProcfsMetrics, meminfo: &Meminfo) {
    set_meminfo_value(&metrics.meminfo, "mem_total", meminfo.mem_total);
    set_meminfo_value(&metrics.meminfo, "mem_free", meminfo.mem_free);
    set_meminfo_optional(&metrics.meminfo, "mem_available", meminfo.mem_available);
    set_meminfo_value(&metrics.meminfo, "buffers", meminfo.buffers);
    set_meminfo_value(&metrics.meminfo, "cached", meminfo.cached);
    set_meminfo_value(&metrics.meminfo, "swap_cached", meminfo.swap_cached);
    set_meminfo_value(&metrics.meminfo, "active", meminfo.active);
    set_meminfo_value(&metrics.meminfo, "inactive", meminfo.inactive);
    set_meminfo_optional(&metrics.meminfo, "active_anon", meminfo.active_anon);
    set_meminfo_optional(&metrics.meminfo, "inactive_anon", meminfo.inactive_anon);
    set_meminfo_optional(&metrics.meminfo, "active_file", meminfo.active_file);
    set_meminfo_optional(&metrics.meminfo, "inactive_file", meminfo.inactive_file);
    set_meminfo_optional(&metrics.meminfo, "unevictable", meminfo.unevictable);
    set_meminfo_optional(&metrics.meminfo, "mlocked", meminfo.mlocked);
    set_meminfo_optional(&metrics.meminfo, "high_total", meminfo.high_total);
    set_meminfo_optional(&metrics.meminfo, "high_free", meminfo.high_free);
    set_meminfo_optional(&metrics.meminfo, "low_total", meminfo.low_total);
    set_meminfo_optional(&metrics.meminfo, "low_free", meminfo.low_free);
    set_meminfo_optional(&metrics.meminfo, "mmap_copy", meminfo.mmap_copy);
    set_meminfo_value(&metrics.meminfo, "swap_total", meminfo.swap_total);
    set_meminfo_value(&metrics.meminfo, "swap_free", meminfo.swap_free);
    set_meminfo_value(&metrics.meminfo, "dirty", meminfo.dirty);
    set_meminfo_value(&metrics.meminfo, "writeback", meminfo.writeback);
    set_meminfo_optional(&metrics.meminfo, "anon_pages", meminfo.anon_pages);
    set_meminfo_value(&metrics.meminfo, "mapped", meminfo.mapped);
    set_meminfo_optional(&metrics.meminfo, "shmem", meminfo.shmem);
    set_meminfo_value(&metrics.meminfo, "slab", meminfo.slab);
    set_meminfo_optional(&metrics.meminfo, "s_reclaimable", meminfo.s_reclaimable);
    set_meminfo_optional(&metrics.meminfo, "s_unreclaim", meminfo.s_unreclaim);
    set_meminfo_optional(&metrics.meminfo, "kernel_stack", meminfo.kernel_stack);
    set_meminfo_optional(&metrics.meminfo, "page_tables", meminfo.page_tables);
    set_meminfo_optional(
        &metrics.meminfo,
        "secondary_page_tables",
        meminfo.secondary_page_tables,
    );
    set_meminfo_optional(&metrics.meminfo, "quicklists", meminfo.quicklists);
    set_meminfo_optional(&metrics.meminfo, "nfs_unstable", meminfo.nfs_unstable);
    set_meminfo_optional(&metrics.meminfo, "bounce", meminfo.bounce);
    set_meminfo_optional(&metrics.meminfo, "writeback_tmp", meminfo.writeback_tmp);
    set_meminfo_optional(&metrics.meminfo, "commit_limit", meminfo.commit_limit);
    set_meminfo_value(&metrics.meminfo, "committed_as", meminfo.committed_as);
    set_meminfo_value(&metrics.meminfo, "vmalloc_total", meminfo.vmalloc_total);
    set_meminfo_value(&metrics.meminfo, "vmalloc_used", meminfo.vmalloc_used);
    set_meminfo_value(&metrics.meminfo, "vmalloc_chunk", meminfo.vmalloc_chunk);
    set_meminfo_optional(
        &metrics.meminfo,
        "hardware_corrupted",
        meminfo.hardware_corrupted,
    );
    set_meminfo_optional(&metrics.meminfo, "anon_hugepages", meminfo.anon_hugepages);
    set_meminfo_optional(&metrics.meminfo, "shmem_hugepages", meminfo.shmem_hugepages);
    set_meminfo_optional(
        &metrics.meminfo,
        "shmem_pmd_mapped",
        meminfo.shmem_pmd_mapped,
    );
    set_meminfo_optional(&metrics.meminfo, "cma_total", meminfo.cma_total);
    set_meminfo_optional(&metrics.meminfo, "cma_free", meminfo.cma_free);
    set_meminfo_optional(&metrics.meminfo, "hugepages_total", meminfo.hugepages_total);
    set_meminfo_optional(&metrics.meminfo, "hugepages_free", meminfo.hugepages_free);
    set_meminfo_optional(&metrics.meminfo, "hugepages_rsvd", meminfo.hugepages_rsvd);
    set_meminfo_optional(&metrics.meminfo, "hugepages_surp", meminfo.hugepages_surp);
    set_meminfo_optional(&metrics.meminfo, "hugepagesize", meminfo.hugepagesize);
    set_meminfo_optional(&metrics.meminfo, "direct_map_4k", meminfo.direct_map_4k);
    set_meminfo_optional(&metrics.meminfo, "direct_map_4M", meminfo.direct_map_4M);
    set_meminfo_optional(&metrics.meminfo, "direct_map_2M", meminfo.direct_map_2M);
    set_meminfo_optional(&metrics.meminfo, "direct_map_1G", meminfo.direct_map_1G);
    set_meminfo_optional(&metrics.meminfo, "hugetlb", meminfo.hugetlb);
    set_meminfo_optional(&metrics.meminfo, "per_cpu", meminfo.per_cpu);
    set_meminfo_optional(&metrics.meminfo, "k_reclaimable", meminfo.k_reclaimable);
    set_meminfo_optional(&metrics.meminfo, "file_pmd_mapped", meminfo.file_pmd_mapped);
    set_meminfo_optional(&metrics.meminfo, "file_huge_pages", meminfo.file_huge_pages);
    set_meminfo_optional(&metrics.meminfo, "z_swap", meminfo.z_swap);
    set_meminfo_optional(&metrics.meminfo, "z_swapped", meminfo.z_swapped);
}

fn update_kernel_stats(
    metrics: &ProcfsMetrics,
    stats: &KernelSnapshot<'_>,
    ticks_per_second: u64,
) -> Result<(), prometheus::Error> {
    let ticks_per_second = prometheus_u64(ticks_per_second);
    for cpu in &stats.cpus {
        set_cpu_time(
            &metrics.cpu_seconds_total,
            &metrics.cpu_guest_seconds_total,
            &metrics.cpu_iowait_seconds,
            cpu,
            ticks_per_second,
        )?;
    }
    metrics
        .cpu_context_switches_total
        .with_label_values(&[] as &[&str])
        .set_absolute(stats.context_switches)?;
    metrics
        .cpu_boot_time_seconds
        .set(prometheus_u64(stats.boot_time));
    metrics
        .processes_forked_total
        .with_label_values(&[] as &[&str])
        .set_absolute(stats.forks)?;
    metrics
        .processes_running
        .set(stats.running.map_or(f64::NAN, prometheus_u64));
    metrics
        .processes_blocked
        .set(stats.blocked.map_or(f64::NAN, prometheus_u64));
    Ok(())
}

fn collect_kernel_stats(metrics: &ProcfsMetrics) -> Result<(), String> {
    let content = fs::read_to_string("/proc/stat").map_err(|error| error.to_string())?;
    let ticks_per_second = procfs::ticks_per_second();
    if ticks_per_second == 0 {
        return Err("invalid zero kernel clock tick frequency".to_owned());
    }
    update_kernel_stats(metrics, &parse_kernel_stats(&content)?, ticks_per_second)
        .map_err(|error| error.to_string())
}

fn update_diskstats(metrics: &ProcfsMetrics, stats: &[procfs::DiskStat], config: &AppConfig) {
    for stat in stats {
        let device = stat.name.as_str();
        if config.ignore_loop_devices && device.starts_with("loop") {
            continue;
        }
        let diskstats = &metrics.diskstats;
        diskstats
            .with_label_values(&[device, "reads"])
            .set(prometheus_u64(stat.reads));
        diskstats
            .with_label_values(&[device, "reads_merged"])
            .set(prometheus_u64(stat.merged));
        diskstats
            .with_label_values(&[device, "sectors_read"])
            .set(prometheus_u64(stat.sectors_read));
        diskstats
            .with_label_values(&[device, "time_reading_ms"])
            .set(prometheus_u64(stat.time_reading));
        diskstats
            .with_label_values(&[device, "writes"])
            .set(prometheus_u64(stat.writes));
        diskstats
            .with_label_values(&[device, "writes_merged"])
            .set(prometheus_u64(stat.writes_merged));
        diskstats
            .with_label_values(&[device, "sectors_written"])
            .set(prometheus_u64(stat.sectors_written));
        diskstats
            .with_label_values(&[device, "time_writing_ms"])
            .set(prometheus_u64(stat.time_writing));
        diskstats
            .with_label_values(&[device, "in_progress"])
            .set(prometheus_u64(stat.in_progress));
        diskstats
            .with_label_values(&[device, "time_in_progress_ms"])
            .set(prometheus_u64(stat.time_in_progress));
        diskstats
            .with_label_values(&[device, "weighted_time_in_progress_ms"])
            .set(prometheus_u64(stat.weighted_time_in_progress));

        if let Some(value) = stat.discards {
            diskstats
                .with_label_values(&[device, "discards"])
                .set(prometheus_u64(value));
        }
        if let Some(value) = stat.discards_merged {
            diskstats
                .with_label_values(&[device, "discards_merged"])
                .set(prometheus_u64(value));
        }
        if let Some(value) = stat.sectors_discarded {
            diskstats
                .with_label_values(&[device, "sectors_discarded"])
                .set(prometheus_u64(value));
        }
        if let Some(value) = stat.time_discarding {
            diskstats
                .with_label_values(&[device, "time_discarding_ms"])
                .set(prometheus_u64(value));
        }
        if let Some(value) = stat.flushes {
            diskstats
                .with_label_values(&[device, "flushes"])
                .set(prometheus_u64(value));
        }
        if let Some(value) = stat.time_flushing {
            diskstats
                .with_label_values(&[device, "time_flushing_ms"])
                .set(prometheus_u64(value));
        }
    }
}

fn update_netdev(
    metrics: &ProcfsMetrics,
    devs: &HashMap<String, procfs::net::DeviceStatus>,
    config: &AppConfig,
) {
    for (name, dev) in devs {
        if config.ignore_ppp_interfaces && name.starts_with("ppp") {
            continue;
        }
        if config.ignore_veth_interfaces && (name.starts_with("veth") || name.starts_with("br-")) {
            continue;
        }
        let netdev = &metrics.netdev;
        let iface = name.as_str();
        netdev
            .with_label_values(&[iface, "recv_bytes"])
            .set(prometheus_u64(dev.recv_bytes));
        netdev
            .with_label_values(&[iface, "recv_packets"])
            .set(prometheus_u64(dev.recv_packets));
        netdev
            .with_label_values(&[iface, "recv_errs"])
            .set(prometheus_u64(dev.recv_errs));
        netdev
            .with_label_values(&[iface, "recv_drop"])
            .set(prometheus_u64(dev.recv_drop));
        netdev
            .with_label_values(&[iface, "recv_fifo"])
            .set(prometheus_u64(dev.recv_fifo));
        netdev
            .with_label_values(&[iface, "recv_frame"])
            .set(prometheus_u64(dev.recv_frame));
        netdev
            .with_label_values(&[iface, "recv_compressed"])
            .set(prometheus_u64(dev.recv_compressed));
        netdev
            .with_label_values(&[iface, "recv_multicast"])
            .set(prometheus_u64(dev.recv_multicast));
        netdev
            .with_label_values(&[iface, "sent_bytes"])
            .set(prometheus_u64(dev.sent_bytes));
        netdev
            .with_label_values(&[iface, "sent_packets"])
            .set(prometheus_u64(dev.sent_packets));
        netdev
            .with_label_values(&[iface, "sent_errs"])
            .set(prometheus_u64(dev.sent_errs));
        netdev
            .with_label_values(&[iface, "sent_drop"])
            .set(prometheus_u64(dev.sent_drop));
        netdev
            .with_label_values(&[iface, "sent_fifo"])
            .set(prometheus_u64(dev.sent_fifo));
        netdev
            .with_label_values(&[iface, "sent_colls"])
            .set(prometheus_u64(dev.sent_colls));
        netdev
            .with_label_values(&[iface, "sent_carrier"])
            .set(prometheus_u64(dev.sent_carrier));
        netdev
            .with_label_values(&[iface, "sent_compressed"])
            .set(prometheus_u64(dev.sent_compressed));
    }
}

/// Every label value `tcp_state_label` can return. Counts are seeded from this
/// list so a state that drops to zero reports zero instead of keeping its last
/// value.
const TCP_STATE_LABELS: [&str; 12] = [
    "established",
    "syn_sent",
    "syn_recv",
    "fin_wait_1",
    "fin_wait_2",
    "time_wait",
    "close",
    "close_wait",
    "last_ack",
    "listen",
    "closing",
    "new_syn_recv",
];

/// Every label value `udp_state_label` can return.
const UDP_STATE_LABELS: [&str; 2] = ["established", "close"];

const fn tcp_state_label(state: &TcpState) -> &'static str {
    match state {
        TcpState::Established => "established",
        TcpState::SynSent => "syn_sent",
        TcpState::SynRecv => "syn_recv",
        TcpState::FinWait1 => "fin_wait_1",
        TcpState::FinWait2 => "fin_wait_2",
        TcpState::TimeWait => "time_wait",
        TcpState::Close => "close",
        TcpState::CloseWait => "close_wait",
        TcpState::LastAck => "last_ack",
        TcpState::Listen => "listen",
        TcpState::Closing => "closing",
        TcpState::NewSynRecv => "new_syn_recv",
    }
}

const fn udp_state_label(state: &UdpState) -> &'static str {
    match state {
        UdpState::Established => "established",
        UdpState::Close => "close",
    }
}

fn update_tcp(metrics: &ProcfsMetrics, entries: &[procfs::net::TcpNetEntry]) {
    let mut counts: HashMap<&'static str, u64> =
        TCP_STATE_LABELS.iter().map(|state| (*state, 0)).collect();
    for entry in entries {
        *counts.entry(tcp_state_label(&entry.state)).or_insert(0) += 1;
    }

    for (state, count) in counts {
        metrics
            .tcp_sockets
            .with_label_values(&[state])
            .set(prometheus_u64(count));
    }
}

fn udp_queue_lengths(queues: impl Iterator<Item = (u32, u32)>) -> (u64, u64) {
    queues.fold((0_u64, 0_u64), |(tx, rx), (entry_tx, entry_rx)| {
        (tx + u64::from(entry_tx), rx + u64::from(entry_rx))
    })
}

fn update_udp_queue_values(metrics: &ProcfsMetrics, tx: u64, rx: u64, ip: &str) {
    metrics
        .udp_queues
        .with_label_values(&["tx", ip])
        .set(prometheus_u64(tx));
    metrics
        .udp_queues
        .with_label_values(&["rx", ip])
        .set(prometheus_u64(rx));
}

fn update_udp_queues(metrics: &ProcfsMetrics, entries: &[procfs::net::UdpNetEntry], ip: &str) {
    let (tx, rx) = udp_queue_lengths(entries.iter().map(|entry| (entry.tx_queue, entry.rx_queue)));
    update_udp_queue_values(metrics, tx, rx, ip);
}

fn parse_udp_queue_table(contents: &str) -> Result<(u64, u64), String> {
    let mut lines = contents.lines();
    let header = lines
        .next()
        .ok_or_else(|| "UDP socket table is missing its header".to_string())?;
    let columns = header.split_whitespace().collect::<Vec<_>>();
    if columns.get(4) != Some(&"tx_queue") || columns.get(5) != Some(&"rx_queue") {
        return Err(format!("unexpected UDP socket-table header: {header:?}"));
    }

    let mut tx_total = 0_u64;
    let mut rx_total = 0_u64;
    for (index, line) in lines.enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let queue = line
            .split_whitespace()
            .nth(4)
            .ok_or_else(|| format!("line {}: missing tx_queue:rx_queue field", index + 2))?;
        let (tx, rx) = queue
            .split_once(':')
            .ok_or_else(|| format!("line {}: malformed queue field {queue:?}", index + 2))?;
        let tx = u64::from_str_radix(tx, 16)
            .map_err(|error| format!("line {}: invalid tx queue {tx:?}: {error}", index + 2))?;
        let rx = u64::from_str_radix(rx, 16)
            .map_err(|error| format!("line {}: invalid rx queue {rx:?}: {error}", index + 2))?;
        tx_total = tx_total
            .checked_add(tx)
            .ok_or_else(|| "UDP transmit queue total overflowed u64".to_string())?;
        rx_total = rx_total
            .checked_add(rx)
            .ok_or_else(|| "UDP receive queue total overflowed u64".to_string())?;
    }
    Ok((tx_total, rx_total))
}

fn read_udp_queue_table(path: &Path) -> Result<Option<(u64, u64)>, String> {
    match fs::read_to_string(path) {
        Ok(contents) => parse_udp_queue_table(&contents).map(Some),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("failed to read {}: {error}", path.display())),
    }
}

fn update_udp(metrics: &ProcfsMetrics, entries: &[procfs::net::UdpNetEntry]) {
    let mut counts: HashMap<&'static str, u64> =
        UDP_STATE_LABELS.iter().map(|state| (*state, 0)).collect();
    for entry in entries {
        *counts.entry(udp_state_label(&entry.state)).or_insert(0) += 1;
    }

    for (state, count) in counts {
        metrics
            .udp_sockets
            .with_label_values(&[state])
            .set(prometheus_u64(count));
    }
    update_udp_queues(metrics, entries, "v4");
}

fn update_arp(metrics: &ProcfsMetrics, entries: &[procfs::net::ARPEntry]) {
    let mut counts: HashMap<&str, u64> = HashMap::new();
    for entry in entries {
        *counts.entry(entry.device.as_str()).or_insert(0) += 1;
    }

    for (device, count) in counts {
        metrics
            .arp_entries
            .with_label_values(&[device])
            .set(prometheus_u64(count));
    }
}

fn to_snake_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    let mut prev: Option<char> = None;

    while let Some(ch) = chars.next() {
        if !ch.is_ascii_alphanumeric() {
            if !out.ends_with('_') {
                out.push('_');
            }
            prev = Some(ch);
            continue;
        }

        let next = chars.peek().copied();
        if let Some(prev_ch) = prev {
            let prev_is_lower = prev_ch.is_ascii_lowercase();
            let prev_is_upper = prev_ch.is_ascii_uppercase();
            let prev_is_digit = prev_ch.is_ascii_digit();
            let is_upper = ch.is_ascii_uppercase();
            let is_lower = ch.is_ascii_lowercase();
            let is_digit = ch.is_ascii_digit();

            let starts_new_word = (is_upper
                && (prev_is_lower
                    || prev_is_digit
                    || (prev_is_upper && next.is_some_and(|n| n.is_ascii_lowercase()))))
                || (is_digit && (prev_is_lower || prev_is_upper))
                || (is_lower && prev_is_digit);
            if !out.is_empty() && starts_new_word && !out.ends_with('_') {
                out.push('_');
            }
        }

        out.push(ch.to_ascii_lowercase());
        prev = Some(ch);
    }

    let out = out.trim_matches('_').to_string();
    if out.is_empty() {
        "unknown".to_string()
    } else {
        out
    }
}

fn kernel_counter_field_name(section: &str, field: &str) -> String {
    let field_key = match (section, field) {
        ("Ip", "ReasmOKs") => "reasm_oks".to_string(),
        ("Ip", "FragOKs") => "frag_oks".to_string(),
        _ => to_snake_case(field),
    };
    format!("{}_{field_key}", to_snake_case(section))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KernelInteger {
    Signed(i64),
    Unsigned(u64),
}

impl KernelInteger {
    fn parse(value: &str) -> Result<Self, std::num::ParseIntError> {
        if value.starts_with('-') {
            value.parse().map(Self::Signed)
        } else {
            value.parse().map(Self::Unsigned)
        }
    }

    const fn sample(self) -> f64 {
        match self {
            Self::Signed(value) => prometheus_i64(value),
            Self::Unsigned(value) => prometheus_u64(value),
        }
    }
}

fn parse_sectioned_integer_table(contents: &str) -> Result<HashMap<String, KernelInteger>, String> {
    let mut headers: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut parsed = HashMap::new();

    for (line_index, line) in contents.lines().enumerate() {
        let line_number = line_index + 1;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let mut parts = line.split_whitespace();
        let section_raw = parts
            .next()
            .ok_or_else(|| format!("line {line_number}: missing section"))?;
        let Some(section) = section_raw.strip_suffix(':') else {
            return Err(format!(
                "line {line_number}: section {section_raw:?} is missing ':'"
            ));
        };
        if section.is_empty() {
            return Err(format!("line {line_number}: empty section name"));
        }

        let columns: Vec<&str> = parts.collect();
        if columns.is_empty() {
            return Err(format!(
                "line {line_number}: section {section:?} has no columns"
            ));
        }

        if let Some(fields) = headers.remove(section) {
            if fields.len() != columns.len() {
                return Err(format!(
                    "line {line_number}: section {section:?} has {} values for {} fields",
                    columns.len(),
                    fields.len()
                ));
            }

            for (field, value_text) in fields.iter().zip(columns) {
                let value = KernelInteger::parse(value_text).map_err(|error| {
                    format!(
                        "line {line_number}: section {section:?} field {field:?} has invalid integer {value_text:?}: {error}"
                    )
                })?;
                let name = kernel_counter_field_name(section, field);
                if parsed.insert(name, value).is_some() {
                    return Err(format!(
                        "line {line_number}: duplicate normalized field {section}:{field}"
                    ));
                }
            }
        } else {
            if columns
                .iter()
                .all(|value| KernelInteger::parse(value).is_ok())
            {
                return Err(format!(
                    "line {line_number}: section {section:?} has values without a preceding header"
                ));
            }
            let previous = headers.insert(section, columns);
            debug_assert!(previous.is_none(), "header was absent after remove");
        }
    }

    if !headers.is_empty() {
        let mut sections: Vec<_> = headers.into_keys().collect();
        sections.sort_unstable();
        return Err(format!(
            "missing value rows for section header(s): {}",
            sections.join(", ")
        ));
    }

    if parsed.is_empty() {
        return Err("no kernel network counters found".to_owned());
    }
    Ok(parsed)
}

fn update_sectioned_integer_file(
    path: &'static str,
    source: &'static str,
    metric: &GaugeVec,
) -> CollectionReport {
    let contents = match fs::read_to_string(path) {
        Ok(contents) => contents,
        Err(error) => {
            if debug_enabled() {
                eprintln!("procfs: failed to collect {source}: {error}");
            }
            return CollectionReport::error();
        }
    };

    let parsed = match parse_sectioned_integer_table(&contents) {
        Ok(parsed) => parsed,
        Err(error) => {
            if debug_enabled() {
                eprintln!("procfs: failed to collect {source}: {error}");
            }
            return CollectionReport::error();
        }
    };

    for (field, value) in parsed {
        metric
            .with_label_values(&[field.as_str()])
            .set(value.sample());
    }
    CollectionReport::success()
}

fn update_snmp(metrics: &ProcfsMetrics) -> CollectionReport {
    update_sectioned_integer_file("/proc/net/snmp", "snmp", &metrics.snmp)
}

fn update_netstat(metrics: &ProcfsMetrics) -> CollectionReport {
    update_sectioned_integer_file("/proc/net/netstat", "netstat", &metrics.netstat)
}

fn update_loadavg(metrics: &ProcfsMetrics, loadavg: &LoadAverage) {
    metrics
        .load_average
        .with_label_values(&["1"])
        .set(f64::from(loadavg.one));
    metrics
        .load_average
        .with_label_values(&["5"])
        .set(f64::from(loadavg.five));
    metrics
        .load_average
        .with_label_values(&["15"])
        .set(f64::from(loadavg.fifteen));

    metrics
        .load_processes
        .with_label_values(&["running"])
        .set(f64::from(loadavg.cur));
    metrics
        .load_processes
        .with_label_values(&["total"])
        .set(f64::from(loadavg.max));
    metrics
        .load_processes
        .with_label_values(&["latest_pid"])
        .set(f64::from(loadavg.latest_pid));
}

fn update_uptime(metrics: &ProcfsMetrics, uptime: &Uptime) {
    metrics.uptime_seconds.set(uptime.uptime);
    metrics.uptime_idle_seconds.set(uptime.idle);
}

fn record_collection_error(
    report: &mut CollectionReport,
    source: &'static str,
    error: &impl std::fmt::Display,
) {
    report.record_error();
    if debug_enabled() {
        eprintln!("procfs: failed to collect {source}: {error}");
    }
}

pub fn update_metrics(config: &AppConfig) -> CollectionReport {
    let metrics = metrics();
    let mut report = CollectionReport::success();

    // Dynamic label sets must describe this scrape only. Clear them before
    // touching /proc so a read failure cannot preserve last scrape's series.
    metrics.reset_dynamic();

    match Uptime::current() {
        Ok(uptime) => update_uptime(metrics, &uptime),
        Err(error) => {
            metrics.uptime_seconds.set(f64::NAN);
            metrics.uptime_idle_seconds.set(f64::NAN);
            record_collection_error(&mut report, "uptime", &error);
        }
    }
    match LoadAverage::current() {
        Ok(loadavg) => update_loadavg(metrics, &loadavg),
        Err(error) => record_collection_error(&mut report, "loadavg", &error),
    }
    match Meminfo::current() {
        Ok(meminfo) => update_meminfo(metrics, &meminfo),
        Err(error) => record_collection_error(&mut report, "meminfo", &error),
    }
    if let Err(error) = collect_kernel_stats(metrics) {
        for metric in [
            &metrics.cpu_boot_time_seconds,
            &metrics.processes_running,
            &metrics.processes_blocked,
        ] {
            metric.set(f64::NAN);
        }
        record_collection_error(&mut report, "stat", &error);
    }
    match procfs::vmstat() {
        Ok(vmstat) => {
            for (key, value) in vmstat {
                metrics
                    .vmstat
                    .with_label_values(&[key.as_str()])
                    .set(prometheus_i64(value));
            }
        }
        Err(error) => record_collection_error(&mut report, "vmstat", &error),
    }
    match procfs::diskstats() {
        Ok(stats) => update_diskstats(metrics, &stats, config),
        Err(error) => record_collection_error(&mut report, "diskstats", &error),
    }
    match procfs::net::dev_status() {
        Ok(devs) => update_netdev(metrics, &devs, config),
        Err(error) => record_collection_error(&mut report, "netdev", &error),
    }
    match procfs::net::tcp() {
        Ok(entries) => update_tcp(metrics, &entries),
        Err(error) => record_collection_error(&mut report, "tcp", &error),
    }
    match procfs::net::udp() {
        Ok(entries) => update_udp(metrics, &entries),
        Err(error) => record_collection_error(&mut report, "udp", &error),
    }
    match read_udp_queue_table(Path::new("/proc/net/udp6")) {
        Ok(Some((tx, rx))) => update_udp_queue_values(metrics, tx, rx, "v6"),
        Ok(None) => {}
        Err(error) => record_collection_error(&mut report, "udp6 queues", &error),
    }
    match procfs::net::arp() {
        Ok(entries) => update_arp(metrics, &entries),
        Err(error) => record_collection_error(&mut report, "arp", &error),
    }
    report.merge(update_snmp(metrics));
    report.merge(update_netstat(metrics));
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kernel_cpu_ids_survive_hotplug_and_tick_conversion_is_not_truncated() {
        let content = "cpu 300 0 0 0\ncpu0 300 0 0 0\ncpu7 18446744073709551615 0 0 0 2\nctxt 10\nbtime 100\nprocesses 3\n";
        let snapshot = parse_kernel_stats(content).unwrap();
        assert_eq!(
            snapshot
                .cpus
                .iter()
                .map(|cpu| cpu.label)
                .collect::<Vec<_>>(),
            ["total", "cpu0", "cpu7"]
        );
        assert_eq!(snapshot.running, None);
        let metric = CounterVec::new(
            prometheus::Opts::new("test_cpu_ticks_total", "test"),
            &["cpu", "mode"],
        )
        .unwrap();
        let guest = CounterVec::new(
            prometheus::Opts::new("test_guest_total", "test"),
            &["cpu", "mode"],
        )
        .unwrap();
        let iowait = GaugeVec::new(prometheus::Opts::new("test_iowait", "test"), &["cpu"]).unwrap();
        for cpu in &snapshot.cpus {
            set_cpu_time(&metric, &guest, &iowait, cpu, 300.0).unwrap();
        }
        assert_eq!(metric.with_label_values(&["cpu0", "user"]).get(), 1.0);
        assert_eq!(
            metric.with_label_values(&["cpu7", "user"]).get(),
            prometheus_u64(u64::MAX) / 300.0
        );
        assert_eq!(
            prometheus::core::Collector::collect(&metric)[0]
                .get_metric()
                .len(),
            12
        );
    }

    #[test]
    fn kernel_counters_preserve_resets_and_iowait_is_a_gauge() {
        let registry = Registry::new();
        let metrics = ProcfsMetrics::new(&registry);
        for (cpu, ctxt, forks, expected_iowait) in [
            ("cpu 300 0 0 0 600", "9007199254740993", "7", 2.0),
            ("cpu 600 0 0 0 300", "4", "2", 1.0),
        ] {
            let input = format!("{cpu}\nctxt {ctxt}\nbtime 10\nprocesses {forks}\n");
            let snapshot = parse_kernel_stats(&input).unwrap();
            update_kernel_stats(&metrics, &snapshot, 300).unwrap();
            assert_eq!(
                metrics
                    .cpu_context_switches_total
                    .with_label_values(&[] as &[&str])
                    .get(),
                ctxt.parse::<u64>().unwrap()
            );
            assert_eq!(
                metrics
                    .processes_forked_total
                    .with_label_values(&[] as &[&str])
                    .get(),
                forks.parse::<u64>().unwrap()
            );
            assert_eq!(
                metrics
                    .cpu_iowait_seconds
                    .with_label_values(&["total"])
                    .get(),
                expected_iowait
            );
            let families = registry.gather();
            let cpu = families
                .iter()
                .find(|f| f.get_name() == "cpu_seconds_total")
                .unwrap();
            assert_eq!(cpu.get_field_type(), prometheus::proto::MetricType::COUNTER);
            assert_eq!(cpu.get_metric().len(), 4);
        }
        metrics.reset_dynamic();
        assert!(!registry.gather().iter().any(|f| matches!(
            f.get_name(),
            "cpu_context_switches_total"
                | "processes_forked_total"
                | "cpu_seconds_total"
                | "cpu_guest_seconds_total"
                | "cpu_iowait_seconds"
        )));
    }

    #[test]
    fn guest_cpu_time_is_separate_from_primary_modes() {
        let registry = Registry::new();
        let metrics = ProcfsMetrics::new(&registry);
        let row =
            parse_cpu_times("cpu7", "100 50 20 300 10 5 7 3 40 15".split_whitespace()).unwrap();
        set_cpu_time(
            &metrics.cpu_seconds_total,
            &metrics.cpu_guest_seconds_total,
            &metrics.cpu_iowait_seconds,
            &row,
            1.0,
        )
        .unwrap();
        let families = registry.gather();
        let primary = families
            .iter()
            .find(|f| f.get_name() == "cpu_seconds_total")
            .unwrap();
        assert_eq!(primary.get_metric().len(), 7);
        let sum: f64 = primary
            .get_metric()
            .iter()
            .map(|m| m.get_counter().get_value())
            .sum();
        assert_eq!(sum, 485.0);
        let guest = families
            .iter()
            .find(|f| f.get_name() == "cpu_guest_seconds_total")
            .unwrap();
        assert_eq!(guest.get_metric().len(), 2);
        assert_eq!(
            metrics
                .cpu_guest_seconds_total
                .with_label_values(&["cpu7", "guest"])
                .get(),
            40.0
        );
        assert_eq!(
            metrics
                .cpu_iowait_seconds
                .with_label_values(&["cpu7"])
                .get(),
            10.0
        );
    }

    #[test]
    fn kernel_stat_rejects_duplicate_and_incomplete_cpu_rows() {
        let tail = "\nctxt 10\nbtime 100\nprocesses 3\n";
        for cpus in [
            "cpu0 1 2 3 4",
            "cpu 1 2 3",
            "cpu 1 2 3 4\ncpu0 1 2 3 4\ncpu0 5 6 7 8",
            "cpu 1 2 3 4\ncpufoo 1 2 3 4",
        ] {
            assert!(parse_kernel_stats(&format!("{cpus}{tail}")).is_err());
        }
    }

    /// The seeded label lists must stay in sync with the label functions,
    /// otherwise a state that drops to zero would keep its previous value.
    #[test]
    fn tcp_state_labels_cover_every_variant() {
        let all = [
            TcpState::Established,
            TcpState::SynSent,
            TcpState::SynRecv,
            TcpState::FinWait1,
            TcpState::FinWait2,
            TcpState::TimeWait,
            TcpState::Close,
            TcpState::CloseWait,
            TcpState::LastAck,
            TcpState::Listen,
            TcpState::Closing,
            TcpState::NewSynRecv,
        ];
        assert_eq!(all.len(), TCP_STATE_LABELS.len());
        for state in &all {
            let label = tcp_state_label(state);
            assert!(
                TCP_STATE_LABELS.contains(&label),
                "{label} missing from TCP_STATE_LABELS"
            );
        }
    }

    #[test]
    fn snake_case_matches_exported_kernel_field_names() {
        assert_eq!(to_snake_case("MemTotal"), "mem_total");
        assert_eq!(to_snake_case("SyncookiesSent"), "syncookies_sent");
        assert_eq!(to_snake_case("IcmpMsg"), "icmp_msg");
        assert_eq!(to_snake_case("InType0"), "in_type_0");
        assert_eq!(to_snake_case("MPTcpExt"), "mp_tcp_ext");
        assert_eq!(kernel_counter_field_name("Ip", "ReasmOKs"), "ip_reasm_oks");
        assert_eq!(kernel_counter_field_name("Ip", "FragOKs"), "ip_frag_oks");
    }

    #[test]
    fn sectioned_integer_table_allows_missing_optional_sections() {
        let input = "Tcp: MaxConn ActiveOpens\nTcp: -1 42\nUdp: InDatagrams NoPorts\nUdp: 7 3\n";
        let parsed = parse_sectioned_integer_table(input).expect("valid table");

        assert_eq!(parsed.get("tcp_max_conn"), Some(&KernelInteger::Signed(-1)));
        assert_eq!(
            parsed.get("tcp_active_opens"),
            Some(&KernelInteger::Unsigned(42))
        );
        assert_eq!(
            parsed.get("udp_in_datagrams"),
            Some(&KernelInteger::Unsigned(7))
        );
        assert!(!parsed.keys().any(|field| field.starts_with("udp_lite_")));
    }

    #[test]
    fn sectioned_integer_table_includes_new_sections_automatically() {
        let input = "IcmpMsg: InType0 OutType3\nIcmpMsg: 11 22\n";
        let parsed = parse_sectioned_integer_table(input).expect("valid table");

        assert_eq!(
            parsed,
            HashMap::from([
                (
                    "icmp_msg_in_type_0".to_string(),
                    KernelInteger::Unsigned(11)
                ),
                (
                    "icmp_msg_out_type_3".to_string(),
                    KernelInteger::Unsigned(22)
                ),
            ])
        );
    }

    #[test]
    fn sectioned_integer_table_preserves_full_unsigned_range_and_rejects_collisions() {
        let parsed = parse_sectioned_integer_table(
            "Tcp: MaxConn ActiveOpens\nTcp: -1 18446744073709551615\n",
        )
        .unwrap();
        assert_eq!(parsed["tcp_max_conn"], KernelInteger::Signed(-1));
        assert_eq!(
            parsed["tcp_active_opens"],
            KernelInteger::Unsigned(u64::MAX)
        );
        assert!(parse_sectioned_integer_table("Tcp: ActiveOpens ActiveOpens\nTcp: 1 2\n").is_err());
        assert!(
            parse_sectioned_integer_table("Tcp: ActiveOpens\nTcp: 1\nTcp: ActiveOpens\nTcp: 2\n")
                .is_err()
        );
        assert!(parse_sectioned_integer_table("").is_err());
    }

    #[test]
    fn sectioned_integer_table_rejects_cardinality_mismatch() {
        let input = "Udp: InDatagrams NoPorts\nUdp: 7\n";
        let error = parse_sectioned_integer_table(input).expect_err("mismatch must fail");
        assert!(error.contains("1 values for 2 fields"), "{error}");
    }

    #[test]
    fn sectioned_integer_table_rejects_orphan_values() {
        let error =
            parse_sectioned_integer_table("Udp: 1 2\n").expect_err("orphan values must fail");
        assert!(error.contains("without a preceding header"), "{error}");
    }

    #[test]
    fn sectioned_integer_table_rejects_incomplete_header() {
        let error = parse_sectioned_integer_table("Udp: InDatagrams NoPorts\n")
            .expect_err("header without values must fail");
        assert!(error.contains("missing value rows"), "{error}");
    }

    #[test]
    fn udp_queue_table_parser_reads_only_queue_totals() {
        let table = "  sl  local_address remote_address st tx_queue rx_queue tr tm->when retrnsmt uid timeout inode\n  1: 00000000000000000000000001000000:1234 00000000000000000000000000000000:0000 07 00000002:00000003 00:00000000 00000000 0 0 1\n  2: 00000000000000000000000001000000:1235 00000000000000000000000000000000:0000 07 FFFFFFFF:00000004 00:00000000 00000000 0 0 2\n";
        assert_eq!(
            parse_udp_queue_table(table),
            Ok((u64::from(u32::MAX) + 2, 7))
        );
        assert!(parse_udp_queue_table("header\nbroken\n").is_err());
        assert!(parse_udp_queue_table("").is_err());
        assert!(parse_udp_queue_table("sl local remote st wrong columns\n").is_err());
    }

    #[test]
    fn udp_queue_lengths_sum_without_u32_overflow() {
        let queues = [(u32::MAX, 2_u32), (7_u32, u32::MAX)];
        assert_eq!(
            udp_queue_lengths(queues.into_iter()),
            (u64::from(u32::MAX) + 7, u64::from(u32::MAX) + 2)
        );
    }

    #[test]
    fn udp_state_labels_cover_every_variant() {
        let all = [UdpState::Established, UdpState::Close];
        assert_eq!(all.len(), UDP_STATE_LABELS.len());
        for state in &all {
            let label = udp_state_label(state);
            assert!(
                UDP_STATE_LABELS.contains(&label),
                "{label} missing from UDP_STATE_LABELS"
            );
        }
    }
}
