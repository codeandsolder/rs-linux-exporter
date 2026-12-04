# Exported Metrics

This file lists all metrics currently exported by the service, grouped by collection source.

## Automated parsing contract (important for future edits)

If you add or edit sections for this file, keep these formatting rules or the
`tools/metrics-tool/src/schema.rs` parser will miss data:

- Metric groups must remain as `## <Group Name>` sections.
- Group metric tables must keep the exact table form:
  - header: `| Metric | Type | Description |`
  - rows only for real metrics in that group
  - metric names in backticks (`` `metric_name` ``)
- Add/maintain labels and fields under `## Metric labels and field catalogs`.
- Keep a section like:
  - ``### <metric> label values (`label_name`):`` with a markdown bullet list
  - ``### <metric> field values ...:`` with a markdown bullet list
- If a metric uses fixed labels, include ``### <metric> labels: `label1`, `label2`...`` (or
  equivalent bullet style already used in this file).
- For `netstat`/`snmp`/`vmstat`/`meminfo` style families, keep field lists
  complete, and keep `--with-runtime-fields` regeneration if values are host-
  dependent.
- Avoid free-form prose inside metric tables and catalog lists unless it is still valid
  markdown list/table content.

## Core

| Metric | Type | Description |
|---|---|---|
| `metrics_requests_total` | IntCounter | Total number of metrics endpoint requests |
| `metrics_requests_denied_total` | IntCounter | Total number of metrics endpoint requests denied by authentication or ACL |
| `node_scrape_collector_duration_seconds` | GaugeVec | node_exporter-compatible duration of each enabled collector scrape |
| `node_scrape_collector_success` | GaugeVec | node_exporter-compatible success state for each enabled collector (1 = success) |
| `background_collector_refresh_in_progress` | GaugeVec | Whether a background collector refresh is in progress. |
| `background_collector_refresh_success` | GaugeVec | Whether the most recently completed background collector refresh succeeded. |
| `background_collector_refresh_timestamp_seconds` | GaugeVec | Unix timestamp of the most recently completed background collector refresh. |
| `background_collector_last_success_timestamp_seconds` | GaugeVec | Unix timestamp of the most recently successful background collector refresh. |

## push_health

| Metric | Type | Description |
|---|---|---|
| `metrics_push_attempts_total` | Counter | HTTP requests attempted, including replay and retries. |
| `metrics_push_failures_total` | Counter | HTTP requests that did not receive a successful acknowledgement. |
| `metrics_push_dropped_batches_total` | Counter | Admitted batches lost or corrupt spool frames discarded. |
| `metrics_push_rejected_payloads_total` | Counter | Payloads rejected by admission or worker closure. |
| `metrics_push_outstanding_payloads` | Gauge | Admitted payloads not yet acknowledged, spooled or dropped. |
| `metrics_push_outstanding_bytes` | Gauge | Accounted bytes reserved by those payloads (not process RSS). |
| `metrics_push_sent_batches_total` | Counter | Successfully acknowledged HTTP requests. |
| `metrics_push_sent_samples_total` | Counter | Samples in acknowledged requests, including replay. |
| `metrics_push_sent_compressed_bytes_total` | Counter | Compressed body bytes acknowledged by the server. |
| `metrics_push_sent_uncompressed_bytes_total` | Counter | Uncompressed sample bytes in acknowledged requests. |
| `metrics_push_replayed_batches_total` | Counter | Successfully acknowledged requests containing persisted data. |
| `metrics_push_encoded_samples_total` | Counter | Samples compressed by this worker for live delivery. |
| `metrics_push_encoded_compressed_bytes_total` | Counter | Compressed bytes produced for live delivery. |
| `metrics_push_encoded_uncompressed_bytes_total` | Counter | Uncompressed bytes encoded for live delivery. |
| `metrics_push_request_duration_microseconds_total` | Counter | Cumulative elapsed time for successful and failed HTTP attempts. |
| `metrics_push_last_request_duration_microseconds` | Gauge | Elapsed time of the most recently completed HTTP attempt. |
| `metrics_push_pending_batches` | Gauge | Encoded batches awaiting acknowledgement in RAM. |
| `metrics_push_spool_bytes` | Gauge | Bytes of published spool files awaiting acknowledgement. |
| `metrics_push_oldest_pending_age_seconds` | Gauge | Age of the oldest encoded RAM or persisted batch; zero when empty. |
| `metrics_push_last_success_unixtime` | Gauge | Unix seconds of the most recent acknowledgement, or zero before one. |

Available when active push is configured. The sender health observations are shared by both pull formats and the push sampler; counters are process-local.

## cgroup

| Metric | Type | Description |
|---|---|---|
| `cgroup_units` | Gauge | Number of discovered systemd service cgroups |
| `cgroup_cpu_seconds_total` | CounterVec | Cumulative cgroup v2 CPU time by service and kind |
| `cgroup_cpu_periods_total` | CounterVec | Cumulative cgroup v2 CPU period/throttling counters |
| `cgroup_memory_bytes` | GaugeVec | Current/peak memory and swap usage by cgroup v2 service |
| `cgroup_memory_stat_bytes` | GaugeVec | Selected byte-valued cgroup v2 memory.stat fields (when `cgroup_detailed_metrics = true`) |
| `cgroup_memory_events_total` | CounterVec | Cumulative cgroup v2 memory event counters |
| `cgroup_pids_current` | GaugeVec | Current process/thread count in each cgroup v2 service |
| `cgroup_state` | GaugeVec | cgroup v2 populated/frozen state flags |
| `cgroup_io_bytes_total` | CounterVec | Cumulative cgroup v2 I/O bytes by device and operation |
| `cgroup_io_operations_total` | CounterVec | Cumulative cgroup v2 I/O operations by device and operation |
| `cgroup_pressure_seconds_total` | CounterVec | Cumulative per-service PSI stall time |
| `cgroup_pressure_stall_ratio` | GaugeVec | Per-service PSI stall fraction over 10/60/300 second windows (when `cgroup_detailed_metrics = true`) |

## filefd

| Metric | Type | Description |
|---|---|---|
| `filefd_allocated` | Gauge | Number of allocated system-wide file table entries from `/proc/sys/fs/file-nr` |
| `filefd_maximum` | Gauge | System-wide file table maximum from `/proc/sys/fs/file-nr` |

## schedstat

| Metric | Type | Description |
|---|---|---|
| `schedstat_running_seconds_total` | CounterVec | Cumulative seconds each CPU spent running processes |
| `schedstat_waiting_seconds_total` | CounterVec | Cumulative seconds processes spent waiting for each CPU |
| `schedstat_timeslices_total` | CounterVec | Cumulative timeslices executed by each CPU |

## nfs

| Metric | Type | Description |
|---|---|---|
| `nfs_packets_total` | CounterVec | Cumulative NFS client network packets by protocol |
| `nfs_connections_total` | CounterVec | Cumulative NFS client TCP connections |
| `nfs_rpcs_total` | CounterVec | Cumulative NFS client RPC operations |
| `nfs_rpc_retransmissions_total` | CounterVec | Cumulative NFS client RPC retransmissions |
| `nfs_rpc_authentication_refreshes_total` | CounterVec | Cumulative NFS client RPC authentication refreshes |
| `nfs_requests_total` | CounterVec | Cumulative NFSv2/v3 client requests by protocol version and procedure |
| `nfs_client_v4_procedures_total` | CounterVec | Cumulative NFSv4 client procedures by Linux kernel slot |
| `nfs_client_v4_procedure_info` | GaugeVec | Mapping of NFSv4 client kernel procedure slots to operation names |

The datasource follows `/proc/net/rpc/nfs` dynamically: an absent file is healthy/no-data and does not require restarting the exporter if NFS becomes active later. NFSv2/v3 procedure names follow the RPC procedure tables. NFSv4 uses numeric Linux client slot identities, because Linux changed its internal enum order. Join `nfs_client_v4_procedures_total` with `nfs_client_v4_procedure_info` on the slot label (and instance when querying multiple hosts) for names. The running kernel's mountstats table is resolved in a background worker; without a matching table, names use the verified common prefix and `op_N` for ambiguous slots. Only procedures actually reported by the kernel are emitted; a transient read or parse failure retains the previous snapshot and reports collection failure.

## nfsd

| Metric | Type | Description |
|---|---|---|
| `nfsd_reply_cache_hits_total` | CounterVec | Cumulative NFSd reply-cache hits |
| `nfsd_reply_cache_misses_total` | CounterVec | Cumulative NFSd reply-cache misses |
| `nfsd_reply_cache_nocache_total` | CounterVec | Cumulative NFSd non-cacheable reply-cache operations |
| `nfsd_file_handles_stale_total` | CounterVec | Cumulative NFSd stale file handles |
| `nfsd_disk_bytes_read_total` | CounterVec | Cumulative bytes read by NFSd |
| `nfsd_disk_bytes_written_total` | CounterVec | Cumulative bytes written by NFSd |
| `nfsd_server_threads` | GaugeVec | Current number of NFSd kernel threads |
| `nfsd_read_ahead_cache_size_blocks` | GaugeVec | Current NFSd read-ahead cache size in blocks |
| `nfsd_read_ahead_cache_not_found_total` | CounterVec | Cumulative NFSd read-ahead cache misses |
| `nfsd_packets_total` | CounterVec | Cumulative NFSd network packets by protocol |
| `nfsd_connections_total` | CounterVec | Cumulative NFSd TCP connections |
| `nfsd_rpc_errors_total` | CounterVec | Cumulative NFSd RPC errors by type |
| `nfsd_server_rpcs_total` | CounterVec | Cumulative NFSd RPC operations |
| `nfsd_requests_total` | CounterVec | Cumulative NFSd RPC requests by protocol version and procedure |
| `nfsd_v4_operations_total` | CounterVec | Cumulative NFSv4 server compound operations by protocol opcode |
| `nfsd_write_delegation_getattr_total` | CounterVec | Cumulative NFSv4 server write-delegation GETATTR callbacks |

The datasource follows `/proc/net/rpc/nfsd` dynamically with the same healthy/no-data behavior when the kernel server is inactive. RPC procedure totals, compound operation totals and write-delegation GETATTR callbacks are distinct metric families; they must not be summed as one request count. Server operation names use the protocol opcode table; future opcode slots retain `op_N` labels.

## kernel_hung

| Metric | Type | Description |
|---|---|---|
| `kernel_hung_tasks_total` | Counter | Number of tasks detected as hung by the kernel |

## watchdog

| Metric | Type | Description |
|---|---|---|
| `watchdog_bootstatus` | GaugeVec | Watchdog boot status |
| `watchdog_fw_version` | GaugeVec | Watchdog firmware version |
| `watchdog_nowayout` | GaugeVec | Watchdog nowayout setting |
| `watchdog_timeleft_seconds` | GaugeVec | Watchdog time left in seconds |
| `watchdog_timeout_seconds` | GaugeVec | Watchdog timeout in seconds |
| `watchdog_pretimeout_seconds` | GaugeVec | Watchdog pretimeout in seconds |
| `watchdog_access_cs0` | GaugeVec | Watchdog access_cs0 value when exposed by the driver |
| `watchdog_info` | GaugeVec | Watchdog identity, options, state and status information |

## uname

| Metric | Type | Description |
|---|---|---|
| `uname_info` | GaugeVec | Kernel/system identity from the uname system call |

## os

| Metric | Type | Description |
|---|---|---|
| `os_info` | GaugeVec | Operating-system identity from `/etc/os-release` or `/usr/lib/os-release` |
| `os_version_component` | GaugeVec | Numeric component of the leading dot-separated operating-system VERSION_ID, indexed from zero |
| `os_support_end_timestamp_seconds` | GaugeVec | Operating-system support-end date as a Unix timestamp when present |

## dmi

| Metric | Type | Description |
|---|---|---|
| `dmi_info` | GaugeVec | BIOS, board, chassis and product DMI identity |

## smart

| Metric | Type | Description |
|---|---|---|
| `smart_device_info` | GaugeVec | SMART device identity. |
| `smart_status_passed` | GaugeVec | Whether the device SMART health assessment passed. |
| `smart_temperature_celsius` | GaugeVec | Current SMART-reported device temperature. |
| `smart_power_on_hours` | GaugeVec | SMART-reported power-on hours. |
| `smart_power_cycles_total` | IntCounterVec | SMART-reported power-cycle count. |
| `smart_percentage_used` | GaugeVec | NVMe endurance percentage used. |
| `smart_available_spare_ratio` | GaugeVec | NVMe available spare as a ratio from 0 to 1. |
| `smart_unsafe_shutdowns_total` | IntCounterVec | NVMe unsafe shutdown count. |
| `smart_media_errors_total` | IntCounterVec | NVMe media/data integrity error count. |
| `smart_attribute_raw` | GaugeVec | Raw ATA SMART attribute value. |
| `smart_attribute_value` | GaugeVec | Normalized ATA SMART attribute value. |
| `smart_attribute_worst` | GaugeVec | Worst normalized ATA SMART attribute value. |
| `smart_attribute_threshold` | GaugeVec | ATA SMART attribute failure threshold. |
| `smart_attribute_failed` | GaugeVec | Whether an ATA SMART attribute is currently or previously failed. |

## journal

| Metric | Type | Description |
|---|---|---|
| `journal_events_total` | IntCounterVec | Incremental journal events collected at warning priority or higher. |
| `journal_critical_events_total` | IntCounterVec | Classified critical operating-system events observed in the journal. |
| `journal_last_critical_event_timestamp_seconds` | GaugeVec | Maximum Unix event timestamp observed for each classified critical event kind. |
| `journal_remote_syslog_events_total` | IntCounterVec | Remote syslog events ingested by udp514-journal for admitted senders. |
| `journal_remote_syslog_last_event_timestamp_seconds` | GaugeVec | Maximum Unix event timestamp observed for each admitted remote syslog sender. |
| `journal_remote_syslog_untracked_events_total` | IntCounterVec | Remote syslog events without an admitted sender identity, by reason and priority. |

Remote sender identities are admitted for the process lifetime, up to 1024 distinct nonempty identifiers of at most 256 UTF-8 bytes. Missing, oversized, and excess identities are counted in the separate untracked family, never merged into a real sender label. Priorities are 0–7 or unknown; transport uses the known journal transport types or unknown. Event timestamp gauges retain the maximum observed timestamp, even when delivery or journal realtime ordering differs.

## ntp

| Metric | Type | Description |
|---|---|---|
| `ntp_tracking_info` | GaugeVec | Current chrony reference identifier and leap status |
| `ntp_stratum` | Gauge | Current local NTP stratum |
| `ntp_reference_time_seconds` | Gauge | Unix timestamp of the current reference measurement |
| `ntp_system_offset_seconds` | Gauge | Current system-clock offset from NTP time |
| `ntp_last_offset_seconds` | Gauge | Last chrony clock offset sample |
| `ntp_rms_offset_seconds` | Gauge | RMS clock offset maintained by chrony |
| `ntp_frequency_ppm` | Gauge | Current clock frequency correction in ppm |
| `ntp_residual_frequency_ppm` | Gauge | Residual frequency error in ppm |
| `ntp_skew_ppm` | Gauge | Estimated frequency error bound in ppm |
| `ntp_root_delay_seconds` | Gauge | Root network delay to the reference clock |
| `ntp_root_dispersion_seconds` | Gauge | Root dispersion to the reference clock |
| `ntp_update_interval_seconds` | Gauge | Interval between the last two chrony clock updates |
| `ntp_source_info` | GaugeVec | Known chrony source and source mode |
| `ntp_source_state` | GaugeVec | One-hot current chrony source-selection state |
| `ntp_source_stratum` | GaugeVec | Stratum reported for each source |
| `ntp_source_poll_interval_seconds` | GaugeVec | Poll interval for each source |
| `ntp_source_reachability` | GaugeVec | Chrony 8-bit reachability register as an integer |
| `ntp_source_last_rx_seconds` | GaugeVec | Seconds since the last sample from each source |
| `ntp_source_offset_seconds` | GaugeVec | Adjusted/original source offset |
| `ntp_source_error_seconds` | GaugeVec | Estimated source error bound |
| `ntp_sources` | GaugeVec | Chrony source activity counts by state |

## probe

| Metric | Type | Description |
|---|---|---|
| `probe_ping_success` | GaugeVec | Whether the most recent configured ping succeeded |
| `probe_ping_rtt_seconds` | GaugeVec | RTT of the most recent successful configured ping |
| `probe_traceroute_success` | GaugeVec | Whether the most recent traceroute completed with parseable output |
| `probe_traceroute_reached` | GaugeVec | Whether the destination appeared in the most recent traceroute |
| `probe_traceroute_hops` | GaugeVec | Number of hop positions in the most recent traceroute |
| `probe_traceroute_hop_rtt_seconds` | GaugeVec | RTT keyed only by stable target + hop position |
| `probe_traceroute_hop_info` | GaugeVec | Address identity observed at a hop; intentionally churns when the route changes |
| `probe_last_refresh_timestamp_seconds` | GaugeVec | Unix timestamp of the last completed active probe |

Traceroutes never run on the scrape path. A scrape starts a background refresh when the cache is stale and immediately serves the previous completed snapshot. Keeping the address out of the RTT metric avoids replacing every latency series on a path change; only the companion `_info{address=...}` identity series churns.

## tailscale

| Metric | Type | Description |
|---|---|---|
| `tailscale_backend_state_info` | GaugeVec | Current tailscaled backend state |
| `tailscale_self_info` | GaugeVec | Local Tailscale hostname, DNS name, home relay, and preferred Tailscale IP |
| `tailscale_public_endpoint_info` | GaugeVec | Public v4/v6 address reported by Tailscale netcheck |
| `tailscale_public_endpoint_port` | GaugeVec | Public NAT-mapped port by address family |
| `tailscale_preferred_derp` | GaugeVec | Preferred DERP region |
| `tailscale_derp_latency_seconds` | GaugeVec | Tailscale netcheck DERP latency by region and address family |
| `tailscale_peer_info` | GaugeVec | Tailnet peer identity, OS, relay, and preferred Tailscale IP |
| `tailscale_peer_online` | GaugeVec | Peer online state from the network map |
| `tailscale_peer_active` | GaugeVec | Whether the peer currently has active traffic |
| `tailscale_peer_path_state` | GaugeVec | One-hot direct/peer-relay/DERP/offline/unknown path state |
| `tailscale_peer_endpoint_info` | GaugeVec | Current direct public peer address when known |
| `tailscale_peer_endpoint_port` | GaugeVec | Current direct public peer port when known |
| `tailscale_peer_ping_success` | GaugeVec | Most recent per-peer TSMP/ICMP probe success |
| `tailscale_peer_ping_rtt_seconds` | GaugeVec | Most recent successful TSMP/ICMP peer RTT |
| `tailscale_peer_external_traceroute_success` | GaugeVec | Whether the underlay traceroute to a direct peer endpoint completed |
| `tailscale_peer_external_traceroute_reached` | GaugeVec | Whether the underlay traceroute reached the direct peer endpoint |
| `tailscale_peer_external_traceroute_hops` | GaugeVec | Number of positions in the underlay traceroute |
| `tailscale_peer_external_traceroute_hop_rtt_seconds` | GaugeVec | Underlay RTT keyed by peer + stable hop position |
| `tailscale_peer_external_traceroute_hop_info` | GaugeVec | Underlay address observed at each hop position |
| `tailscale_last_refresh_timestamp_seconds` | Gauge | Unix timestamp of the last completed Tailscale refresh |

Tailscale status/netcheck and active probes refresh in the background. Public endpoints come from `tailscale netcheck --format=json`; peer direct endpoints come from `tailscale status --json`. External traceroute targets the peer's current public `CurAddr` address rather than its Tailscale overlay address.

## plugins

| Metric | Type | Description |
|---|---|---|
| `plugin_snapshot_age_seconds` | GaugeVec | Age of the most recently accepted snapshot for each plugin |
| `plugin_snapshot_valid` | GaugeVec | Whether the cached plugin snapshot remains inside its declared TTL |

Plugin-provided metric names are dynamic and therefore are not enumerated in this static catalog. Each accepted family is namespaced as `<plugin>_<metric>` at exposition time.

## timex

| Metric | Type | Description |
|---|---|---|
| `timex_offset_seconds` | GaugeVec | Time offset between local system and reference clock |
| `timex_frequency_adjustment_ratio` | GaugeVec | Local clock frequency adjustment ratio |
| `timex_maxerror_seconds` | GaugeVec | Maximum clock error in seconds |
| `timex_estimated_error_seconds` | GaugeVec | Estimated clock error in seconds |
| `timex_status` | GaugeVec | Raw kernel timex status bits |
| `timex_loop_time_constant` | GaugeVec | Phase-locked loop time constant |
| `timex_tick_seconds` | GaugeVec | Seconds between clock ticks |
| `timex_pps_frequency_hertz` | GaugeVec | Pulse-per-second frequency |
| `timex_pps_jitter_seconds` | GaugeVec | Pulse-per-second jitter |
| `timex_pps_shift_seconds` | GaugeVec | Pulse-per-second interval duration |
| `timex_pps_stability_hertz` | GaugeVec | Pulse-per-second stability |
| `timex_pps_jitter_total` | CounterVec | PPS jitter-limit exceeded events |
| `timex_pps_calibration_total` | CounterVec | PPS calibration intervals |
| `timex_pps_error_total` | CounterVec | PPS calibration errors |
| `timex_pps_stability_exceeded_total` | CounterVec | PPS stability-limit exceeded events |
| `timex_tai_offset_seconds` | GaugeVec | International Atomic Time (TAI) offset |
| `timex_sync_status` | GaugeVec | Whether the kernel clock is synchronized to a reliable source |

## time

| Metric | Type | Description |
|---|---|---|
| `time_seconds` | Gauge | System time in seconds since the Unix epoch |
| `time_clocksource_available_info` | GaugeVec | Available Linux kernel clocksources by clocksource device |
| `time_clocksource_current_info` | GaugeVec | Current Linux kernel clocksource by clocksource device |

## systemd

| Metric | Type | Description |
|---|---|---|
| `systemd_unit_state` | GaugeVec | One-hot active state for each matched loaded systemd unit; `type` is the service or mount Type when available |
| `systemd_units` | GaugeVec | Count of matched loaded systemd units by active state |
| `systemd_system_running` | Gauge | Whether systemd reports the system state as `running` |
| `systemd_version` | GaugeVec | Detected systemd version; sample value is the parsed numeric version |
| `systemd_virtualization_info` | GaugeVec | systemd-detected virtualization technology (`none` on bare metal) |
| `systemd_service_restart_total` | CounterVec | Cumulative service automatic-restart triggers reported by systemd |
| `systemd_unit_start_time_seconds` | GaugeVec | Service active-enter timestamp since the Unix epoch (when `systemd_detailed_metrics = true`) |
| `systemd_unit_tasks_current` | GaugeVec | Current service task count when known (when `systemd_detailed_metrics = true`) |
| `systemd_unit_tasks_max` | GaugeVec | Configured service task limit when finite/known (when `systemd_detailed_metrics = true`) |
| `systemd_timer_last_trigger_seconds` | GaugeVec | Last timer trigger timestamp since the Unix epoch |
| `systemd_socket_accepted_connections_total` | CounterVec | Cumulative accepted socket connections |
| `systemd_socket_current_connections` | GaugeVec | Current socket connections |
| `systemd_socket_refused_connections_total` | CounterVec | Cumulative refused socket connections |

## sccache

| Metric | Type | Description |
|---|---|---|
| `sccache_info` | GaugeVec | sccache version information |
| `sccache_requests_total` | CounterVec | Cumulative sccache request counters by result |
| `sccache_cache_requests_total` | CounterVec | Cumulative cache hit/miss/error counters by language |
| `sccache_cache_requests_advanced_total` | CounterVec | Cumulative cache hit/miss/error counters by compiler/language key |
| `sccache_cache_events_total` | CounterVec | Cumulative cache timeout/read/write/non-cacheable/recache events |
| `sccache_compilations_total` | CounterVec | Cumulative performed and failed compilation counters |
| `sccache_duration_seconds_total` | CounterVec | Cumulative cache read/write and compiler execution time |
| `sccache_not_cached_total` | CounterVec | Cumulative non-cacheable compilation reasons reported by sccache |
| `sccache_not_cached_crate_types_total` | CounterVec | Rust crate types behind `crate-type` non-cacheable results |
| `sccache_dist_compiles_total` | CounterVec | Cumulative successful distributed compilations by worker |
| `sccache_dist_events_total` | CounterVec | Cumulative distributed-compilation events |
| `sccache_cache_level_operations_total` | CounterVec | Cumulative multi-level cache operations by cache level |
| `sccache_cache_level_duration_seconds_total` | CounterVec | Cumulative multi-level cache operation time by cache level |
| `sccache_cache_size_bytes` | GaugeVec | Current/max cache size when reported by the backend |
| `sccache_preprocessor_cache_mode` | Gauge | Whether preprocessor-cache mode is enabled |
| `sccache_basedirs` | Gauge | Number of configured basedirs (paths are intentionally not exported) |
| `sccache_cache_levels` | Gauge | Number of configured multi-level cache levels |
| `sccache_dist_status` | GaugeVec | Optional instantaneous distributed scheduler/client status |

## procfs

| Metric | Type | Description |
|---|---|---|
| `uptime_seconds` | Gauge | System uptime in seconds |
| `uptime_idle_seconds` | Gauge | Sum of idle time across all CPUs in seconds |
| `load_average` | GaugeVec | System load averages |
| `load_processes` | GaugeVec | Runnable and total scheduling entities from /proc/loadavg |
| `cpu_seconds_total` | CounterVec | CPU time spent in seconds |
| `cpu_guest_seconds_total` | CounterVec | Guest CPU time in seconds, already included in the primary user and nice CPU counters |
| `cpu_iowait_seconds` | GaugeVec | Raw CPU I/O wait time in seconds; the Linux kernel may decrease this value |
| `cpu_context_switches_total` | IntCounterVec | Number of context switches since boot |
| `cpu_boot_time_seconds` | Gauge | Boot time, in seconds since the epoch |
| `processes_forked_total` | IntCounterVec | Number of forks since boot |
| `processes_running` | Gauge | Number of processes currently runnable |
| `processes_blocked` | Gauge | Number of processes blocked waiting for I/O |
| `meminfo` | GaugeVec | Raw values from /proc/meminfo (bytes unless otherwise noted) |
| `vmstat` | GaugeVec | Raw values from /proc/vmstat |
| `diskstats` | GaugeVec | Raw disk statistics from /proc/diskstats |
| `netdev` | GaugeVec | Raw network device stats from /proc/net/dev |
| `tcp_sockets` | GaugeVec | TCP socket counts by state from /proc/net/tcp |
| `udp_sockets` | GaugeVec | UDP socket counts by state from /proc/net/udp |
| `udp_queues` | GaugeVec | Queued UDP datagram bytes by transmit/receive queue and IP family |
| `arp_entries` | GaugeVec | ARP table entries by device from /proc/net/arp |
| `snmp` | GaugeVec | SNMP counters from /proc/net/snmp |
| `netstat` | GaugeVec | Extended netstat counters from /proc/net/netstat |

CPU labels preserve the kernel's actual CPU numbers, including sparse IDs after hotplug. Values are raw /proc/stat times in seconds. Guest execution is already included in user/nice, so guest and guest_nice appear only in the separate `cpu_guest_seconds_total` family and are not double-counted when summing primary CPU modes. Total accounted time also includes I/O wait, reported separately. `cpu_iowait_seconds` is a separate gauge because Linux explicitly permits iowait to decrease; do not apply counter-reset-aware rate calculations to it. CPU/context-switch/fork counters preserve absolute kernel values and source resets; missing or failed stat snapshots omit counter samples.

## cpufreq

| Metric | Type | Description |
|---|---|---|
| `cpu_frequency_hz` | GaugeVec | Current CPU frequency per core |

## conntrack

| Metric | Type | Description |
|---|---|---|
| `conntrack` | GaugeVec | Per-CPU conntrack counters via netlink |

## edac

| Metric | Type | Description |
|---|---|---|
| `edac_mc_info` | GaugeVec | Memory controller information |
| `edac_mc_correctable_errors_total` | IntCounterVec | Total correctable memory errors on this controller |
| `edac_mc_uncorrectable_errors_total` | IntCounterVec | Total uncorrectable memory errors on this controller |
| `edac_mc_correctable_errors_noinfo_total` | IntCounterVec | Correctable errors without DIMM slot info |
| `edac_mc_uncorrectable_errors_noinfo_total` | IntCounterVec | Uncorrectable errors without DIMM slot info |
| `edac_mc_size_mb` | GaugeVec | Total memory managed by this controller in MB |
| `edac_mc_seconds_since_reset` | GaugeVec | Seconds since error counters were reset |
| `edac_dimm_correctable_errors_total` | IntCounterVec | Correctable errors on this DIMM |
| `edac_dimm_uncorrectable_errors_total` | IntCounterVec | Uncorrectable errors on this DIMM |
| `edac_dimm_size_mb` | GaugeVec | DIMM size in MB |

## filesystems

| Metric | Type | Description |
|---|---|---|
| `filesystem_size_bytes` | GaugeVec | Total filesystem size in bytes |
| `filesystem_free_bytes` | GaugeVec | Free filesystem space in bytes |
| `filesystem_avail_bytes` | GaugeVec | Available filesystem space in bytes |
| `filesystem_used_bytes` | GaugeVec | Used filesystem space in bytes |
| `filesystem_files` | GaugeVec | Total inode count |
| `filesystem_files_free` | GaugeVec | Free inode count |
| `filesystem_files_used` | GaugeVec | Used inode count |
| `filesystem_stat_success` | GaugeVec | Whether filesystem statistics were collected |
| `filesystem_stat_timestamp_seconds` | GaugeVec | Unix timestamp of the filesystem statistics sample |

## hwmon

| Metric | Type | Description |
|---|---|---|
| `hwmon_temperature_celsius` | GaugeVec | Hardware monitor temperature sensor reading in Celsius |
| `hwmon_fan_rpm` | GaugeVec | Hardware monitor fan speed in RPM |
| `hwmon_voltage_volts` | GaugeVec | Hardware monitor voltage reading in Volts |
| `hwmon_power_watts` | GaugeVec | Hardware monitor power reading in Watts |
| `hwmon_current_amps` | GaugeVec | Hardware monitor current reading in Amps |
| `hwmon_frequency_hertz` | GaugeVec | Hardware monitor frequency sensor reading in Hertz |
| `hwmon_temperature_threshold_celsius` | GaugeVec | Hardware monitor temperature threshold in Celsius |
| `hwmon_alarm` | GaugeVec | Hardware monitor alarm state (1 = asserted) |

The hwmon chip label identifies the driver name; chip_id is the canonical sysfs path (including its kernel-assigned hwmon index). The sensor label is the kernel-provided human-readable label when available; sensor_id is the exact ABI channel, such as temp1 or in0. These identities prevent duplicate driver and channel labels from overwriting one another.

## ipmi

| Metric | Type | Description |
|---|---|---|
| `ipmi_sensor_reading` | GaugeVec | IPMI analog sensor reading in the unit indicated by its label |

## mdraid

| Metric | Type | Description |
|---|---|---|
| `mdraid_array_state` | GaugeVec | MD RAID array state (1 for current state label) |
| `mdraid_array_disks` | GaugeVec | MD RAID array disk counts by role |
| `mdraid_array_degraded` | GaugeVec | MD RAID array degraded state (1 if degraded) |
| `mdraid_array_sync_state` | GaugeVec | MD RAID current synchronization action and phase |
| `mdraid_array_sync_progress` | GaugeVec | MD RAID array sync action progress (0-1) |

Array state and geometry are read from the kernel's /sys/block device md directories. Disk roles are `configured`, `previous_configured` (during a geometry-changing reshape) and `degraded` (missing devices, where the kernel exposes that attribute). Unknown degradation is omitted, not reported as healthy. Sync state identifies the current action and phase (none, delayed, running, unknown); progress is emitted only for a valid sector fraction under an unchanged action.

## netdev_sysfs

| Metric | Type | Description |
|---|---|---|
| `netdev_operstate` | GaugeVec | Network interface operational state (1 for current state) |
| `netdev_carrier` | GaugeVec | Network interface carrier status (1 = link detected) |
| `netdev_carrier_changes` | GaugeVec | Network interface carrier change count |
| `netdev_dormant` | GaugeVec | Network interface dormant flag (1 = dormant) |
| `netdev_speed_mbps` | GaugeVec | Network interface speed in Mbps |
| `netdev_duplex` | GaugeVec | Network interface duplex (1 for current duplex) |
| `netdev_autoneg` | GaugeVec | Network interface autonegotiation (1 for current state) |

## numa

| Metric | Type | Description |
|---|---|---|
| `numa_node_count` | Gauge | Number of NUMA nodes |
| `numa_node_memory_bytes` | GaugeVec | NUMA node memory information in bytes |
| `numa_node_hugepages` | GaugeVec | NUMA node huge page counts |
| `numa_node_stat_pages` | GaugeVec | NUMA node hit/miss statistics in pages |

## nvme

| Metric | Type | Description |
|---|---|---|
| `nvme_info` | GaugeVec | NVMe device information |
| `nvme_state` | GaugeVec | NVMe device state (1 = active for given state) |

## power_supply

| Metric | Type | Description |
|---|---|---|
| `power_supply_info` | GaugeVec | Power supply information |
| `power_supply_online` | GaugeVec | Power supply online status (1 = online, 0 = offline) |
| `power_supply_status` | GaugeVec | Battery status (1 = active for given state) |
| `power_supply_capacity_percent` | GaugeVec | Battery capacity in percent |
| `power_supply_voltage_volts` | GaugeVec | Power supply voltage in Volts |
| `power_supply_current_amps` | GaugeVec | Power supply current in Amps |
| `power_supply_power_watts` | GaugeVec | Power supply power in Watts |
| `power_supply_energy_wh` | GaugeVec | Battery energy in Watt-hours |
| `power_supply_charge_ah` | GaugeVec | Battery charge in Amp-hours |
| `power_supply_temperature_celsius` | GaugeVec | Power supply temperature in Celsius |
| `power_supply_cycle_count` | GaugeVec | Battery charge/discharge cycle count when reported by the kernel |
| `power_supply_charge_limit_percent` | GaugeVec | Configured battery charge ceiling when exposed by power_supply sysfs |

## pressure

| Metric | Type | Description |
|---|---|---|
| `pressure_cpu_waiting_seconds_total` | Counter | Total CPU PSI some-stall time in seconds |
| `pressure_io_waiting_seconds_total` | Counter | Total I/O PSI some-stall time in seconds |
| `pressure_io_stalled_seconds_total` | Counter | Total I/O PSI full-stall time in seconds |
| `pressure_memory_waiting_seconds_total` | Counter | Total memory PSI some-stall time in seconds |
| `pressure_memory_stalled_seconds_total` | Counter | Total memory PSI full-stall time in seconds |
| `pressure_stall_ratio` | GaugeVec | Fraction of wall time stalled over 10/60/300 second PSI windows |

## rapl

| Metric | Type | Description |
|---|---|---|
| `rapl_energy_joules` | GaugeVec | Current energy counter in Joules (wraps at max_energy_joules) |
| `rapl_max_energy_joules` | GaugeVec | Maximum energy counter range in Joules before wrap |

## zfs

| Metric | Type | Description |
|---|---|---|
| `zfs_arc_size_bytes` | GaugeVec | ZFS ARC current/target/min/max/compressed/uncompressed/L2 sizes |
| `zfs_arc_memory_available_bytes` | Gauge | Memory available to the ARC according to OpenZFS (can be negative) |
| `zfs_arc_accesses_total` | CounterVec | Cumulative ARC/L2ARC hit/miss access counters |
| `zfs_arc_hit_ratio` | GaugeVec | ARC or L2ARC hit ratio since boot |
| `zfs_pool_info` | GaugeVec | ZFS pool identity and health state. |
| `zfs_pool_size_bytes` | GaugeVec | ZFS pool size values in bytes. |
| `zfs_pool_fragmentation_ratio` | GaugeVec | ZFS pool fragmentation ratio from 0 to 1. |
| `zfs_pool_capacity_ratio` | GaugeVec | ZFS pool allocated capacity ratio from 0 to 1. |
| `zfs_pool_iops` | GaugeVec | ZFS pool average operations per second reported by zpool iostat. |
| `zfs_pool_bandwidth_bytes_per_second` | GaugeVec | ZFS pool average bandwidth reported by zpool iostat. |
| `zfs_pool_errors` | GaugeVec | Current ZFS pool read/write/checksum error counters. |
| `zfs_vdev_errors` | GaugeVec | Current ZFS vdev read/write/checksum error counters, keyed by stable vdev GUID. |

## softnet

| Metric | Type | Description |
|---|---|---|
| `softnet` | GaugeVec | Per-CPU counters from /proc/net/softnet_stat |

## thermal

| Metric | Type | Description |
|---|---|---|
| `thermal_zone_temperature_celsius` | GaugeVec | Current temperature of the thermal zone in Celsius |
| `thermal_zone_trip_point_celsius` | GaugeVec | Trip point temperature threshold in Celsius |
| `thermal_cooling_device_cur_state` | GaugeVec | Current cooling state of the device |
| `thermal_cooling_device_max_state` | GaugeVec | Maximum cooling state of the device |
| `thermal_zone_count` | Gauge | Number of thermal zones |
| `thermal_cooling_device_count` | Gauge | Number of cooling devices |

## amdgpu

| Metric | Type | Description |
|---|---|---|
| `amdgpu_busy_ratio` | GaugeVec | AMDGPU-reported graphics-engine busy ratio from 0 to 1. |
| `amdgpu_memory_bytes` | GaugeVec | AMDGPU memory allocation state in bytes. |
| `amdgpu_performance_level_info` | GaugeVec | Current AMDGPU forced performance level. |
| `amdgpu_dpm_clock_hz` | GaugeVec | Current active AMDGPU DPM clock in hertz. |

## laptop

| Metric | Type | Description |
|---|---|---|
| `laptop_lid_closed` | GaugeVec | Laptop lid state (1 = closed, 0 = open). |
| `laptop_external_display_connected` | Gauge | Whether at least one external DRM display connector is connected. |
| `laptop_charge_limit_enabled` | GaugeVec | Whether a battery charge-limit backend is enabled. |

## lifecycle

| Metric | Type | Description |
|---|---|---|
| `host_boot_id_info` | GaugeVec | Current Linux boot ID. |
| `rs_linux_exporter_build_info` | GaugeVec | rs-linux-exporter build information. |
| `host_package_database_timestamp_seconds` | IntGaugeVec | Modification timestamp of the host package database. |

## wireless

| Metric | Type | Description |
|---|---|---|
| `wireless_link_quality` | GaugeVec | Kernel wireless link quality value from /proc/net/wireless. |
| `wireless_signal_dbm` | GaugeVec | Wireless signal level in dBm. |
| `wireless_noise_dbm` | GaugeVec | Wireless noise level in dBm when reported by the driver. |
| `wireless_discarded_packets` | GaugeVec | Kernel cumulative wireless discarded-packet counters. |
| `wireless_missed_beacons` | GaugeVec | Kernel cumulative missed wireless beacon count. |

## Metric schema and Grafana tooling

`METRICS.md` now includes enough structured content for tooling to parse. Use:

```bash
cargo run --locked -p rs-linux-exporter-metrics-tool -- schema --with-runtime-fields --output METRICS.schema.json --pretty
```

The command writes a machine-readable `METRICS.schema.json` using current `/proc` field discovery for raw metric families (`vmstat`, `snmp`, `netstat`, `meminfo`, etc.).

Grafana panel generation:

```bash
cargo run --locked -p rs-linux-exporter-metrics-tool -- grafana --section procfs --datasource DS_PROMETHEUS --instance-var instance
```

The generator now applies common operational defaults:

- Native counter families and explicitly annotated cumulative fields in mixed raw families are converted with `rate(...[5m])` by default. Unknown fields and gauges remain raw; names alone never determine rate semantics.
- Field annotations in the catalog below define count, byte, KiB and 512-byte-sector counters. Byte-oriented rates are converted to bits/sec using their actual units. Raw RAPL energy registers and nonmonotonic values are not treated as counters.
- Use `--disable-auto-rate` to turn this off.
- Use `--rate-window` to change the default rate interval (for example `--rate-window 1m`).
- If you want to use a literal datasource UID/name (`VictoriaMetrics`), pass `--datasource-literal`.
- If you use Grafana datasource variables, keep passing `--datasource DS_...` and set the datasource variable in Grafana.

Use --help for the command reference.

Generate an importable dashboard JSON:

Most used:

```bash
cargo run --locked -p rs-linux-exporter-metrics-tool -- grafana --all --dashboard --datasource VictoriaMetrics --datasource-literal --instance-var instance --output dashboard.json --pretty
```

Alternative (datasource variable mode):

```bash
cargo run --locked -p rs-linux-exporter-metrics-tool -- grafana --all --dashboard --datasource DS_PROMETHEUS --instance-var instance --output dashboard.json --pretty
```

## Metric labels and field catalogs

### amdgpu_busy_ratio labels: `card`

### amdgpu_memory_bytes labels: `card`, `kind`

### amdgpu_performance_level_info labels: `card`, `level`

### amdgpu_dpm_clock_hz labels: `card`, `domain`

### hwmon_frequency_hertz labels: `chip`, `chip_id`, `sensor`, `sensor_id`

### hwmon_temperature_threshold_celsius labels: `chip`, `chip_id`, `sensor`, `sensor_id`, `threshold`

### hwmon_alarm labels: `chip`, `chip_id`, `sensor`, `sensor_id`, `kind`

### laptop_lid_closed labels: `lid`

### laptop_charge_limit_enabled labels: `backend`

### host_boot_id_info labels: `boot_id`

### rs_linux_exporter_build_info labels: `version`

### host_package_database_timestamp_seconds labels: `backend`

### power_supply_cycle_count labels: `name`

### power_supply_charge_limit_percent labels: `name`

### wireless_link_quality labels: `interface`

### wireless_signal_dbm labels: `interface`

### wireless_noise_dbm labels: `interface`

### wireless_discarded_packets labels: `interface`, `reason`

### wireless_missed_beacons labels: `interface`

### zfs_pool_info labels: `pool`, `health`

### zfs_pool_size_bytes labels: `pool`, `kind`

### zfs_pool_fragmentation_ratio labels: `pool`

### zfs_pool_capacity_ratio labels: `pool`

### zfs_pool_iops labels: `pool`, `direction`

### zfs_pool_bandwidth_bytes_per_second labels: `pool`, `direction`

### zfs_pool_errors labels: `pool`, `kind`

### zfs_vdev_errors labels: `pool`, `vdev`, `kind`

### conntrack labels: `cpu`, `field`

### load_average labels: `interval`

### load_processes labels: `kind`

### cpu_seconds_total labels: `cpu`, `mode`

### cpu_guest_seconds_total labels: `cpu`, `mode`

### cpu_iowait_seconds labels: `cpu`

### meminfo labels: `field`

### vmstat labels: `field`

### diskstats labels: `device`, `field`

### netdev labels: `interface`, `field`

### snmp labels: `field`

### netstat labels: `field`

### softnet labels: `cpu`, `field`

### smart_device_info labels: `device`, `device_type`, `model`, `serial`, `protocol`

### smart_status_passed labels: `device`, `device_type`

### smart_temperature_celsius labels: `device`, `device_type`

### smart_power_on_hours labels: `device`, `device_type`

### smart_power_cycles_total labels: `device`, `device_type`

### smart_percentage_used labels: `device`, `device_type`

### smart_available_spare_ratio labels: `device`, `device_type`

### smart_unsafe_shutdowns_total labels: `device`, `device_type`

### smart_media_errors_total labels: `device`, `device_type`

### smart_attribute_raw labels: `device`, `device_type`, `id`, `name`

### smart_attribute_value labels: `device`, `device_type`, `id`, `name`

### smart_attribute_worst labels: `device`, `device_type`, `id`, `name`

### smart_attribute_threshold labels: `device`, `device_type`, `id`, `name`

### smart_attribute_failed labels: `device`, `device_type`, `id`, `name`

### journal_events_total labels: `priority`, `transport`

### journal_critical_events_total labels: `kind`

### journal_last_critical_event_timestamp_seconds labels: `kind`

### journal_remote_syslog_events_total labels: `sender`, `priority`

### journal_remote_syslog_last_event_timestamp_seconds labels: `sender`

### journal_remote_syslog_untracked_events_total labels: `reason`, `priority`

### ntp_tracking_info labels: `reference`, `leap_status`

### ntp_source_info labels: `source`, `mode`

### ntp_source_state labels: `source`, `state`

### ntp_source_stratum labels: `source`

### ntp_source_poll_interval_seconds labels: `source`

### ntp_source_reachability labels: `source`

### ntp_source_last_rx_seconds labels: `source`

### ntp_source_offset_seconds labels: `source`, `kind`

### ntp_source_error_seconds labels: `source`

### ntp_sources labels: `state`

### probe_ping_success labels: `target`

### probe_ping_rtt_seconds labels: `target`

### probe_traceroute_success labels: `target`

### probe_traceroute_reached labels: `target`

### probe_traceroute_hops labels: `target`

### probe_traceroute_hop_rtt_seconds labels: `target`, `hop`

### probe_traceroute_hop_info labels: `target`, `hop`, `address`

### probe_last_refresh_timestamp_seconds labels: `target`

### tailscale_backend_state_info labels: `state`

### tailscale_self_info labels: `hostname`, `dns_name`, `relay`, `tailscale_ip`

### tailscale_public_endpoint_info labels: `family`, `address`

### tailscale_public_endpoint_port labels: `family`

### tailscale_preferred_derp labels: `region`

### tailscale_derp_latency_seconds labels: `region`, `family`

### tailscale_peer_info labels: `peer`, `hostname`, `dns_name`, `os`, `relay`, `tailscale_ip`

### tailscale_peer_online labels: `peer`

### tailscale_peer_active labels: `peer`

### tailscale_peer_path_state labels: `peer`, `path`

### tailscale_peer_endpoint_info labels: `peer`, `address`

### tailscale_peer_endpoint_port labels: `peer`

### tailscale_peer_ping_success labels: `peer`, `type`

### tailscale_peer_ping_rtt_seconds labels: `peer`, `type`

### tailscale_peer_external_traceroute_success labels: `peer`

### tailscale_peer_external_traceroute_reached labels: `peer`

### tailscale_peer_external_traceroute_hops labels: `peer`

### tailscale_peer_external_traceroute_hop_rtt_seconds labels: `peer`, `hop`

### tailscale_peer_external_traceroute_hop_info labels: `peer`, `hop`, `address`

### plugin_snapshot_age_seconds labels: `plugin`

### plugin_snapshot_valid labels: `plugin`

### cgroup_cpu_seconds_total labels: `cgroup`, `kind`

### cgroup_cpu_periods_total labels: `cgroup`, `kind`

### cgroup_memory_bytes labels: `cgroup`, `kind`

### cgroup_memory_stat_bytes labels: `cgroup`, `field`

### cgroup_memory_events_total labels: `cgroup`, `event`

### cgroup_pids_current labels: `cgroup`

### cgroup_state labels: `cgroup`, `state`

### cgroup_io_bytes_total labels: `cgroup`, `device`, `operation`

### cgroup_io_operations_total labels: `cgroup`, `device`, `operation`

### cgroup_pressure_seconds_total labels: `cgroup`, `resource`, `scope`

### cgroup_pressure_stall_ratio labels: `cgroup`, `resource`, `scope`, `window`

`cgroup_cpu_seconds_total` label values (`kind`):

- `usage`
- `user`
- `system`
- `nice`
- `force_idle`
- `throttled`
- `burst`

`cgroup_cpu_periods_total` label values (`kind`):

- `periods`
- `throttled`
- `bursts`

`cgroup_memory_bytes` label values (`kind`):

- `current`
- `peak`
- `swap_current`
- `swap_peak`

`cgroup_io_bytes_total` label values (`operation`):

- `read`
- `write`
- `discard`

`cgroup_io_operations_total` label values (`operation`):

- `read`
- `write`
- `discard`

`cgroup_pressure_seconds_total` label values (`resource`):

- `cpu`
- `memory`
- `io`

`cgroup_pressure_seconds_total` label values (`scope`):

- `some`
- `full`

`cgroup_pressure_stall_ratio` label values (`window`):

- `10`
- `60`
- `300`

### schedstat_running_seconds_total labels: `cpu`

### schedstat_waiting_seconds_total labels: `cpu`

### schedstat_timeslices_total labels: `cpu`

### nfs_packets_total labels: `protocol`

### nfs_requests_total labels: `proto`, `method`

### nfs_client_v4_procedure_info labels: `slot`, `method`

### nfs_client_v4_procedures_total labels: `slot`

### nfsd_packets_total labels: `proto`

### nfsd_rpc_errors_total labels: `error`

### nfsd_requests_total labels: `proto`, `method`

### nfsd_v4_operations_total labels: `operation`

### watchdog_bootstatus labels: `name`

### watchdog_fw_version labels: `name`

### watchdog_nowayout labels: `name`

### watchdog_timeleft_seconds labels: `name`

### watchdog_timeout_seconds labels: `name`

### watchdog_pretimeout_seconds labels: `name`

### watchdog_access_cs0 labels: `name`

### watchdog_info labels: `name`, `options`, `identity`, `state`, `status`, `pretimeout_governor`

### uname_info labels: `sysname`, `release`, `version`, `machine`, `nodename`, `domainname`

### os_info labels: `build_id`, `id`, `id_like`, `image_id`, `image_version`, `name`, `pretty_name`, `variant`, `variant_id`, `version`, `version_codename`, `version_id`

### os_version_component labels: `id`, `id_like`, `name`, `component`

### dmi_info labels: `bios_date`, `bios_release`, `bios_vendor`, `bios_version`, `board_asset_tag`, `board_name`, `board_serial`, `board_vendor`, `board_version`, `chassis_asset_tag`, `chassis_serial`, `chassis_vendor`, `chassis_version`, `product_family`, `product_name`, `product_serial`, `product_sku`, `product_uuid`, `product_version`, `system_vendor`

### time_clocksource_available_info labels: `device`, `clocksource`

### time_clocksource_current_info labels: `device`, `clocksource`

### systemd_unit_state labels: `name`, `state`, `type`

### systemd_units labels: `state`

### systemd_version labels: `version`

### systemd_virtualization_info labels: `virtualization_type`

### systemd_service_restart_total labels: `name`

### systemd_unit_start_time_seconds labels: `name`

### systemd_unit_tasks_current labels: `name`

### systemd_unit_tasks_max labels: `name`

### systemd_timer_last_trigger_seconds labels: `name`

### systemd_socket_accepted_connections_total labels: `name`

### systemd_socket_current_connections labels: `name`

### systemd_socket_refused_connections_total labels: `name`

`systemd_unit_state` label values (`state`):

- `active`
- `activating`
- `deactivating`
- `inactive`
- `failed`

The exporter also exposes a future/unknown systemd active state as an additive one-hot state if systemd reports one. `systemd_units` likewise includes such states in its summary.

### sccache_info labels: `version`

### sccache_requests_total labels: `result`

### sccache_cache_requests_total labels: `result`, `language`

### sccache_cache_events_total labels: `event`

### sccache_compilations_total labels: `result`

### sccache_duration_seconds_total labels: `operation`

### sccache_cache_requests_advanced_total labels: `result`, `compiler_language`

### sccache_not_cached_total labels: `reason`

### sccache_not_cached_crate_types_total labels: `crate_type`

### sccache_dist_compiles_total labels: `server`

### sccache_dist_events_total labels: `event`

### sccache_cache_level_operations_total labels: `level`, `name`, `operation`

### sccache_cache_level_duration_seconds_total labels: `level`, `name`, `operation`

### sccache_cache_size_bytes labels: `kind`

### sccache_dist_status labels: `kind`

`sccache_requests_total` label values (`result`):

- `compile`
- `unsupported_compiler`
- `not_compile`
- `not_cacheable`
- `executed`

`sccache_cache_requests_total` label values (`result`):

- `error`
- `hit`
- `miss`

`sccache_cache_requests_advanced_total` label values (`result`):

- `error`
- `hit`
- `miss`

`sccache_cache_events_total` label values (`event`):

- `timeout`
- `read_error`
- `non_cacheable_compilation`
- `forced_recache`
- `write_error`
- `write`

`sccache_compilations_total` label values (`result`):

- `performed`
- `failed`

`sccache_duration_seconds_total` label values (`operation`):

- `cache_write`
- `cache_read_hit`
- `compile`

`sccache_dist_events_total` label values (`event`):

- `error`

`sccache_cache_level_operations_total` label values (`operation`):

- `hit`
- `miss`
- `write`
- `write_failure`
- `backfill_from`
- `backfill_to`

`sccache_cache_level_duration_seconds_total` label values (`operation`):

- `hit`
- `write`

`sccache_cache_size_bytes` label values (`kind`):

- `current`
- `max`

`sccache_dist_status` label values (`kind`):

- `enabled`
- `connected`
- `servers`
- `cpus`
- `in_progress`

### pressure_stall_ratio labels: `resource`, `scope`, `window`

### zfs_arc_size_bytes labels: `kind`

### zfs_arc_accesses_total labels: `kind`

### zfs_arc_hit_ratio labels: `cache`

### node_scrape_collector_duration_seconds labels: `collector`

### node_scrape_collector_success labels: `collector`

### background_collector_refresh_in_progress labels: `collector`

### background_collector_refresh_success labels: `collector`

### background_collector_refresh_timestamp_seconds labels: `collector`

### background_collector_last_success_timestamp_seconds labels: `collector`

### procfs (raw metric families)

`load_average` label values (`interval`):

- `1`
- `5`
- `15`

`load_processes` label values (`kind`):

- `running`
- `total`
- `latest_pid`

`cpu_seconds_total` label values (`mode`):

- `user`
- `nice`
- `system`
- `idle`
- `irq`
- `softirq`
- `steal`

`cpu_guest_seconds_total` label values (`mode`):

- `guest`
- `guest_nice`

The `cpu` label is dynamic: `total`, `cpu0`, `cpu1`, etc.

`meminfo` label values (`meminfo` metric `field`):

- `active`
- `active_anon`
- `active_file`
- `anon_hugepages`
- `anon_pages`
- `bounce`
- `buffers`
- `cached`
- `cma_free`
- `cma_total`
- `commit_limit`
- `committed_as`
- `direct_map_1G`
- `direct_map_2M`
- `direct_map_4M`
- `direct_map_4k`
- `dirty`
- `file_huge_pages`
- `file_pmd_mapped`
- `high_free`
- `high_total`
- `hugepages_free`
- `hugepages_rsvd`
- `hugepages_surp`
- `hugepages_total`
- `hugepagesize`
- `hugetlb`
- `inactive`
- `inactive_anon`
- `inactive_file`
- `k_reclaimable`
- `kernel_stack`
- `low_free`
- `low_total`
- `mapped`
- `mem_available`
- `mem_free`
- `mem_total`
- `mlocked`
- `mmap_copy`
- `nfs_unstable`
- `page_tables`
- `per_cpu`
- `quicklists`
- `s_reclaimable`
- `s_unreclaim`
- `shmem`
- `shmem_hugepages`
- `slab`
- `swap_cached`
- `swap_free`
- `swap_total`
- `unevictable`
- `vmalloc_chunk`
- `vmalloc_total`
- `vmalloc_used`
- `writeback`
- `writeback_tmp`
- `z_swap`
- `z_swapped`

`vmstat` label values (`vmstat` metric `field`):

- `nr_free_pages`
- `nr_free_pages_blocks`
- `nr_zone_inactive_anon`
- `nr_zone_active_anon`
- `nr_zone_inactive_file`
- `nr_zone_active_file`
- `nr_zone_unevictable`
- `nr_zone_write_pending`
- `nr_mlock`
- `nr_zspages`
- `nr_free_cma`
- `nr_unaccepted`
- `numa_hit` (counter)
- `numa_miss` (counter)
- `numa_foreign` (counter)
- `numa_interleave` (counter)
- `numa_local` (counter)
- `numa_other` (counter)
- `nr_inactive_anon`
- `nr_active_anon`
- `nr_inactive_file`
- `nr_active_file`
- `nr_unevictable`
- `nr_slab_reclaimable`
- `nr_slab_unreclaimable`
- `nr_isolated_anon`
- `nr_isolated_file`
- `workingset_nodes`
- `workingset_refault_anon` (counter)
- `workingset_refault_file` (counter)
- `workingset_activate_anon` (counter)
- `workingset_activate_file` (counter)
- `workingset_restore_anon` (counter)
- `workingset_restore_file` (counter)
- `workingset_nodereclaim` (counter)
- `nr_anon_pages`
- `nr_mapped`
- `nr_file_pages`
- `nr_dirty`
- `nr_writeback`
- `nr_shmem`
- `nr_shmem_hugepages`
- `nr_shmem_pmdmapped`
- `nr_file_hugepages`
- `nr_file_pmdmapped`
- `nr_anon_transparent_hugepages`
- `nr_vmscan_write` (counter)
- `nr_vmscan_immediate_reclaim` (counter)
- `nr_dirtied` (counter)
- `nr_written` (counter)
- `nr_throttled_written` (counter)
- `nr_kernel_misc_reclaimable`
- `nr_foll_pin_acquired` (counter)
- `nr_foll_pin_released` (counter)
- `nr_kernel_stack`
- `nr_page_table_pages`
- `nr_sec_page_table_pages`
- `nr_iommu_pages`
- `nr_swapcached`
- `pgpromote_success` (counter)
- `pgpromote_candidate` (counter)
- `pgdemote_kswapd` (counter)
- `pgdemote_direct` (counter)
- `pgdemote_khugepaged` (counter)
- `pgdemote_proactive` (counter)
- `nr_hugetlb`
- `nr_balloon_pages`
- `nr_dirty_threshold`
- `nr_dirty_background_threshold`
- `nr_memmap_pages`
- `nr_memmap_boot_pages`
- `pgpgin` (KiB counter)
- `pgpgout` (KiB counter)
- `pswpin` (counter)
- `pswpout` (counter)
- `pgalloc_dma` (counter)
- `pgalloc_dma32` (counter)
- `pgalloc_normal` (counter)
- `pgalloc_movable` (counter)
- `pgalloc_device` (counter)
- `allocstall_dma` (counter)
- `allocstall_dma32` (counter)
- `allocstall_normal` (counter)
- `allocstall_movable` (counter)
- `allocstall_device` (counter)
- `pgskip_dma` (counter)
- `pgskip_dma32` (counter)
- `pgskip_normal` (counter)
- `pgskip_movable` (counter)
- `pgskip_device` (counter)
- `pgfree` (counter)
- `pgactivate` (counter)
- `pgdeactivate` (counter)
- `pglazyfree` (counter)
- `pgfault` (counter)
- `pgmajfault` (counter)
- `pglazyfreed` (counter)
- `pgrefill` (counter)
- `pgreuse` (counter)
- `pgsteal_kswapd` (counter)
- `pgsteal_direct` (counter)
- `pgsteal_khugepaged` (counter)
- `pgsteal_proactive` (counter)
- `pgscan_kswapd` (counter)
- `pgscan_direct` (counter)
- `pgscan_khugepaged` (counter)
- `pgscan_proactive` (counter)
- `pgscan_direct_throttle` (counter)
- `pgscan_anon` (counter)
- `pgscan_file` (counter)
- `pgsteal_anon` (counter)
- `pgsteal_file` (counter)
- `zone_reclaim_success` (counter)
- `zone_reclaim_failed` (counter)
- `pginodesteal` (counter)
- `slabs_scanned` (counter)
- `kswapd_inodesteal` (counter)
- `kswapd_low_wmark_hit_quickly` (counter)
- `kswapd_high_wmark_hit_quickly` (counter)
- `pageoutrun` (counter)
- `pgrotated` (counter)
- `drop_pagecache` (counter)
- `drop_slab` (counter)
- `oom_kill` (counter)
- `numa_pte_updates` (counter)
- `numa_huge_pte_updates` (counter)
- `numa_hint_faults` (counter)
- `numa_hint_faults_local` (counter)
- `numa_pages_migrated` (counter)
- `pgmigrate_success` (counter)
- `pgmigrate_fail` (counter)
- `thp_migration_success` (counter)
- `thp_migration_fail` (counter)
- `thp_migration_split` (counter)
- `compact_migrate_scanned` (counter)
- `compact_free_scanned` (counter)
- `compact_isolated` (counter)
- `compact_stall` (counter)
- `compact_fail` (counter)
- `compact_success` (counter)
- `compact_daemon_wake` (counter)
- `compact_daemon_migrate_scanned` (counter)
- `compact_daemon_free_scanned` (counter)
- `htlb_buddy_alloc_success` (counter)
- `htlb_buddy_alloc_fail` (counter)
- `unevictable_pgs_culled` (counter)
- `unevictable_pgs_scanned` (counter)
- `unevictable_pgs_rescued` (counter)
- `unevictable_pgs_mlocked` (counter)
- `unevictable_pgs_munlocked` (counter)
- `unevictable_pgs_cleared` (counter)
- `unevictable_pgs_stranded` (counter)
- `thp_fault_alloc` (counter)
- `thp_fault_fallback` (counter)
- `thp_fault_fallback_charge` (counter)
- `thp_collapse_alloc` (counter)
- `thp_collapse_alloc_failed` (counter)
- `thp_file_alloc` (counter)
- `thp_file_fallback` (counter)
- `thp_file_fallback_charge` (counter)
- `thp_file_mapped` (counter)
- `thp_split_page` (counter)
- `thp_split_page_failed` (counter)
- `thp_deferred_split_page` (counter)
- `thp_underused_split_page` (counter)
- `thp_split_pmd` (counter)
- `thp_scan_exceed_none_pte` (counter)
- `thp_scan_exceed_swap_pte` (counter)
- `thp_scan_exceed_share_pte` (counter)
- `thp_split_pud` (counter)
- `thp_zero_page_alloc` (counter)
- `thp_zero_page_alloc_failed` (counter)
- `thp_swpout` (counter)
- `thp_swpout_fallback` (counter)
- `balloon_inflate` (counter)
- `balloon_deflate` (counter)
- `balloon_migrate` (counter)
- `swap_ra` (counter)
- `swap_ra_hit` (counter)
- `swpin_zero` (counter)
- `swpout_zero` (counter)
- `ksm_swpin_copy` (counter)
- `cow_ksm` (counter)
- `zswpin` (counter)
- `zswpout` (counter)
- `zswpwb` (counter)
- `direct_map_level2_splits` (counter)
- `direct_map_level3_splits` (counter)
- `direct_map_level2_collapses` (counter)
- `direct_map_level3_collapses` (counter)
- `nr_unstable`

`diskstats` field values include:

- `reads` (counter)
- `reads_merged` (counter)
- `sectors_read` (512-byte sector counter)
- `time_reading_ms` (counter)
- `writes` (counter)
- `writes_merged` (counter)
- `sectors_written` (512-byte sector counter)
- `time_writing_ms` (counter)
- `in_progress`
- `time_in_progress_ms` (counter)
- `weighted_time_in_progress_ms` (counter)
- `discards` (counter)
- `discards_merged` (counter)
- `sectors_discarded` (512-byte sector counter)
- `time_discarding_ms` (counter)
- `flushes` (counter)
- `time_flushing_ms` (counter)

`netdev` field values include:

- `recv_bytes` (byte counter)
- `recv_packets` (counter)
- `recv_errs` (counter)
- `recv_drop` (counter)
- `recv_fifo` (counter)
- `recv_frame` (counter)
- `recv_compressed` (counter)
- `recv_multicast` (counter)
- `sent_bytes` (byte counter)
- `sent_packets` (counter)
- `sent_errs` (counter)
- `sent_drop` (counter)
- `sent_fifo` (counter)
- `sent_colls` (counter)
- `sent_carrier` (counter)
- `sent_compressed` (counter)

### tcp_sockets labels: `state`

`state` values:

- `established`
- `syn_sent`
- `syn_recv`
- `fin_wait_1`
- `fin_wait_2`
- `time_wait`
- `close`
- `close_wait`
- `last_ack`
- `listen`
- `closing`
- `new_syn_recv`

### udp_sockets labels: `state`

`state` values:

- `established`
- `close`

### udp_queues labels: `queue`, `ip`

`queue` values:

- `tx`
- `rx`

`ip` values:

- `v4`
- `v6`

### arp_entries labels: `device`

`device` values are interface names from the ARP table (`lo`, `eth0`, etc.).

`snmp` field values include:

- `ip_forwarding`
- `ip_default_ttl`
- `ip_in_receives` (counter)
- `ip_in_hdr_errors` (counter)
- `ip_in_addr_errors` (counter)
- `ip_forw_datagrams` (counter)
- `ip_in_unknown_protos` (counter)
- `ip_in_discards` (counter)
- `ip_in_delivers` (counter)
- `ip_out_requests` (counter)
- `ip_out_discards` (counter)
- `ip_out_no_routes` (counter)
- `ip_reasm_timeout`
- `ip_reasm_reqds` (counter)
- `ip_reasm_oks` (counter)
- `ip_reasm_fails` (counter)
- `ip_frag_oks` (counter)
- `ip_frag_fails` (counter)
- `ip_frag_creates` (counter)
- `icmp_in_msgs` (counter)
- `icmp_in_errors` (counter)
- `icmp_in_csum_errors` (counter)
- `icmp_in_dest_unreachs` (counter)
- `icmp_in_time_excds` (counter)
- `icmp_in_parm_probs` (counter)
- `icmp_in_src_quenchs` (counter)
- `icmp_in_redirects` (counter)
- `icmp_in_echos` (counter)
- `icmp_in_echo_reps` (counter)
- `icmp_in_timestamps` (counter)
- `icmp_in_timestamp_reps` (counter)
- `icmp_in_addr_masks` (counter)
- `icmp_in_addr_mask_reps` (counter)
- `icmp_out_msgs` (counter)
- `icmp_out_errors` (counter)
- `icmp_out_dest_unreachs` (counter)
- `icmp_out_time_excds` (counter)
- `icmp_out_parm_probs` (counter)
- `icmp_out_src_quenchs` (counter)
- `icmp_out_redirects` (counter)
- `icmp_out_echos` (counter)
- `icmp_out_echo_reps` (counter)
- `icmp_out_timestamps` (counter)
- `icmp_out_timestamp_reps` (counter)
- `icmp_out_addr_masks` (counter)
- `icmp_out_addr_mask_reps` (counter)
- `tcp_rto_algorithm`
- `tcp_rto_min`
- `tcp_rto_max`
- `tcp_max_conn`
- `tcp_active_opens` (counter)
- `tcp_passive_opens` (counter)
- `tcp_attempt_fails` (counter)
- `tcp_estab_resets` (counter)
- `tcp_curr_estab`
- `tcp_in_segs` (counter)
- `tcp_out_segs` (counter)
- `tcp_retrans_segs` (counter)
- `tcp_in_errs` (counter)
- `tcp_out_rsts` (counter)
- `tcp_in_csum_errors` (counter)
- `udp_in_datagrams` (counter)
- `udp_no_ports` (counter)
- `udp_in_errors` (counter)
- `udp_out_datagrams` (counter)
- `udp_rcvbuf_errors` (counter)
- `udp_sndbuf_errors` (counter)
- `udp_in_csum_errors` (counter)
- `udp_ignored_multi` (counter)
- `udp_lite_in_datagrams` (counter)
- `udp_lite_no_ports` (counter)
- `udp_lite_in_errors` (counter)
- `udp_lite_out_datagrams` (counter)
- `udp_lite_rcvbuf_errors` (counter)
- `udp_lite_sndbuf_errors` (counter)
- `udp_lite_in_csum_errors` (counter)
- `udp_lite_ignored_multi` (counter)

`netstat` field values (`field`) are generated directly from `/proc/net/netstat` by section + header key using the exporter's CamelCase-to-snake-case normalization. The machine-readable schema refreshes the exact host-visible field catalog with `--with-runtime-fields`. The annotated static catalog below follows Linux 6.18 net/ipv4/proc.c and net/mptcp/mib.c; current connection counts such as MPCurrEstab and unclassified future fields remain raw.

Common section prefixes include:

- `tcp_ext_*`
- `ip_ext_*`
- `mp_tcp_ext_*`

`netstat` field values include:

- `tcp_ext_syncookies_sent` (counter)
- `tcp_ext_syncookies_recv` (counter)
- `tcp_ext_syncookies_failed` (counter)
- `tcp_ext_embryonic_rsts` (counter)
- `tcp_ext_prune_called` (counter)
- `tcp_ext_rcv_pruned` (counter)
- `tcp_ext_ofo_pruned` (counter)
- `tcp_ext_out_of_window_icmps` (counter)
- `tcp_ext_lock_dropped_icmps` (counter)
- `tcp_ext_arp_filter` (counter)
- `tcp_ext_tw` (counter)
- `tcp_ext_tw_recycled` (counter)
- `tcp_ext_tw_killed` (counter)
- `tcp_ext_paws_active` (counter)
- `tcp_ext_paws_estab` (counter)
- `tcp_ext_beyond_window` (counter)
- `tcp_ext_ts_ecr_rejected` (counter)
- `tcp_ext_paws_old_ack` (counter)
- `tcp_ext_paws_timewait` (counter)
- `tcp_ext_delayed_ac_ks` (counter)
- `tcp_ext_delayed_ack_locked` (counter)
- `tcp_ext_delayed_ack_lost` (counter)
- `tcp_ext_listen_overflows` (counter)
- `tcp_ext_listen_drops` (counter)
- `tcp_ext_tcphp_hits` (counter)
- `tcp_ext_tcp_pure_acks` (counter)
- `tcp_ext_tcphp_acks` (counter)
- `tcp_ext_tcp_reno_recovery` (counter)
- `tcp_ext_tcp_sack_recovery` (counter)
- `tcp_ext_tcpsack_reneging` (counter)
- `tcp_ext_tcpsack_reorder` (counter)
- `tcp_ext_tcp_reno_reorder` (counter)
- `tcp_ext_tcpts_reorder` (counter)
- `tcp_ext_tcp_full_undo` (counter)
- `tcp_ext_tcp_partial_undo` (counter)
- `tcp_ext_tcpdsack_undo` (counter)
- `tcp_ext_tcp_loss_undo` (counter)
- `tcp_ext_tcp_lost_retransmit` (counter)
- `tcp_ext_tcp_reno_failures` (counter)
- `tcp_ext_tcp_sack_failures` (counter)
- `tcp_ext_tcp_loss_failures` (counter)
- `tcp_ext_tcp_fast_retrans` (counter)
- `tcp_ext_tcp_slow_start_retrans` (counter)
- `tcp_ext_tcp_timeouts` (counter)
- `tcp_ext_tcp_loss_probes` (counter)
- `tcp_ext_tcp_loss_probe_recovery` (counter)
- `tcp_ext_tcp_reno_recovery_fail` (counter)
- `tcp_ext_tcp_sack_recovery_fail` (counter)
- `tcp_ext_tcp_rcv_collapsed` (counter)
- `tcp_ext_tcp_backlog_coalesce` (counter)
- `tcp_ext_tcpdsack_old_sent` (counter)
- `tcp_ext_tcpdsack_ofo_sent` (counter)
- `tcp_ext_tcpdsack_recv` (counter)
- `tcp_ext_tcpdsack_ofo_recv` (counter)
- `tcp_ext_tcp_abort_on_data` (counter)
- `tcp_ext_tcp_abort_on_close` (counter)
- `tcp_ext_tcp_abort_on_memory` (counter)
- `tcp_ext_tcp_abort_on_timeout` (counter)
- `tcp_ext_tcp_abort_on_linger` (counter)
- `tcp_ext_tcp_abort_failed` (counter)
- `tcp_ext_tcp_memory_pressures` (counter)
- `tcp_ext_tcp_memory_pressures_chrono` (counter)
- `tcp_ext_tcpsack_discard` (counter)
- `tcp_ext_tcpdsack_ignored_old` (counter)
- `tcp_ext_tcpdsack_ignored_no_undo` (counter)
- `tcp_ext_tcp_spurious_rt_os` (counter)
- `tcp_ext_tcpmd_5_not_found` (counter)
- `tcp_ext_tcpmd_5_unexpected` (counter)
- `tcp_ext_tcpmd_5_failure` (counter)
- `tcp_ext_tcp_sack_shifted` (counter)
- `tcp_ext_tcp_sack_merged` (counter)
- `tcp_ext_tcp_sack_shift_fallback` (counter)
- `tcp_ext_tcp_backlog_drop` (counter)
- `tcp_ext_pf_memalloc_drop` (counter)
- `tcp_ext_tcp_min_ttl_drop` (counter)
- `tcp_ext_tcp_defer_accept_drop` (counter)
- `tcp_ext_ip_reverse_path_filter` (counter)
- `tcp_ext_tcp_time_wait_overflow` (counter)
- `tcp_ext_tcp_req_q_full_do_cookies` (counter)
- `tcp_ext_tcp_req_q_full_drop` (counter)
- `tcp_ext_tcp_retrans_fail` (counter)
- `tcp_ext_tcp_rcv_coalesce` (counter)
- `tcp_ext_tcpofo_queue` (counter)
- `tcp_ext_tcpofo_drop` (counter)
- `tcp_ext_tcpofo_merge` (counter)
- `tcp_ext_tcp_challenge_ack` (counter)
- `tcp_ext_tcpsyn_challenge` (counter)
- `tcp_ext_tcp_fast_open_active` (counter)
- `tcp_ext_tcp_fast_open_active_fail` (counter)
- `tcp_ext_tcp_fast_open_passive` (counter)
- `tcp_ext_tcp_fast_open_passive_fail` (counter)
- `tcp_ext_tcp_fast_open_listen_overflow` (counter)
- `tcp_ext_tcp_fast_open_cookie_reqd` (counter)
- `tcp_ext_tcp_fast_open_blackhole` (counter)
- `tcp_ext_tcp_spurious_rtx_host_queues` (counter)
- `tcp_ext_busy_poll_rx_packets` (counter)
- `tcp_ext_tcp_auto_corking` (counter)
- `tcp_ext_tcp_from_zero_window_adv` (counter)
- `tcp_ext_tcp_to_zero_window_adv` (counter)
- `tcp_ext_tcp_want_zero_window_adv` (counter)
- `tcp_ext_tcp_syn_retrans` (counter)
- `tcp_ext_tcp_orig_data_sent` (counter)
- `tcp_ext_tcp_hystart_train_detect` (counter)
- `tcp_ext_tcp_hystart_train_cwnd` (counter)
- `tcp_ext_tcp_hystart_delay_detect` (counter)
- `tcp_ext_tcp_hystart_delay_cwnd` (counter)
- `tcp_ext_tcpack_skipped_syn_recv` (counter)
- `tcp_ext_tcpack_skipped_paws` (counter)
- `tcp_ext_tcpack_skipped_seq` (counter)
- `tcp_ext_tcpack_skipped_fin_wait_2` (counter)
- `tcp_ext_tcpack_skipped_time_wait` (counter)
- `tcp_ext_tcpack_skipped_challenge` (counter)
- `tcp_ext_tcp_win_probe` (counter)
- `tcp_ext_tcp_keep_alive` (counter)
- `tcp_ext_tcpmtup_fail` (counter)
- `tcp_ext_tcpmtup_success` (counter)
- `tcp_ext_tcp_delivered` (counter)
- `tcp_ext_tcp_delivered_ce` (counter)
- `tcp_ext_tcp_ack_compressed` (counter)
- `tcp_ext_tcp_zero_window_drop` (counter)
- `tcp_ext_tcp_rcv_q_drop` (counter)
- `tcp_ext_tcp_wqueue_too_big` (counter)
- `tcp_ext_tcp_fast_open_passive_alt_key` (counter)
- `tcp_ext_tcp_timeout_rehash` (counter)
- `tcp_ext_tcp_duplicate_data_rehash` (counter)
- `tcp_ext_tcpdsack_recv_segs` (counter)
- `tcp_ext_tcpdsack_ignored_dubious` (counter)
- `tcp_ext_tcp_migrate_req_success` (counter)
- `tcp_ext_tcp_migrate_req_failure` (counter)
- `tcp_ext_tcpplb_rehash` (counter)
- `tcp_ext_tcpao_required` (counter)
- `tcp_ext_tcpao_bad` (counter)
- `tcp_ext_tcpao_key_not_found` (counter)
- `tcp_ext_tcpao_good` (counter)
- `tcp_ext_tcpao_dropped_icmps` (counter)
- `ip_ext_in_no_routes` (counter)
- `ip_ext_in_truncated_pkts` (counter)
- `ip_ext_in_mcast_pkts` (counter)
- `ip_ext_out_mcast_pkts` (counter)
- `ip_ext_in_bcast_pkts` (counter)
- `ip_ext_out_bcast_pkts` (counter)
- `ip_ext_in_octets` (byte counter)
- `ip_ext_out_octets` (byte counter)
- `ip_ext_in_mcast_octets` (byte counter)
- `ip_ext_out_mcast_octets` (byte counter)
- `ip_ext_in_bcast_octets` (byte counter)
- `ip_ext_out_bcast_octets` (byte counter)
- `ip_ext_in_csum_errors` (counter)
- `ip_ext_in_no_ect_pkts` (counter)
- `ip_ext_in_ect_1_pkts` (counter)
- `ip_ext_in_ect_0_pkts` (counter)
- `ip_ext_in_ce_pkts` (counter)
- `ip_ext_reasm_overlaps` (counter)
- `mp_tcp_ext_mp_capable_synrx` (counter)
- `mp_tcp_ext_mp_capable_syntx` (counter)
- `mp_tcp_ext_mp_capable_synackrx` (counter)
- `mp_tcp_ext_mp_capable_ackrx` (counter)
- `mp_tcp_ext_mp_capable_fallback_ack` (counter)
- `mp_tcp_ext_mp_capable_fallback_synack` (counter)
- `mp_tcp_ext_mp_capable_syntx_drop` (counter)
- `mp_tcp_ext_mp_capable_syntx_disabled` (counter)
- `mp_tcp_ext_mp_capable_endp_attempt` (counter)
- `mp_tcp_ext_mp_fallback_token_init` (counter)
- `mp_tcp_ext_mptcp_retrans` (counter)
- `mp_tcp_ext_mp_join_no_token_found` (counter)
- `mp_tcp_ext_mp_join_syn_rx` (counter)
- `mp_tcp_ext_mp_join_syn_backup_rx` (counter)
- `mp_tcp_ext_mp_join_syn_ack_rx` (counter)
- `mp_tcp_ext_mp_join_syn_ack_backup_rx` (counter)
- `mp_tcp_ext_mp_join_syn_ack_h_mac_failure` (counter)
- `mp_tcp_ext_mp_join_ack_rx` (counter)
- `mp_tcp_ext_mp_join_ack_h_mac_failure` (counter)
- `mp_tcp_ext_mp_join_rejected` (counter)
- `mp_tcp_ext_mp_join_syn_tx` (counter)
- `mp_tcp_ext_mp_join_syn_tx_creat_sk_err` (counter)
- `mp_tcp_ext_mp_join_syn_tx_bind_err` (counter)
- `mp_tcp_ext_mp_join_syn_tx_connect_err` (counter)
- `mp_tcp_ext_dss_not_matching` (counter)
- `mp_tcp_ext_dss_corruption_fallback` (counter)
- `mp_tcp_ext_dss_corruption_reset` (counter)
- `mp_tcp_ext_infinite_map_tx` (counter)
- `mp_tcp_ext_infinite_map_rx` (counter)
- `mp_tcp_ext_dss_no_match_tcp` (counter)
- `mp_tcp_ext_data_csum_err` (counter)
- `mp_tcp_ext_ofo_queue_tail` (counter)
- `mp_tcp_ext_ofo_queue` (counter)
- `mp_tcp_ext_ofo_merge` (counter)
- `mp_tcp_ext_no_dss_in_window` (counter)
- `mp_tcp_ext_duplicate_data` (counter)
- `mp_tcp_ext_add_addr` (counter)
- `mp_tcp_ext_add_addr_tx` (counter)
- `mp_tcp_ext_add_addr_tx_drop` (counter)
- `mp_tcp_ext_echo_add` (counter)
- `mp_tcp_ext_echo_add_tx` (counter)
- `mp_tcp_ext_echo_add_tx_drop` (counter)
- `mp_tcp_ext_port_add` (counter)
- `mp_tcp_ext_add_addr_drop` (counter)
- `mp_tcp_ext_mp_join_port_syn_rx` (counter)
- `mp_tcp_ext_mp_join_port_syn_ack_rx` (counter)
- `mp_tcp_ext_mp_join_port_ack_rx` (counter)
- `mp_tcp_ext_mismatch_port_syn_rx` (counter)
- `mp_tcp_ext_mismatch_port_ack_rx` (counter)
- `mp_tcp_ext_rm_addr` (counter)
- `mp_tcp_ext_rm_addr_drop` (counter)
- `mp_tcp_ext_rm_addr_tx` (counter)
- `mp_tcp_ext_rm_addr_tx_drop` (counter)
- `mp_tcp_ext_rm_subflow` (counter)
- `mp_tcp_ext_mp_prio_tx` (counter)
- `mp_tcp_ext_mp_prio_rx` (counter)
- `mp_tcp_ext_mp_fail_tx` (counter)
- `mp_tcp_ext_mp_fail_rx` (counter)
- `mp_tcp_ext_mp_fastclose_tx` (counter)
- `mp_tcp_ext_mp_fastclose_rx` (counter)
- `mp_tcp_ext_mp_rst_tx` (counter)
- `mp_tcp_ext_mp_rst_rx` (counter)
- `mp_tcp_ext_rcv_pruned` (counter)
- `mp_tcp_ext_subflow_stale` (counter)
- `mp_tcp_ext_subflow_recover` (counter)
- `mp_tcp_ext_snd_wnd_shared` (counter)
- `mp_tcp_ext_rcv_wnd_shared` (counter)
- `mp_tcp_ext_rcv_wnd_conflict_update` (counter)
- `mp_tcp_ext_rcv_wnd_conflict` (counter)
- `mp_tcp_ext_mp_curr_estab`
- `mp_tcp_ext_blackhole` (counter)
- `mp_tcp_ext_mp_capable_data_fallback` (counter)
- `mp_tcp_ext_md_5_sig_fallback` (counter)
- `mp_tcp_ext_dss_fallback` (counter)
- `mp_tcp_ext_simult_connect_fallback` (counter)
- `mp_tcp_ext_fallback_failed` (counter)
- `mp_tcp_ext_win_probe` (counter)

### Conntrack

`conntrack` label values (`field`):

- `found` (counter)
- `invalid` (counter)
- `insert` (counter)
- `insert_failed` (counter)
- `drop` (counter)
- `early_drop` (counter)
- `error` (counter)
- `search_restart` (counter)
- `clash_resolve` (counter)
- `chain_toolong` (counter)

### softnet

`softnet` label values (`field`):

- `softnet_cpu_index`
- `softnet_processed_counter` (counter)
- `softnet_dropped_counter` (counter)
- `softnet_time_squeeze_counter` (counter)
- `softnet_received_rps_counter` (counter)
- `softnet_flow_limit_count_counter` (counter)
- `softnet_backlog_len_total`
- `softnet_input_qlen`
- `softnet_process_qlen`

### Remaining family labels (already fixed)

`cpu_frequency_hz`: `cpu`, `source`
`netdev_operstate`: `interface`, `state`
`netdev_carrier`: `interface`
`netdev_carrier_changes`: `interface`
`netdev_dormant`: `interface`
`netdev_speed_mbps`: `interface`
`netdev_duplex`: `interface`, `duplex`
`netdev_autoneg`: `interface`, `state`
`rapl_energy_joules`: `zone`, `name`
`rapl_max_energy_joules`: `zone`, `name`
`thermal_zone_temperature_celsius`: `zone`, `type`
`thermal_zone_trip_point_celsius`: `zone`, `type`, `trip_point`, `trip_type`
`thermal_cooling_device_cur_state`: `device`, `type`
`thermal_cooling_device_max_state`: `device`, `type`
`hwmon_temperature_celsius`: `chip`, `chip_id`, `sensor`, `sensor_id`
`hwmon_fan_rpm`: `chip`, `chip_id`, `sensor`, `sensor_id`
`hwmon_voltage_volts`: `chip`, `chip_id`, `sensor`, `sensor_id`
`hwmon_power_watts`: `chip`, `chip_id`, `sensor`, `sensor_id`
`hwmon_current_amps`: `chip`, `chip_id`, `sensor`, `sensor_id`
`edac_mc_info`: `controller`, `mc_name`
`edac_mc_correctable_errors_total`: `controller`
`edac_mc_uncorrectable_errors_total`: `controller`
`edac_mc_correctable_errors_noinfo_total`: `controller`
`edac_mc_uncorrectable_errors_noinfo_total`: `controller`
`edac_mc_size_mb`: `controller`
`edac_mc_seconds_since_reset`: `controller`
`edac_dimm_correctable_errors_total`: `controller`, `dimm`, `dimm_label`
`edac_dimm_uncorrectable_errors_total`: `controller`, `dimm`, `dimm_label`
`edac_dimm_size_mb`: `controller`, `dimm`, `dimm_label`
`filesystem_size_bytes`: `mountpoint`, `device`, `fstype`
`filesystem_free_bytes`: `mountpoint`, `device`, `fstype`
`filesystem_avail_bytes`: `mountpoint`, `device`, `fstype`
`filesystem_used_bytes`: `mountpoint`, `device`, `fstype`
`filesystem_files`: `mountpoint`, `device`, `fstype`
`filesystem_files_free`: `mountpoint`, `device`, `fstype`
`filesystem_files_used`: `mountpoint`, `device`, `fstype`
`filesystem_stat_success`: `mountpoint`, `device`, `fstype`
`filesystem_stat_timestamp_seconds`: `mountpoint`, `device`, `fstype`
`ipmi_sensor_reading`: `sensor`, `sensor_key`, `type`, `unit`
`mdraid_array_state`: `array`, `state`, `level`
`mdraid_array_disks`: `array`, `role`
`mdraid_array_degraded`: `array`
`mdraid_array_sync_state`: `array`, `action`, `phase`
`mdraid_array_sync_progress`: `array`, `action`

`mdraid_array_disks` label values (`role`):

- `configured`
- `previous_configured`
- `degraded`

`mdraid_array_sync_state` label values (`phase`):

- `none`
- `delayed`
- `running`
- `unknown`

`numa_node_memory_bytes`: `node`, `type`
`numa_node_hugepages`: `node`, `type`
`numa_node_stat_pages`: `node`, `type`
`nvme_info`: `device`, `model`, `serial`, `firmware_rev`
`nvme_state`: `device`, `state`
`power_supply_info`: `name`, `type`
`power_supply_online`: `name`, `type`
`power_supply_status`: `name`, `status`
`power_supply_capacity_percent`: `name`
`power_supply_voltage_volts`: `name`, `measurement`
`power_supply_current_amps`: `name`, `measurement`
`power_supply_power_watts`: `name`
`power_supply_energy_wh`: `name`, `measurement`
`power_supply_charge_ah`: `name`, `measurement`
`power_supply_temperature_celsius`: `name`
