use regex::Regex;
use serde::Deserialize;
use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path};

/// Read relative to the working directory; the packaged unit sets
/// WorkingDirectory=/etc/rs-linux-exporter.
const CONFIG_PATH: &str = "config.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Datasource {
    Procfs,
    Cgroup,
    #[serde(rename = "cpufreq")]
    CpuFreq,
    Softnet,
    Conntrack,
    Filefd,
    KernelHung,
    Watchdog,
    Uname,
    Os,
    Lifecycle,
    Dmi,
    Timex,
    Time,
    Filesystems,
    Hwmon,
    Wireless,
    Amdgpu,
    Ipmi,
    Mdraid,
    Thermal,
    Rapl,
    PowerSupply,
    Laptop,
    Pressure,
    Nvme,
    Smart,
    Edac,
    NetdevSysfs,
    Nfs,
    Ntp,
    Probe,
    Nfsd,
    Numa,
    Zfs,
    Sccache,
    Schedstat,
    Systemd,
    Tailscale,
    Journal,
}

impl Datasource {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Procfs => "procfs",
            Self::Cgroup => "cgroup",
            Self::CpuFreq => "cpufreq",
            Self::Softnet => "softnet",
            Self::Conntrack => "conntrack",
            Self::Filefd => "filefd",
            Self::KernelHung => "kernel_hung",
            Self::Watchdog => "watchdog",
            Self::Uname => "uname",
            Self::Os => "os",
            Self::Lifecycle => "lifecycle",
            Self::Dmi => "dmi",
            Self::Timex => "timex",
            Self::Time => "time",
            Self::Filesystems => "filesystems",
            Self::Hwmon => "hwmon",
            Self::Wireless => "wireless",
            Self::Amdgpu => "amdgpu",
            Self::Ipmi => "ipmi",
            Self::Mdraid => "mdraid",
            Self::Thermal => "thermal",
            Self::Rapl => "rapl",
            Self::PowerSupply => "power_supply",
            Self::Laptop => "laptop",
            Self::Pressure => "pressure",
            Self::Nvme => "nvme",
            Self::Smart => "smart",
            Self::Edac => "edac",
            Self::NetdevSysfs => "netdev_sysfs",
            Self::Nfs => "nfs",
            Self::Ntp => "ntp",
            Self::Probe => "probe",
            Self::Nfsd => "nfsd",
            Self::Numa => "numa",
            Self::Zfs => "zfs",
            Self::Sccache => "sccache",
            Self::Schedstat => "schedstat",
            Self::Systemd => "systemd",
            Self::Tailscale => "tailscale",
            Self::Journal => "journal",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ConfigError {
    InvalidPluginSocket(String),
    InvalidCgroupRoot(String),
    InvalidCgroupMaxUnits,
    InvalidSccacheTimeout,
    InvalidSccacheUds(String),
    InvalidNtpInterval,
    InvalidNtpTimeout,
    InvalidProbeTarget(String),
    InvalidProbeInterval,
    InvalidProbeTimeout,
    InvalidProbeTracerouteTimeout,
    InvalidProbeMaxHops,
    InvalidSccachePort,
    InvalidSystemdUnitInclude(String),
    InvalidSystemdUnitExclude(String),
    InvalidSystemdMaxUnits,
    InvalidSystemdTimeout,
    InvalidTailscaleInterval,
    InvalidTailscaleTimeout,
    InvalidTailscalePingTimeout,
    InvalidPushInterval,
    InvalidPushTimeout,
    InvalidPushSpillInterval,
    InvalidPushSpoolDir(String),
    InvalidPushSpoolMaxBytes,
    MissingPushUrl,
    InvalidPushUrl(String),
    InvalidIpmiInterval,
    InvalidIpmiTimeout,
    InvalidSmartInterval,
    InvalidSmartTimeout,
    InvalidJournalInterval,
    InvalidJournalTimeout,
}

impl ConfigError {
    const fn static_message(&self) -> Option<&'static str> {
        match self {
            Self::InvalidCgroupMaxUnits => Some("cgroup_max_units must be greater than zero"),
            Self::InvalidSccacheTimeout => {
                Some("sccache_timeout_ms must be between 10 and 60000 milliseconds")
            }
            Self::InvalidNtpInterval => Some("ntp_interval_seconds must be between 1 and 3600"),
            Self::InvalidNtpTimeout => {
                Some("ntp_timeout_ms must be between 10 and 60000 milliseconds")
            }
            Self::InvalidProbeInterval => Some("probe_interval_seconds must be between 1 and 3600"),
            Self::InvalidProbeTimeout => Some("probe_timeout_ms must be between 10 and 60000"),
            Self::InvalidProbeTracerouteTimeout => {
                Some("probe_traceroute_timeout_ms must be between 100 and 120000")
            }
            Self::InvalidProbeMaxHops => Some("probe_traceroute_max_hops must be between 1 and 64"),
            Self::InvalidSccachePort => Some(
                "sccache_server_port must be greater than zero when sccache_server_uds is unset",
            ),
            Self::InvalidSystemdMaxUnits => Some("systemd_max_units must be greater than zero"),
            Self::InvalidSystemdTimeout => Some("systemd_timeout_ms must be between 10 and 60000"),
            Self::InvalidTailscaleInterval => {
                Some("tailscale_interval_seconds must be between 1 and 3600")
            }
            Self::InvalidTailscaleTimeout => {
                Some("tailscale_timeout_ms must be between 100 and 120000")
            }
            Self::InvalidTailscalePingTimeout => {
                Some("tailscale_ping_timeout_ms must be between 10 and 60000")
            }
            Self::MissingPushUrl => Some("push_url is required"),
            Self::InvalidPushInterval => Some("push_interval_ms must be between 100 and 60000"),
            Self::InvalidPushTimeout => Some("push_timeout_ms must be between 100 and 60000"),
            Self::InvalidPushSpillInterval => {
                Some("push_spill_after_seconds must be between 1 and 3600")
            }
            Self::InvalidPushSpoolMaxBytes => {
                Some("push_spool_max_bytes must be greater than zero")
            }
            Self::InvalidIpmiInterval => Some("ipmi_interval_seconds must be between 1 and 3600"),
            Self::InvalidIpmiTimeout => Some("ipmi_timeout_ms must be between 10 and 120000"),
            Self::InvalidSmartInterval => {
                Some("smart_interval_seconds must be between 5 and 86400")
            }
            Self::InvalidSmartTimeout => Some("smartctl_timeout_ms must be between 100 and 120000"),
            Self::InvalidJournalInterval => {
                Some("journal_interval_seconds must be between 1 and 3600")
            }
            Self::InvalidJournalTimeout => {
                Some("journal_timeout_ms must be between 100 and 120000")
            }
            _ => None,
        }
    }

    fn fmt_parameterized(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidPluginSocket(value) => write!(
                formatter,
                "invalid plugin_socket {value:?}: expected an absolute Unix socket path"
            ),
            Self::InvalidCgroupRoot(value) => write!(
                formatter,
                "invalid cgroup_roots entry {value:?}: expected a relative path below /sys/fs/cgroup without '..'",
            ),
            Self::InvalidSccacheUds(value) => write!(
                formatter,
                "invalid sccache_server_uds {value:?}: expected an absolute Unix socket path"
            ),
            Self::InvalidSystemdUnitInclude(value) => {
                write!(formatter, "invalid systemd_unit_include regex {value:?}")
            }
            Self::InvalidSystemdUnitExclude(value) => {
                write!(formatter, "invalid systemd_unit_exclude regex {value:?}")
            }
            Self::InvalidPushSpoolDir(value) => write!(
                formatter,
                "invalid push_spool_dir {value:?}: expected an absolute path"
            ),
            Self::InvalidPushUrl(value) => write!(
                formatter,
                "invalid push_url {value:?}: expected an http:// or https:// URL"
            ),
            _ => formatter.write_str("invalid configuration"),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(message) = self.static_message() {
            formatter.write_str(message)
        } else {
            self.fmt_parameterized(formatter)
        }
    }
}

/// Subsystem availability checks
struct SubsystemCheck {
    name: Datasource,
    path: &'static str,
    description: &'static str,
    /// If true, check that directory has entries (not just exists)
    require_entries: bool,
}

const SUBSYSTEM_CHECKS: &[SubsystemCheck] = &[
    SubsystemCheck {
        name: Datasource::Schedstat,
        path: "/proc/schedstat",
        description: "kernel scheduler statistics",
        require_entries: false,
    },
    SubsystemCheck {
        name: Datasource::Filefd,
        path: "/proc/sys/fs/file-nr",
        description: "file descriptor statistics",
        require_entries: false,
    },
    SubsystemCheck {
        name: Datasource::Systemd,
        path: "/run/systemd/system",
        description: "systemd",
        require_entries: false,
    },
    SubsystemCheck {
        name: Datasource::Pressure,
        path: "/proc/pressure",
        description: "pressure stall information (PSI)",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Zfs,
        path: "/proc/spl/kstat/zfs/arcstats",
        description: "ZFS ARC statistics",
        require_entries: false,
    },
    SubsystemCheck {
        name: Datasource::Numa,
        path: "/sys/devices/system/node",
        description: "NUMA",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Edac,
        path: "/sys/devices/system/edac/mc",
        description: "EDAC (memory error detection)",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Rapl,
        path: "/sys/class/powercap",
        description: "RAPL (power monitoring)",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Hwmon,
        path: "/sys/class/hwmon",
        description: "Hardware monitoring",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Thermal,
        path: "/sys/class/thermal",
        description: "Thermal zones",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::PowerSupply,
        path: "/sys/class/power_supply",
        description: "Power supply",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Laptop,
        path: "/proc/acpi/button/lid",
        description: "Laptop lid and platform power state",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Nvme,
        path: "/sys/class/nvme",
        description: "NVMe devices",
        require_entries: true,
    },
    SubsystemCheck {
        name: Datasource::Ipmi,
        path: "/dev/ipmi0",
        description: "IPMI device",
        require_entries: false,
    },
    SubsystemCheck {
        name: Datasource::Mdraid,
        path: "/proc/mdstat",
        description: "MD RAID status",
        require_entries: false,
    },
    SubsystemCheck {
        name: Datasource::NetdevSysfs,
        path: "/sys/class/net",
        description: "Network interfaces",
        require_entries: true,
    },
];

fn check_path_available(path: &Path, require_entries: bool) -> bool {
    if !path.exists() {
        return false;
    }

    if require_entries {
        fs::read_dir(path).is_ok_and(|mut entries| entries.next().is_some())
    } else {
        true
    }
}

fn check_subsystem_available(check: &SubsystemCheck) -> bool {
    check_path_available(Path::new(check.path), check.require_entries)
}

fn cgroup_roots_available_at(base: &Path, roots: &[String]) -> bool {
    base.join("cgroup.controllers").is_file() && roots.iter().all(|root| base.join(root).is_dir())
}

fn executable_file(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProbeTarget {
    pub name: String,
    pub address: String,
    pub ping: bool,
    pub traceroute: bool,
}

impl Default for ProbeTarget {
    fn default() -> Self {
        Self {
            name: String::new(),
            address: String::new(),
            ping: true,
            traceroute: true,
        }
    }
}

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent boolean switches map directly to stable flat TOML keys"
)]
pub struct AppConfig {
    pub ignore_loop_devices: bool,
    pub ignore_ramfs_filesystems: bool,
    pub ignore_ppp_interfaces: bool,
    pub ignore_veth_interfaces: bool,
    pub cgroup_roots: Vec<String>,
    pub cgroup_max_units: usize,
    pub cgroup_detailed_metrics: bool,
    pub sccache_binary: String,
    pub ipmi_interval_seconds: u64,
    pub ipmi_timeout_ms: u64,
    pub smartctl_binary: String,
    pub smart_interval_seconds: u64,
    pub smartctl_timeout_ms: u64,
    pub journalctl_binary: String,
    pub journal_interval_seconds: u64,
    pub journal_timeout_ms: u64,
    pub ntp_binary: String,
    pub ntp_interval_seconds: u64,
    pub ntp_timeout_ms: u64,
    pub probe_targets: Vec<ProbeTarget>,
    pub probe_interval_seconds: u64,
    pub probe_timeout_ms: u64,
    pub probe_traceroute_timeout_ms: u64,
    pub probe_traceroute_max_hops: u32,
    pub probe_ping_binary: String,
    pub probe_mtr_binary: String,
    pub sccache_server_port: u16,
    pub sccache_server_uds: Option<String>,
    pub sccache_timeout_ms: u64,
    pub sccache_collect_dist_status: bool,
    pub systemd_unit_include: String,
    pub systemd_unit_exclude: String,
    pub systemd_max_units: usize,
    pub systemd_timeout_ms: u64,
    pub systemd_detailed_metrics: bool,
    pub tailscale_binary: String,
    pub tailscale_interval_seconds: u64,
    pub tailscale_timeout_ms: u64,
    pub tailscale_ping_timeout_ms: u64,
    pub tailscale_probe_tsmp: bool,
    pub tailscale_probe_icmp: bool,
    pub tailscale_external_traceroute: bool,
    #[serde(default)]
    pub disabled_datasources: Vec<Datasource>,
    pub plugin_socket: Option<String>,
    pub push_url: String,
    pub push_interval_ms: u64,
    pub push_timeout_ms: u64,
    pub push_spill_after_seconds: u64,
    pub push_spool_dir: String,
    pub push_spool_max_bytes: u64,
    #[serde(skip)]
    disabled_set: HashSet<Datasource>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ignore_loop_devices: true,
            ignore_ramfs_filesystems: true,
            ignore_ppp_interfaces: true,
            ignore_veth_interfaces: true,
            cgroup_roots: vec!["system.slice".to_string()],
            cgroup_max_units: 256,
            cgroup_detailed_metrics: false,
            sccache_binary: "sccache".to_string(),
            ipmi_interval_seconds: 30,
            ipmi_timeout_ms: 10_000,
            smartctl_binary: "smartctl".to_string(),
            smart_interval_seconds: 60,
            smartctl_timeout_ms: 5_000,
            journalctl_binary: "journalctl".to_string(),
            journal_interval_seconds: 10,
            journal_timeout_ms: 5_000,
            ntp_binary: "chronyc".to_string(),
            ntp_interval_seconds: 30,
            ntp_timeout_ms: 3_000,
            probe_targets: Vec::new(),
            probe_interval_seconds: 30,
            probe_timeout_ms: 3_000,
            probe_traceroute_timeout_ms: 10_000,
            probe_traceroute_max_hops: 30,
            probe_ping_binary: "ping".to_string(),
            probe_mtr_binary: "mtr".to_string(),
            sccache_server_port: 4226,
            sccache_server_uds: None,
            sccache_timeout_ms: 1_000,
            sccache_collect_dist_status: false,
            systemd_unit_include: ".+".to_string(),
            systemd_unit_exclude: r".+\.(automount|device|mount|scope|slice)".to_string(),
            systemd_max_units: 512,
            systemd_timeout_ms: 1000,
            systemd_detailed_metrics: false,
            tailscale_binary: "tailscale".to_string(),
            tailscale_interval_seconds: 30,
            tailscale_timeout_ms: 15_000,
            tailscale_ping_timeout_ms: 1_000,
            tailscale_probe_tsmp: true,
            tailscale_probe_icmp: true,
            tailscale_external_traceroute: true,
            disabled_datasources: Vec::new(),
            plugin_socket: None,
            push_url: String::new(),
            push_interval_ms: 1_000,
            push_timeout_ms: 1_000,
            push_spill_after_seconds: 10,
            push_spool_dir: "/var/lib/rs-linux-exporter/spool".to_string(),
            push_spool_max_bytes: 10 * 1024 * 1024,
            disabled_set: HashSet::new(),
        }
    }
}

impl AppConfig {
    pub fn is_datasource_enabled(&self, datasource: Datasource) -> bool {
        !self.disabled_set.contains(&datasource)
    }

    pub fn disable_datasource(&mut self, datasource: Datasource) {
        let _newly_disabled = self.disabled_set.insert(datasource);
    }

    fn build_disabled_set(&mut self) {
        self.disabled_set = self.disabled_datasources.iter().copied().collect();
    }

    fn validate_cgroup_settings(&self) -> Result<(), ConfigError> {
        if self.cgroup_max_units == 0 {
            return Err(ConfigError::InvalidCgroupMaxUnits);
        }
        if self.cgroup_roots.is_empty() {
            return Err(ConfigError::InvalidCgroupRoot("<empty list>".to_string()));
        }
        for root in &self.cgroup_roots {
            let path = Path::new(root);
            if root.is_empty()
                || path.is_absolute()
                || path.components().any(|component| {
                    matches!(
                        component,
                        Component::ParentDir | Component::RootDir | Component::Prefix(_)
                    )
                })
            {
                return Err(ConfigError::InvalidCgroupRoot(root.clone()));
            }
        }
        Ok(())
    }

    fn validate_ntp_settings(&self) -> Result<(), ConfigError> {
        if !(1..=3_600).contains(&self.ntp_interval_seconds) {
            return Err(ConfigError::InvalidNtpInterval);
        }
        if !(10..=60_000).contains(&self.ntp_timeout_ms) {
            return Err(ConfigError::InvalidNtpTimeout);
        }
        Ok(())
    }

    fn validate_probe_settings(&self) -> Result<(), ConfigError> {
        if !(1..=3_600).contains(&self.probe_interval_seconds) {
            return Err(ConfigError::InvalidProbeInterval);
        }
        if !(10..=60_000).contains(&self.probe_timeout_ms) {
            return Err(ConfigError::InvalidProbeTimeout);
        }
        if !(100..=120_000).contains(&self.probe_traceroute_timeout_ms) {
            return Err(ConfigError::InvalidProbeTracerouteTimeout);
        }
        if !(1..=64).contains(&self.probe_traceroute_max_hops) {
            return Err(ConfigError::InvalidProbeMaxHops);
        }
        let mut names = HashSet::new();
        for target in &self.probe_targets {
            if target.name.trim().is_empty() || target.address.trim().is_empty() {
                return Err(ConfigError::InvalidProbeTarget(
                    "name and address must be non-empty".to_string(),
                ));
            }
            if !target.ping && !target.traceroute {
                return Err(ConfigError::InvalidProbeTarget(format!(
                    "target {:?} enables neither ping nor traceroute",
                    target.name
                )));
            }
            if !names.insert(target.name.clone()) {
                return Err(ConfigError::InvalidProbeTarget(format!(
                    "duplicate target name {:?}",
                    target.name
                )));
            }
        }
        Ok(())
    }

    fn validate_sccache_settings(&self) -> Result<(), ConfigError> {
        if let Some(path) = self.sccache_server_uds.as_deref() {
            if !Path::new(path).is_absolute() {
                return Err(ConfigError::InvalidSccacheUds(path.to_string()));
            }
        } else if self.sccache_server_port == 0 {
            return Err(ConfigError::InvalidSccachePort);
        }
        if !(10..=60_000).contains(&self.sccache_timeout_ms) {
            return Err(ConfigError::InvalidSccacheTimeout);
        }
        Ok(())
    }

    fn validate_ipmi_settings(&self) -> Result<(), ConfigError> {
        if !(1..=3_600).contains(&self.ipmi_interval_seconds) {
            return Err(ConfigError::InvalidIpmiInterval);
        }
        if !(10..=120_000).contains(&self.ipmi_timeout_ms) {
            return Err(ConfigError::InvalidIpmiTimeout);
        }
        Ok(())
    }

    fn validate_smart_settings(&self) -> Result<(), ConfigError> {
        if !(5..=86_400).contains(&self.smart_interval_seconds) {
            return Err(ConfigError::InvalidSmartInterval);
        }
        if !(100..=120_000).contains(&self.smartctl_timeout_ms) {
            return Err(ConfigError::InvalidSmartTimeout);
        }
        Ok(())
    }

    fn validate_journal_settings(&self) -> Result<(), ConfigError> {
        if !(1..=3_600).contains(&self.journal_interval_seconds) {
            return Err(ConfigError::InvalidJournalInterval);
        }
        if !(100..=120_000).contains(&self.journal_timeout_ms) {
            return Err(ConfigError::InvalidJournalTimeout);
        }
        Ok(())
    }

    fn validate_tailscale_settings(&self) -> Result<(), ConfigError> {
        if !(1..=3_600).contains(&self.tailscale_interval_seconds) {
            return Err(ConfigError::InvalidTailscaleInterval);
        }
        if !(100..=120_000).contains(&self.tailscale_timeout_ms) {
            return Err(ConfigError::InvalidTailscaleTimeout);
        }
        if !(10..=60_000).contains(&self.tailscale_ping_timeout_ms) {
            return Err(ConfigError::InvalidTailscalePingTimeout);
        }
        Ok(())
    }

    fn validate_systemd_settings(&self) -> Result<(), ConfigError> {
        if !(10..=60_000).contains(&self.systemd_timeout_ms) {
            return Err(ConfigError::InvalidSystemdTimeout);
        }
        if self.systemd_max_units == 0 {
            return Err(ConfigError::InvalidSystemdMaxUnits);
        }
        let _include_pattern = Regex::new(&self.systemd_unit_include).map_err(|_| {
            ConfigError::InvalidSystemdUnitInclude(self.systemd_unit_include.clone())
        })?;
        let _exclude_pattern = Regex::new(&self.systemd_unit_exclude).map_err(|_| {
            ConfigError::InvalidSystemdUnitExclude(self.systemd_unit_exclude.clone())
        })?;
        Ok(())
    }

    fn validate_push_settings(&self) -> Result<(), ConfigError> {
        let url = &self.push_url;
        if url.is_empty() {
            return Err(ConfigError::MissingPushUrl);
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return Err(ConfigError::InvalidPushUrl(url.to_string()));
        }
        if !(100..=60_000).contains(&self.push_interval_ms) {
            return Err(ConfigError::InvalidPushInterval);
        }
        if !(100..=60_000).contains(&self.push_timeout_ms) {
            return Err(ConfigError::InvalidPushTimeout);
        }
        if !(1..=3_600).contains(&self.push_spill_after_seconds) {
            return Err(ConfigError::InvalidPushSpillInterval);
        }
        let spool_dir = Path::new(&self.push_spool_dir);
        if !spool_dir.is_absolute() || spool_dir.as_os_str().is_empty() {
            return Err(ConfigError::InvalidPushSpoolDir(
                self.push_spool_dir.clone(),
            ));
        }
        if self.push_spool_max_bytes == 0 {
            return Err(ConfigError::InvalidPushSpoolMaxBytes);
        }
        Ok(())
    }

    fn validate(&mut self) -> Result<(), ConfigError> {
        self.build_disabled_set();
        self.validate_cgroup_settings()?;
        self.validate_sccache_settings()?;
        self.validate_ntp_settings()?;
        self.validate_probe_settings()?;
        self.validate_systemd_settings()?;
        self.validate_tailscale_settings()?;
        self.validate_ipmi_settings()?;
        self.validate_smart_settings()?;
        self.validate_journal_settings()?;
        self.validate_push_settings()?;
        if let Some(path) = self.plugin_socket.as_deref() {
            let path = Path::new(path);
            if !path.is_absolute() || path.as_os_str().is_empty() {
                return Err(ConfigError::InvalidPluginSocket(path.display().to_string()));
            }
        }
        Ok(())
    }

    pub fn load() -> Self {
        let mut config = match fs::read_to_string(CONFIG_PATH) {
            Ok(contents) => match toml::from_str::<Self>(&contents) {
                Ok(config) => config,
                Err(err) => {
                    eprintln!("Failed to parse {CONFIG_PATH}: {err}");
                    eprintln!("Refusing to start with default settings; fix the config file.");
                    std::process::exit(1);
                }
            },
            Err(err) => {
                eprintln!("Failed to read {CONFIG_PATH}: {err}");
                eprintln!("Refusing to start with default settings; fix the config file.");
                std::process::exit(1);
            }
        };

        if let Err(err) = config.validate() {
            eprintln!("Invalid {CONFIG_PATH}: {err}");
            eprintln!("Refusing to start with an invalid configuration.");
            std::process::exit(78);
        }
        config.check_subsystems();
        config
    }

    fn cgroup_roots_available(&self) -> bool {
        cgroup_roots_available_at(Path::new("/sys/fs/cgroup"), &self.cgroup_roots)
    }

    fn command_available(command: &str) -> bool {
        let binary = Path::new(command);
        if binary.components().count() > 1 {
            return executable_file(binary);
        }
        std::env::var_os("PATH").is_some_and(|path| {
            std::env::split_paths(&path).any(|dir| executable_file(&dir.join(binary)))
        })
    }

    fn check_subsystems(&mut self) {
        if self.is_datasource_enabled(Datasource::Tailscale)
            && !Self::command_available(&self.tailscale_binary)
        {
            eprintln!(
                "Tailscale binary {:?} not available, disabling tailscale datasource.",
                self.tailscale_binary
            );
            self.disable_datasource(Datasource::Tailscale);
        }
        if self.is_datasource_enabled(Datasource::Tailscale)
            && self.tailscale_external_traceroute
            && !Self::command_available(&self.probe_mtr_binary)
        {
            eprintln!(
                "mtr binary {:?} not available, disabling Tailscale external traceroutes.",
                self.probe_mtr_binary
            );
            self.tailscale_external_traceroute = false;
        }
        if self.is_datasource_enabled(Datasource::Probe) && self.probe_targets.is_empty() {
            self.disable_datasource(Datasource::Probe);
        }
        if self.is_datasource_enabled(Datasource::Probe)
            && self.probe_targets.iter().any(|target| target.ping)
            && !Self::command_available(&self.probe_ping_binary)
        {
            eprintln!(
                "ping binary {:?} not available, disabling probe datasource.",
                self.probe_ping_binary
            );
            self.disable_datasource(Datasource::Probe);
        }
        if self.is_datasource_enabled(Datasource::Probe)
            && self.probe_targets.iter().any(|target| target.traceroute)
            && !Self::command_available(&self.probe_mtr_binary)
        {
            eprintln!(
                "mtr binary {:?} not available, disabling probe datasource.",
                self.probe_mtr_binary
            );
            self.disable_datasource(Datasource::Probe);
        }
        if self.is_datasource_enabled(Datasource::Ntp) && !Self::command_available(&self.ntp_binary)
        {
            eprintln!(
                "NTP client binary {:?} not available, disabling ntp datasource.",
                self.ntp_binary
            );
            self.disable_datasource(Datasource::Ntp);
        }

        if self.is_datasource_enabled(Datasource::Smart)
            && !Self::command_available(&self.smartctl_binary)
        {
            eprintln!(
                "smartctl binary {:?} not available, disabling smart datasource.",
                self.smartctl_binary
            );
            self.disable_datasource(Datasource::Smart);
        }
        if self.is_datasource_enabled(Datasource::Journal)
            && !Self::command_available(&self.journalctl_binary)
        {
            eprintln!(
                "journalctl binary {:?} not available, disabling journal datasource.",
                self.journalctl_binary
            );
            self.disable_datasource(Datasource::Journal);
        }

        if self.is_datasource_enabled(Datasource::Sccache)
            && !Self::command_available(&self.sccache_binary)
        {
            eprintln!(
                "sccache binary {:?} not available, disabling sccache datasource.",
                self.sccache_binary
            );
            self.disable_datasource(Datasource::Sccache);
        }

        if self.is_datasource_enabled(Datasource::Cgroup) && !self.cgroup_roots_available() {
            eprintln!(
                "cgroup v2 service roots not available below /sys/fs/cgroup, disabling cgroup datasource."
            );
            self.disable_datasource(Datasource::Cgroup);
        }

        for check in SUBSYSTEM_CHECKS {
            if !self.is_datasource_enabled(check.name) {
                // Already disabled by config, skip check
                continue;
            }

            if !check_subsystem_available(check) {
                eprintln!(
                    "{} subsystem not available ({}), disabling {} datasource.",
                    check.description,
                    check.path,
                    check.name.as_str()
                );
                self.disable_datasource(check.name);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn cgroup_root_availability_requires_v2_and_all_roots() {
        let dir = TempDir::new().unwrap();
        let roots = vec!["system.slice".to_string(), "custom.slice".to_string()];
        assert!(!cgroup_roots_available_at(dir.path(), &roots));

        fs::write(dir.path().join("cgroup.controllers"), "cpu memory io").unwrap();
        fs::create_dir(dir.path().join("system.slice")).unwrap();
        assert!(!cgroup_roots_available_at(dir.path(), &roots));

        fs::create_dir(dir.path().join("custom.slice")).unwrap();
        assert!(cgroup_roots_available_at(dir.path(), &roots));
    }

    #[test]
    fn test_check_path_available_missing_path() {
        let path = Path::new("/nonexistent/path/that/does/not/exist");
        assert!(!check_path_available(path, true));
    }

    #[test]
    fn test_check_path_available_empty_dir() {
        let dir = TempDir::new().unwrap();
        assert!(!check_path_available(dir.path(), true));
    }

    #[test]
    fn test_check_path_available_with_entries() {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("entry"), "data").unwrap();
        assert!(check_path_available(dir.path(), true));
    }

    #[test]
    fn test_check_path_available_no_entries_required() {
        let dir = TempDir::new().unwrap();
        // Should return true even if empty when require_entries is false
        assert!(check_path_available(dir.path(), false));
    }

    #[test]
    fn test_default_config_all_enabled() {
        let config = AppConfig::default();
        assert!(config.is_datasource_enabled(Datasource::Numa));
        assert!(config.is_datasource_enabled(Datasource::Edac));
        assert!(config.is_datasource_enabled(Datasource::Procfs));
        assert!(config.is_datasource_enabled(Datasource::Cgroup));
    }

    #[test]
    fn invalid_cgroup_roots_are_rejected() {
        for root in [
            "",
            "/system.slice",
            "../system.slice",
            "system.slice/../user.slice",
        ] {
            let config = AppConfig {
                cgroup_roots: vec![root.to_string()],
                ..Default::default()
            };
            assert!(matches!(
                config.validate_cgroup_settings(),
                Err(ConfigError::InvalidCgroupRoot(_))
            ));
        }
    }

    #[test]
    fn empty_cgroup_root_list_is_rejected() {
        let config = AppConfig {
            cgroup_roots: Vec::new(),
            ..Default::default()
        };
        assert!(matches!(
            config.validate_cgroup_settings(),
            Err(ConfigError::InvalidCgroupRoot(_))
        ));
    }

    #[test]
    fn zero_cgroup_unit_cap_is_rejected() {
        let config = AppConfig {
            cgroup_max_units: 0,
            ..Default::default()
        };
        assert_eq!(
            config.validate_cgroup_settings(),
            Err(ConfigError::InvalidCgroupMaxUnits)
        );
    }

    #[test]
    fn default_sccache_settings_are_bounded_and_side_effect_free() {
        let config = AppConfig::default();
        assert_eq!(config.sccache_binary, "sccache");
        assert_eq!(config.sccache_server_port, 4226);
        assert_eq!(config.sccache_server_uds, None);
        assert_eq!(config.sccache_timeout_ms, 1_000);
        assert!(!config.sccache_collect_dist_status);
        assert_eq!(config.validate_sccache_settings(), Ok(()));
    }

    #[test]
    fn ipmi_settings_are_bounded() {
        assert!(AppConfig::default().validate_ipmi_settings().is_ok());
        let bad_interval = AppConfig {
            ipmi_interval_seconds: 0,
            ..Default::default()
        };
        assert_eq!(
            bad_interval.validate_ipmi_settings(),
            Err(ConfigError::InvalidIpmiInterval)
        );
        let bad_timeout = AppConfig {
            ipmi_timeout_ms: 120_001,
            ..Default::default()
        };
        assert_eq!(
            bad_timeout.validate_ipmi_settings(),
            Err(ConfigError::InvalidIpmiTimeout)
        );
    }

    #[test]
    fn invalid_systemd_regexes_are_rejected() {
        let include = AppConfig {
            systemd_unit_include: "[".to_string(),
            ..Default::default()
        };
        assert!(matches!(
            include.validate_systemd_settings(),
            Err(ConfigError::InvalidSystemdUnitInclude(_))
        ));

        let exclude = AppConfig {
            systemd_unit_exclude: "[".to_string(),
            ..Default::default()
        };
        assert!(matches!(
            exclude.validate_systemd_settings(),
            Err(ConfigError::InvalidSystemdUnitExclude(_))
        ));
    }

    #[test]
    fn zero_systemd_unit_cap_is_rejected() {
        let config = AppConfig {
            systemd_max_units: 0,
            ..Default::default()
        };
        assert_eq!(
            config.validate_systemd_settings(),
            Err(ConfigError::InvalidSystemdMaxUnits)
        );
    }

    #[test]
    fn systemd_deadline_is_bounded() {
        for timeout in [0, 9, 60_001, u64::MAX] {
            let config = AppConfig {
                systemd_timeout_ms: timeout,
                ..Default::default()
            };
            assert_eq!(
                config.validate_systemd_settings(),
                Err(ConfigError::InvalidSystemdTimeout)
            );
        }
        for timeout in [10, 1000, 60_000] {
            let config = AppConfig {
                systemd_timeout_ms: timeout,
                ..Default::default()
            };
            assert!(config.validate_systemd_settings().is_ok());
        }
    }

    #[test]
    fn default_systemd_filter_matches_node_exporter_baseline() {
        let config = AppConfig::default();
        assert_eq!(config.systemd_unit_include, ".+");
        assert_eq!(
            config.systemd_unit_exclude,
            r".+\.(automount|device|mount|scope|slice)"
        );
        assert_eq!(config.systemd_max_units, 512);
        assert!(!config.systemd_detailed_metrics);
        assert!(config.validate_systemd_settings().is_ok());
    }

    #[test]
    fn network_probe_settings_are_bounded_and_targets_are_unique() {
        let valid = AppConfig {
            probe_targets: vec![ProbeTarget {
                name: "dns".to_string(),
                address: "1.1.1.1".to_string(),
                ping: true,
                traceroute: false,
            }],
            ..Default::default()
        };
        assert_eq!(valid.validate_probe_settings(), Ok(()));

        let duplicate = AppConfig {
            probe_targets: vec![
                ProbeTarget {
                    name: "dns".to_string(),
                    address: "1.1.1.1".to_string(),
                    ping: true,
                    traceroute: false,
                },
                ProbeTarget {
                    name: "dns".to_string(),
                    address: "8.8.8.8".to_string(),
                    ping: true,
                    traceroute: false,
                },
            ],
            ..Default::default()
        };
        assert!(matches!(
            duplicate.validate_probe_settings(),
            Err(ConfigError::InvalidProbeTarget(_))
        ));

        let disabled = AppConfig {
            probe_targets: vec![ProbeTarget {
                name: "dns".to_string(),
                address: "1.1.1.1".to_string(),
                ping: false,
                traceroute: false,
            }],
            ..Default::default()
        };
        assert!(matches!(
            disabled.validate_probe_settings(),
            Err(ConfigError::InvalidProbeTarget(_))
        ));
    }

    #[test]
    fn ntp_and_tailscale_intervals_and_timeouts_are_bounded() {
        let ntp_interval = AppConfig {
            ntp_interval_seconds: 0,
            ..Default::default()
        };
        assert_eq!(
            ntp_interval.validate_ntp_settings(),
            Err(ConfigError::InvalidNtpInterval)
        );

        let ntp = AppConfig {
            ntp_timeout_ms: 9,
            ..Default::default()
        };
        assert_eq!(
            ntp.validate_ntp_settings(),
            Err(ConfigError::InvalidNtpTimeout)
        );

        let tailscale = AppConfig {
            tailscale_interval_seconds: 0,
            ..Default::default()
        };
        assert_eq!(
            tailscale.validate_tailscale_settings(),
            Err(ConfigError::InvalidTailscaleInterval)
        );
    }

    #[test]
    fn plugin_socket_must_be_absolute() {
        let mut invalid = AppConfig {
            plugin_socket: Some("plugins.sock".to_string()),
            push_url: "http://example.invalid/import".to_owned(),
            ..Default::default()
        };
        assert!(matches!(
            invalid.validate(),
            Err(ConfigError::InvalidPluginSocket(_))
        ));

        invalid.plugin_socket = Some("/run/rs-linux-exporter/plugins.sock".to_string());
        assert!(invalid.validate().is_ok());
    }

    #[test]
    fn invalid_sccache_port_is_rejected() {
        let config = AppConfig {
            sccache_server_port: 0,
            ..Default::default()
        };
        assert_eq!(
            config.validate_sccache_settings(),
            Err(ConfigError::InvalidSccachePort)
        );
    }

    #[test]
    fn sccache_uds_must_be_absolute_and_overrides_port_requirement() {
        let invalid = AppConfig {
            sccache_server_port: 0,
            sccache_server_uds: Some("sccache.sock".to_string()),
            ..Default::default()
        };
        assert_eq!(
            invalid.validate_sccache_settings(),
            Err(ConfigError::InvalidSccacheUds("sccache.sock".to_string()))
        );

        let valid = AppConfig {
            sccache_server_port: 0,
            sccache_server_uds: Some("/run/sccache-jan/sccache.sock".to_string()),
            ..Default::default()
        };
        assert_eq!(valid.validate_sccache_settings(), Ok(()));
    }

    #[test]
    fn invalid_sccache_timeouts_are_rejected() {
        for timeout in [0, 9, 60_001, u64::MAX] {
            let config = AppConfig {
                sccache_timeout_ms: timeout,
                ..Default::default()
            };
            assert_eq!(
                config.validate_sccache_settings(),
                Err(ConfigError::InvalidSccacheTimeout)
            );
        }
    }

    #[test]
    fn sccache_binary_must_be_executable() {
        let dir = TempDir::new().unwrap();
        let binary = dir.path().join("sccache-test");
        fs::write(&binary, b"#!/bin/sh\nexit 0\n").unwrap();
        assert!(!executable_file(&binary));
        let mut permissions = fs::metadata(&binary).unwrap().permissions();
        permissions.set_mode(0o755);
        fs::set_permissions(&binary, permissions).unwrap();
        assert!(executable_file(&binary));
    }

    #[test]
    fn test_disable_datasource() {
        let mut config = AppConfig::default();
        assert!(config.is_datasource_enabled(Datasource::Thermal));
        config.disable_datasource(Datasource::Thermal);
        assert!(!config.is_datasource_enabled(Datasource::Thermal));
    }

    #[test]
    fn test_build_disabled_set_from_vec() {
        let mut config = AppConfig {
            disabled_datasources: vec![Datasource::Thermal, Datasource::Numa],
            ..Default::default()
        };
        config.build_disabled_set();
        assert!(!config.is_datasource_enabled(Datasource::Thermal));
        assert!(!config.is_datasource_enabled(Datasource::Numa));
        assert!(config.is_datasource_enabled(Datasource::Procfs));
    }

    #[test]
    fn legacy_cpufreq_datasource_name_remains_accepted() {
        let mut config = toml::from_str::<AppConfig>(r#"disabled_datasources = ["cpufreq"]"#)
            .expect("existing cpufreq spelling must remain valid");
        config.build_disabled_set();
        assert!(!config.is_datasource_enabled(Datasource::CpuFreq));
    }

    #[test]
    fn unknown_config_keys_are_rejected_by_toml() {
        assert!(toml::from_str::<AppConfig>("probe_intervaal_seconds = 5").is_err());
        assert!(
            toml::from_str::<AppConfig>(
                "[[probe_targets]]\nname = \"dns\"\naddress = \"1.1.1.1\"\npign = true"
            )
            .is_err()
        );
    }

    #[test]
    fn unknown_datasource_name_is_rejected_by_toml() {
        let parsed = toml::from_str::<AppConfig>(r#"disabled_datasources = ["theraml"]"#);
        assert!(parsed.is_err());
    }

    #[test]
    fn push_destination_is_required_and_pull_keys_are_rejected() {
        let mut config = AppConfig::default();
        assert_eq!(config.validate(), Err(ConfigError::MissingPushUrl));
        config.push_url = "https://example.invalid/import".to_owned();
        assert!(config.validate().is_ok());
        for obsolete in [
            r#"bind = "127.0.0.1:9100""#,
            r#"allowed_ip = ["127.0.0.1"]"#,
            r#"auth_token = "token""#,
            r#"tls_cert = "cert.pem""#,
            r#"tls_key = "key.pem""#,
            "log_denied_requests = true",
            "log_404_requests = false",
        ] {
            assert!(toml::from_str::<AppConfig>(obsolete).is_err());
        }
    }
}
