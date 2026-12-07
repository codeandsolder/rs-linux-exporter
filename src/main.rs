//! Push-only Linux host telemetry exporter.
//!
//! The binary collects bounded host metrics from procfs, sysfs, system services, and
//! optional external tools and delivers timestamped batches through lurkmoar.

mod collection;
mod collectors;
mod config;
mod datasource_amdgpu;
mod datasource_cgroup;
mod datasource_conntrack;
mod datasource_cpufreq;
mod datasource_dmi;
mod datasource_edac;
mod datasource_filefd;
mod datasource_filesystems;
mod datasource_hwmon;
mod datasource_ipmi;
mod datasource_journal;
mod datasource_kernel_hung;
mod datasource_laptop;
mod datasource_lifecycle;
mod datasource_mdraid;
mod datasource_netdev_sysfs;
mod datasource_nfs;
mod datasource_ntp;
mod datasource_numa;
mod datasource_nvme;
mod datasource_os;
mod datasource_power_supply;
mod datasource_pressure;
mod datasource_probe;
mod datasource_procfs;
mod datasource_rapl;
mod datasource_sccache;
mod datasource_schedstat;
mod datasource_smart;
mod datasource_softnet;
mod datasource_systemd;
mod datasource_tailscale;
mod datasource_thermal;
mod datasource_time;
mod datasource_timex;
mod datasource_uname;
mod datasource_watchdog;
mod datasource_wireless;
mod datasource_zfs;
mod exposition;
mod metric_support;
mod plugin;
mod probe;
mod push;
mod refresh;
mod runtime;
mod subprocess;
mod sysfs;
mod unix_socket;

use crate::config::AppConfig;
use std::sync::OnceLock;
use tokio::runtime::Handle;

static APP_CONFIG: OnceLock<AppConfig> = OnceLock::new();

fn app_config() -> &'static AppConfig {
    APP_CONFIG.get_or_init(AppConfig::load)
}

/// The sole collection worker owns refresh and encoding sequentially.
fn collect_fresh_text(runtime: &Handle) -> Result<String, prometheus::Error> {
    collectors::update_metrics(app_config(), runtime);
    exposition::render_text()
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    runtime::init();
    let config = app_config();
    if let Some(path) = config.plugin_socket.as_deref()
        && let Err(error) = plugin::start_server(std::path::Path::new(path))
    {
        eprintln!("Failed to start plugin socket: {error}");
        std::process::exit(78);
    }
    let failure = push::start(config, Handle::current())?;
    runtime::notify_ready()?;
    if runtime::debug_enabled() {
        eprintln!("Debug logging enabled.");
    }
    let error = failure
        .await
        .map_err(|_| std::io::Error::other("metrics collection worker stopped unexpectedly"))?;
    Err(error.into())
}
