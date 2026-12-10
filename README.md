# rs-linux-exporter
Push-only Linux host telemetry exporter written in Rust, using lurkmoar for delivery.

## Overview
rs-linux-exporter aims to provide the most important Linux host metrics with a
simple, safe, and fast Rust implementation. The goal is to avoid external
dependencies (especially tools and unsafe languages) to keep the binary small
and the software reliable.

## Goals
- Push timestamped Linux metrics to VictoriaMetrics/Liberta-compatible receivers
- Keep the binary size small and startup time fast
- Avoid external tool dependencies and unsafe language bindings
- Favor correctness, safety, and predictable performance

## Initial focus metrics (implemented)
- System uptime
- CPU usage and load averages
- Memory usage (total/free/available/buffers/cache)
- Disk usage (total/used/free per filesystem)
- Disk I/O (bytes, ops, time per device)
- Network I/O (bytes, packets, errors per interface)
- Process count and basic system limits

### Available Datasources

| Datasource | Description |
|------------|-------------|
| `procfs` | System stats from /proc (CPU, memory, network, disk I/O) |
| `filefd` | System-wide file descriptor table allocation and limit from `/proc/sys/fs/file-nr` |
| `schedstat` | Per-CPU scheduler running/waiting/timeslice counters from `/proc/schedstat` |
| `kernel_hung` | Kernel hung-task detections from `/proc/sys/kernel/hung_task_detect_count` |
| `watchdog` | Linux watchdog device state, timeout, firmware and identity from sysfs |
| `uname` | Kernel/system identity from the `uname(2)` system call |
| `os` | Operating-system identity from `os-release` |
| `lifecycle` | Exporter build version, Linux boot ID, and package-database freshness |
| `dmi` | BIOS, board, chassis and system DMI identity from sysfs |
| `timex` | Kernel NTP discipline, synchronization, error and PPS statistics via read-only `adjtimex(2)` |
| `ntp` | Chrony daemon tracking, source state/reachability, offsets, frequency/skew, and activity via stable CSV output |
| `probe` | Cached background ICMP ping and traceroute probes to explicitly configured targets |
| `tailscale` | Tailnet peer/path state, TSMP/ICMP RTT, public mappings, DERP latency, and optional underlay traceroutes |
| `time` | Current Unix time and Linux kernel clocksource information |
| `nfs` | Global NFS client RPC, network, and procedure counters when the kernel interface is present |
| `nfsd` | Global kernel NFS server RPC, cache, I/O, thread, and procedure counters when active |
| `cgroup` | Bounded cgroup v2 service CPU, memory, I/O, PID, state, and PSI metrics |
| `sccache` | Local sccache cache/compiler/distributed-build statistics via its supported JSON CLI |
| `systemd` | Unit state, restart, timer/socket, system state/version, and optional service runtime metrics over D-Bus |
| `journal` | Incremental critical-kernel/service event classification plus remote-syslog arrival/count telemetry from `udp514-journal` |
| `cpufreq` | CPU frequency per core |
| `softnet` | Network soft interrupt statistics |
| `conntrack` | Connection tracking statistics |
| `filesystems` | Filesystem usage statistics with bounded per-mount collection and sample freshness |
| `hwmon` | Hardware sensors from Linux hwmon (temperature, fan, voltage, power, current, frequency, alarms and thresholds) (canonical chip path and kernel channel identity) |
| `wireless` | Wireless link quality, RSSI/noise, discard counters and missed beacons from `/proc/net/wireless` |
| `amdgpu` | AMDGPU engine busy ratio, VRAM/GTT usage, performance level and active DPM clocks from DRM sysfs |
| `thermal` | Thermal zones and cooling devices |
| `rapl` | Intel/AMD RAPL energy consumption (CPU, DRAM) |
| `power_supply` | Battery and AC adapter status, including charge ceiling when exposed |
| `laptop` | Laptop lid/external-display state and platform-specific charge-limit mode |
| `pressure` | Linux pressure stall information (PSI) for CPU, memory, and I/O |
| `nvme` | NVMe device information (model, serial, state) |
| `smart` | ATA/NVMe SMART health, temperature, lifetime counters, endurance/spare state, and ATA attributes via bounded `smartctl -j` |
| `edac` | Memory error detection (correctable/uncorrectable) |
| `numa` | NUMA node memory and hit/miss statistics |
| `ipmi` | Cached IPMI analog sensor readings via /dev/ipmi0, with freshness and refresh health |
| `mdraid` | Linux software RAID (md) array status |
| `netdev_sysfs` | Network interface link state, speed, and duplex from sysfs |
| `zfs` | OpenZFS ARC statistics plus background pool/vdev health, capacity, error, I/O and bandwidth state (vdev labels are stable GUIDs) |

## Kernel Modules for Hardware Monitoring

The `hwmon` and `thermal` exporters require appropriate kernel modules to be loaded.
The `ipmi` exporter requires `/dev/ipmi0`, typically provided by `ipmi_devintf` and `ipmi_si`.
Use `sensors-detect` from the `lm-sensors` package to identify which modules your
system needs.

### Common Modules

| Module | Description |
|--------|-------------|
| `coretemp` | Intel CPU temperature sensors |
| `k10temp` | AMD CPU temperature sensors (Family 10h+) |
| `nct6775` | Nuvoton Super I/O chips (common on many motherboards) |
| `it87` | ITE Super I/O chips |
| `drivetemp` | SATA/SAS drive temperatures (kernel 5.6+) |

### Quick Setup

```bash
# Detect and load modules interactively
sudo sensors-detect

# Or load common modules manually
sudo modprobe coretemp    # Intel CPUs
sudo modprobe k10temp     # AMD CPUs
sudo modprobe drivetemp   # Drive temperatures

# Make persistent at boot
echo -e "coretemp\nk10temp\ndrivetemp" | sudo tee /etc/modules-load.d/sensors.conf
```

### Troubleshooting

If sensors are missing:
- Re-run `sensors-detect` and follow its recommendations
- Check loaded modules: `lsmod | grep -E 'coretemp|k10temp|nct|it87|drivetemp'`
- Some motherboard chips (IT8655E, IT8625E, IT8686E) may need out-of-tree drivers
- For additional readings, try boot parameter: `acpi_enforce_resources=lax`

See [lm_sensors ArchWiki](https://wiki.archlinux.org/title/Lm_sensors) for detailed guidance.

## Configuration

Create a `config.toml` file in the working directory with a required `push_url`. The exporter opens no TCP listening socket. Existing configurations must remove `bind`, `allowed_ip`, `auth_token`, `tls_cert`, `tls_key`, `log_denied_requests` and `log_404_requests` before upgrading.

## Debian/Ubuntu Packages

The `.deb` packages include a systemd unit and a default config file.

Targets: Debian 12/13 and Ubuntu 22.04/24.04/26.04.

Each release package is built natively in its target distribution using the
shared compiler cache. To build locally, run `bash make_deb.sh` on the target
distribution with Rust, the configured compiler cache, build-essential,
pkg-config, git, dpkg-dev, CMake 3.22 or newer, Clang and libclang development
headers installed. BTLS and its C++ runtime are linked statically; the packaging
checks reject accidental dynamic TLS or C++ runtime linkage. Package names and dynamic library
dependencies are derived from the actual build environment. The packaging CI
installs, reinstalls and removes each package in a disposable container.

Defaults when installed from `.deb`:
- Service name: `rs-linux-exporter.service`
- Auto-enabled on install
- Config path: `/etc/rs-linux-exporter/config.toml`
- Working directory: `/etc/rs-linux-exporter`
- Configure the push destination before the service starts successfully

The packaged service keeps the host filesystem read-only, with systemd-managed
writable directories `/var/lib/rs-linux-exporter` (default push spool) and
`/run/rs-linux-exporter` (optional plugin socket). Device nodes, `/proc`, kernel
logs, and read-only clock queries remain accessible. The capability bounding set
retains network administration/raw sockets, filesystem
permission bypass for protected telemetry and Unix sockets, and ATA/NVMe SMART
access (`CAP_SYS_RAWIO` and `CAP_SYS_ADMIN`); mount, module, reboot and swap
syscalls are blocked rather than using a broad syscall allowlist.

When configuring a spool or plugin socket outside these directories, create its
parent directory and add a systemd drop-in with `ReadWritePaths=/absolute/path`.
For a plugin publisher running outside the service, arrange a shared group via
`Group=` (the socket is mode 0660). The socket parent directory must be owned by the exporter and not writable by other users; use a private subdirectory rather than a shared temporary directory. If intentionally using a subdirectory of the host's `/tmp`, set `PrivateTmp=no` in a drop-in. Restart the service after changing the
unit or configuration. Hosts without NVMe SMART can remove `CAP_SYS_ADMIN` from
an overridden capability list; only drop other capabilities after disabling or
validating the corresponding collectors.

To configure the push destination, edit `/etc/rs-linux-exporter/config.toml` and restart:

```bash
sudo systemctl restart rs-linux-exporter
```

### Example config.toml

```toml
# Filesystem statistics share a 250 ms scrape budget with at most 16
# outstanding mount operations. Stuck mounts omit usage values and report
# filesystem_stat_success=0; a delayed completion carries its actual sample
# timestamp. Uninterruptible operations retain their slot until they return.
# Ignore loop devices in filesystem metrics
ignore_loop_devices = true

# Ignore ramfs mounts in filesystem metrics (set false to include)
ignore_ramfs_filesystems = true

# Ignore PPP interfaces in network metrics
ignore_ppp_interfaces = true

# Ignore veth and br-* interfaces in network metrics
ignore_veth_interfaces = true

# cgroup v2 roots, relative to /sys/fs/cgroup. Service cgroups (*.service)
# are discovered recursively under these roots; transient scopes are excluded.
cgroup_roots = ["system.slice"]

# Hard cardinality guard for discovered service cgroups.
cgroup_max_units = 256

# Add per-service memory.stat breakdown and PSI 10/60/300 window ratios.
# Baseline mode still exports CPU, memory current/peak/swap, memory events,
# PIDs/state, I/O, and cumulative PSI totals.
cgroup_detailed_metrics = false

# sccache collector. A single background worker verifies the supervised daemon
# is reachable and reads the supported JSON stats CLI. Failed refreshes retain
# the previous counters; background_collector_refresh_success and
# background_collector_last_success_timestamp_seconds distinguish stale values. The default stats-only mode does not start a daemon.
# Set sccache_server_uds for a managed Unix socket; when present it takes
# precedence over the loopback TCP port.
sccache_binary = "sccache"
# sccache_server_uds = "/run/sccache/sccache.sock"
sccache_server_port = 4226
sccache_timeout_ms = 1000

# Optional instantaneous distributed scheduler status. Disabled by default because
# upstream `sccache --dist-status` can start a daemon if it races with a daemon exit.
sccache_collect_dist_status = false

# systemd collector. Patterns are whole-unit-name regular expressions, matching
# node_exporter semantics. Only loaded units are exported. The default exclusion
# drops high-cardinality/noisy automount, device, mount, scope, and slice units.
systemd_unit_include = ".+"
systemd_unit_exclude = '.+\.(automount|device|mount|scope|slice)'
systemd_max_units = 512
# One deadline for D-Bus connection, ListUnits, and all property reads.
# If detail collection expires, retain completed values and report failure.
systemd_timeout_ms = 1000

# Add service start-time and TasksCurrent/TasksMax metrics. Unit state, service
# restart counts, timers, sockets, system state/version, and virtualization stay
# enabled in baseline mode.
systemd_detailed_metrics = false

# IPMI uses a single background refresh, with a total collection deadline
# and a maximum two-second command receive timeout. A blocked kernel call
# retains its single worker reservation; collection continues independently.
ipmi_interval_seconds = 30
ipmi_timeout_ms = 10000
# IPMI sensor_key encodes owner address:channel:LUN:sensor number.

# SMART refreshes in a single background worker and auto-disables when
# smartctl is absent. Device series include the smartctl device_type selector.
# Direct ATA access may require CAP_SYS_RAWIO under a hardened systemd service.
smartctl_binary = "smartctl"
smart_interval_seconds = 60
smartctl_timeout_ms = 5000

# Incremental journal classification. The remote-syslog metrics are populated
# when udp514-journal is present and forwarding network syslog into journald.
journalctl_binary = "journalctl"
journal_interval_seconds = 10
journal_timeout_ms = 5000

# Chrony/NTP daemon telemetry refreshes in the background. The datasource
# auto-disables if chronyc is absent.
ntp_binary = "chronyc"
ntp_interval_seconds = 30
ntp_timeout_ms = 3000

# Generic active network probes. Empty by default, so the exporter generates no
# external probe traffic unless targets are explicitly configured. Expensive
# traceroutes refresh in a background worker and never block metric collection.
# At most eight target jobs run concurrently per collector refresh.
# Hostname traceroutes use GNU getent (libc-bin); DNS resolution and mtr share
# the configured traceroute deadline.
probe_interval_seconds = 30
probe_timeout_ms = 3000
probe_traceroute_timeout_ms = 10000
probe_traceroute_max_hops = 30
probe_ping_binary = "ping"
probe_mtr_binary = "mtr"

[[probe_targets]]
name = "cloudflare-dns"
address = "1.1.1.1"
ping = true
traceroute = true

# Tailscale telemetry. If tailscale is installed, status/netcheck and online-peer
# TSMP/ICMP probes refresh in the background. External traceroute follows the
# peer's current direct public endpoint when Tailscale exposes one.
# At most eight peer jobs run concurrently per refresh; all peers are retained.
tailscale_binary = "tailscale"
tailscale_interval_seconds = 30
tailscale_timeout_ms = 15000
tailscale_ping_timeout_ms = 1000
tailscale_probe_tsmp = true
tailscale_probe_icmp = true
tailscale_external_traceroute = true

# Required active push. Samples are timestamped when collected and sent as
# gzip-compressed Prometheus text. Temporary admission errors do not stop the
# sampler; a closed delivery worker terminates the service for supervised restart.
push_url = "http://127.0.0.1:8428/api/v1/import/prometheus?extra_label=instance=myhost&extra_label=resolution=raw"
# push_interval_ms = 1000
# push_timeout_ms = 1000
# push_spill_after_seconds = 10
# push_spool_dir = "/var/lib/rs-linux-exporter/spool"
# push_spool_max_bytes = 10485760

# Background refresh health is exposed uniformly by collector name:
# background_collector_refresh_in_progress, _success, _timestamp_seconds.
# Journal reads keep the cursor of the last complete applied entry, including
# bounded prefixes of interrupted reads; independent streams retry failures.

# Optional push-plugin endpoint. Plugins send bounded TTL snapshots over a Unix
# stream socket; collection only reads the last accepted snapshot and never call the
# plugin synchronously. The socket is created mode 0660.
# plugin_socket = "/run/rs-linux-exporter/plugins.sock"

# Disable specific datasources (will not be polled)
# Available: procfs, filefd, schedstat, kernel_hung, watchdog, uname, os, lifecycle, dmi, timex, time, cgroup, sccache, systemd, journal, ntp, probe, tailscale, cpufreq, softnet, conntrack, filesystems, hwmon, ipmi, mdraid,
# thermal, rapl, power_supply, pressure, nvme, smart, edac, netdev_sysfs, wireless, amdgpu, nfs, nfsd, numa, zfs
disabled_datasources = ["thermal", "conntrack"]

```


### Active push and bounded outage spill

Delivery/retry/spooling is provided by [`lurkmoar`](https://github.com/codeandsolder/lurkmoar-rs); this exporter only owns the collection schedule.

The exporter actively collects and timestamps one complete
metric snapshot every `push_interval_ms`. Successful batches remain RAM-only and
are sent directly to the configured HTTP endpoint. Prometheus metadata comments
are omitted from pushed batches.

A send failure starts an outage timer. Pending timestamped batches stay in RAM
until `push_spill_after_seconds` elapses, then the entire pending group is written
as one spool file. Additional outage data is flushed at the same cadence. On
recovery, spool files are replayed oldest-first before current RAM batches. Files
are removed only after all of their batches receive successful HTTP responses.

The spool is deliberately bounded rather than a database/WAL. If writing the next
chunk would exceed `push_spool_max_bytes`, that pending chunk is dropped and
`metrics_push_dropped_batches_total` is incremented. Normal operation therefore
causes no metric-spool disk writes. `metrics_push_spool_bytes`,
`metrics_push_pending_batches`, `metrics_push_failures_total`, and
`metrics_push_last_success_unixtime` expose sender health. All 20 typed delivery health observations are included in push snapshots; the catalog is in METRICS.md.

For VictoriaMetrics/Liberta, use `/api/v1/import/prometheus`; query parameters such
as repeated `extra_label=` values can identify the host and retention tier. A
small server-side dedup interval makes replay after an ambiguous HTTP acknowledgement
idempotent enough without sender-side transactional state.

### Unix-socket plugin snapshots

`plugin_socket` enables a small push-only extension point for application metrics. The exporter owns the Unix stream socket; plugins publish a complete snapshot and receive a framed JSON acknowledgement. A snapshot is a 4-byte big-endian length followed by JSON:

```json
{
  "version": 2,
  "plugin": "searxrs2",
  "ttl_seconds": 15,
  "metrics": [
    {
      "name": "requests_total",
      "help": "Cumulative requests",
      "type": "counter",
      "samples": [
        {"labels": {"engine": "brave"}, "value": 42}
      ]
    }
  ]
}
```

Metric families use the reserved, collision-free namespace `plugin_metric_<plugin-length>_<plugin>_<name>` (for example `plugin_metric_8_searxrs2_requests_total`). The length is the ASCII plugin-name byte count. Protocol version 2 is required. Counter, gauge, and untyped snapshots are supported. Messages are capped at 1 MiB and must arrive within a two-second frame deadline, plugin/metric/sample/label counts are bounded, labels must use one stable schema per family, and stale snapshot payloads are discarded after their declared TTL. `plugin_snapshot_age_seconds{plugin=...}` and `plugin_snapshot_valid{plugin=...}` remain visible for up to one hour after expiry (or until an expired slot is reclaimed for a new publisher). Only 64 publishers may be active; an expired publisher cannot permanently exhaust admission.

This is intentionally not shared-memory IPC: metric snapshots are tiny and infrequent, while Unix sockets give a simpler failure and permission model. Plugins never execute on the collection path.

## Contributing

The fork is distributed as GitHub release binaries and distribution packages,
or built from its locked Git checkout. It is not published to crates.io because
its first-party Git dependencies and workspace patches must be preserved.

Please check dependency freshness and binary size when submitting changes.

To install helper tools:
- `cargo install cargo-outdated`
- `cargo install cargo-bloat`

Recommended checks:
- `cargo outdated`
- `cargo bloat --release`

## Status
This project is a work in progress.

### Release-based self-updates

The repository publishes a generic `x86_64` GNU/Linux binary and SHA-256 file on GitHub Releases. `packaging/rs-linux-exporter-update`, together with the matching systemd service and timer, provides an optional unattended updater. It checks the latest non-prerelease release, verifies the published checksum, atomically replaces `/usr/local/bin/rs-linux-exporter`, restarts the service, waits for systemd startup readiness and checks that the restarted service stays active with the same main PID, and rolls back if the new process fails validation.

The timer checks roughly hourly with randomized delay. The updater stores only the installed release tag under `/var/lib/rs-linux-exporter`; it does not require a Git checkout or GitHub credentials.
