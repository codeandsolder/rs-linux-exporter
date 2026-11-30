use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::{RegisterMetricResultExt, prometheus_u64};
use crate::runtime::debug_enabled;
use futures_util::stream::{self, Stream, StreamExt};
use prometheus::{CounterVec, Gauge, GaugeVec};
use regex::Regex;
use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::time::{Instant, timeout_at};
use zbus_systemd::systemd1::{
    ManagerProxy, MountProxy, ServiceProxy, SocketProxy, TimerProxy, UnitProxy,
};
use zbus_systemd::zbus::proxy::CacheProperties;
use zbus_systemd::zbus::{self, Connection, OwnedObjectPath};

const PROPERTY_WORKERS: usize = 16;
const KNOWN_ACTIVE_STATES: &[&str] =
    &["active", "activating", "deactivating", "inactive", "failed"];

type RawUnit = (
    String,
    String,
    String,
    String,
    String,
    String,
    OwnedObjectPath,
    u32,
    String,
    OwnedObjectPath,
);

#[derive(Debug, Clone, PartialEq, Eq)]
struct UnitInfo {
    name: String,
    active_state: String,
    unit_class: String,
    state_type: String,
    path: OwnedObjectPath,
}

#[derive(Debug, Default)]
struct Snapshot {
    version: String,
    virtualization: String,
    system_state: String,
    units: Vec<UnitInfo>,
    services: Vec<ServiceStatus>,
    service_runtime: Vec<ServiceRuntime>,
    timers: Vec<TimerDetails>,
    sockets: Vec<SocketDetails>,
}

#[derive(Debug, Default)]
struct ServiceStatus {
    name: String,
    restarts: Option<u64>,
    service_type: Option<String>,
}

#[derive(Debug, Default)]
struct MountStatus {
    name: String,
    mount_type: Option<String>,
}

#[derive(Debug, Default)]
struct ServiceRuntime {
    name: String,
    start_time_seconds: Option<f64>,
    tasks_current: Option<u64>,
    tasks_max: Option<u64>,
}

#[derive(Debug, Default)]
struct TimerDetails {
    name: String,
    last_trigger_seconds: Option<f64>,
}

#[derive(Debug, Default)]
struct SocketDetails {
    name: String,
    accepted: Option<u64>,
    current: Option<u64>,
    refused: Option<u64>,
}

struct SystemdMetrics {
    unit_state: GaugeVec,
    units: GaugeVec,
    system_running: Gauge,
    version: GaugeVec,
    virtualization_info: GaugeVec,
    service_restarts: CounterVec,
    unit_start_time_seconds: GaugeVec,
    service_tasks_current: GaugeVec,
    service_tasks_max: GaugeVec,
    timer_last_trigger_seconds: GaugeVec,
    socket_accepted_connections: CounterVec,
    socket_current_connections: GaugeVec,
    socket_refused_connections: CounterVec,
}

impl SystemdMetrics {
    fn new() -> Self {
        Self {
            unit_state: prometheus::register_gauge_vec!(
                "systemd_unit_state",
                "Systemd unit state (1 for the current state).",
                &["name", "state", "type"]
            )
            .or_exit("systemd_unit_state"),
            units: prometheus::register_gauge_vec!(
                "systemd_units",
                "Number of systemd units by active state.",
                &["state"]
            )
            .or_exit("systemd_units"),
            system_running: prometheus::register_gauge!(
                "systemd_system_running",
                "Whether systemd reports the system state as running (1 = running)."
            )
            .or_exit("systemd_system_running"),
            version: prometheus::register_gauge_vec!(
                "systemd_version",
                "Detected systemd version; sample value is the numeric systemd version.",
                &["version"]
            )
            .or_exit("systemd_version"),
            virtualization_info: prometheus::register_gauge_vec!(
                "systemd_virtualization_info",
                "Systemd-detected virtualization technology.",
                &["virtualization_type"]
            )
            .or_exit("systemd_virtualization_info"),
            service_restarts: prometheus::register_counter_vec!(
                "systemd_service_restart_total",
                "Service unit count of automatic restart triggers.",
                &["name"]
            )
            .or_exit("systemd_service_restart_total"),
            unit_start_time_seconds: prometheus::register_gauge_vec!(
                "systemd_unit_start_time_seconds",
                "Start time of a service unit since the Unix epoch in seconds.",
                &["name"]
            )
            .or_exit("systemd_unit_start_time_seconds"),
            service_tasks_current: prometheus::register_gauge_vec!(
                "systemd_unit_tasks_current",
                "Current number of tasks in a systemd service when known.",
                &["name"]
            )
            .or_exit("systemd_unit_tasks_current"),
            service_tasks_max: prometheus::register_gauge_vec!(
                "systemd_unit_tasks_max",
                "Configured task limit for a systemd service when finite/known.",
                &["name"]
            )
            .or_exit("systemd_unit_tasks_max"),
            timer_last_trigger_seconds: prometheus::register_gauge_vec!(
                "systemd_timer_last_trigger_seconds",
                "Seconds since the Unix epoch of the last systemd timer trigger.",
                &["name"]
            )
            .or_exit("systemd_timer_last_trigger_seconds"),
            socket_accepted_connections: prometheus::register_counter_vec!(
                "systemd_socket_accepted_connections_total",
                "Total number of accepted socket connections.",
                &["name"]
            )
            .or_exit("systemd_socket_accepted_connections_total"),
            socket_current_connections: prometheus::register_gauge_vec!(
                "systemd_socket_current_connections",
                "Current number of socket connections.",
                &["name"]
            )
            .or_exit("systemd_socket_current_connections"),
            socket_refused_connections: prometheus::register_counter_vec!(
                "systemd_socket_refused_connections_total",
                "Total number of refused socket connections.",
                &["name"]
            )
            .or_exit("systemd_socket_refused_connections_total"),
        }
    }

    fn clear_dynamic(&self) {
        self.unit_state.reset();
        self.units.reset();
        self.version.reset();
        self.virtualization_info.reset();
        self.service_restarts.reset();
        self.unit_start_time_seconds.reset();
        self.service_tasks_current.reset();
        self.service_tasks_max.reset();
        self.timer_last_trigger_seconds.reset();
        self.socket_accepted_connections.reset();
        self.socket_current_connections.reset();
        self.socket_refused_connections.reset();
    }

    fn mark_unavailable(&self) {
        self.clear_dynamic();
        self.system_running.set(f64::NAN);
    }

    fn apply(&self, snapshot: &Snapshot) {
        self.clear_dynamic();
        self.system_running
            .set(if snapshot.system_state == "running" {
                1.0
            } else {
                0.0
            });
        self.version
            .with_label_values(&[&snapshot.version])
            .set(systemd_version_value(&snapshot.version));
        self.virtualization_info
            .with_label_values(&[virtualization_label(&snapshot.virtualization)])
            .set(1.0);

        let mut state_counts = KNOWN_ACTIVE_STATES
            .iter()
            .map(|state| ((*state).to_string(), 0_u64))
            .collect::<BTreeMap<_, _>>();
        for unit in &snapshot.units {
            *state_counts.entry(unit.active_state.clone()).or_default() += 1;
            for state in KNOWN_ACTIVE_STATES {
                self.unit_state
                    .with_label_values(&[unit.name.as_str(), state, unit.state_type.as_str()])
                    .set(if unit.active_state == *state {
                        1.0
                    } else {
                        0.0
                    });
            }
            if !KNOWN_ACTIVE_STATES.contains(&unit.active_state.as_str()) {
                self.unit_state
                    .with_label_values(&[
                        unit.name.as_str(),
                        unit.active_state.as_str(),
                        unit.state_type.as_str(),
                    ])
                    .set(1.0);
            }
        }
        for (state, count) in state_counts {
            self.units
                .with_label_values(&[state.as_str()])
                .set(prometheus_u64(count));
        }

        for status in &snapshot.services {
            if let Some(value) = status.restarts {
                self.service_restarts
                    .with_label_values(&[&status.name])
                    .inc_by(prometheus_u64(value));
            }
        }
        for detail in &snapshot.service_runtime {
            if let Some(value) = detail.start_time_seconds {
                self.unit_start_time_seconds
                    .with_label_values(&[&detail.name])
                    .set(value);
            }
            if let Some(value) = detail.tasks_current {
                self.service_tasks_current
                    .with_label_values(&[&detail.name])
                    .set(prometheus_u64(value));
            }
            if let Some(value) = detail.tasks_max {
                self.service_tasks_max
                    .with_label_values(&[&detail.name])
                    .set(prometheus_u64(value));
            }
        }
        for detail in &snapshot.timers {
            if let Some(value) = detail.last_trigger_seconds {
                self.timer_last_trigger_seconds
                    .with_label_values(&[&detail.name])
                    .set(value);
            }
        }
        for detail in &snapshot.sockets {
            if let Some(value) = detail.accepted {
                self.socket_accepted_connections
                    .with_label_values(&[&detail.name])
                    .inc_by(prometheus_u64(value));
            }
            if let Some(value) = detail.current {
                self.socket_current_connections
                    .with_label_values(&[&detail.name])
                    .set(prometheus_u64(value));
            }
            if let Some(value) = detail.refused {
                self.socket_refused_connections
                    .with_label_values(&[&detail.name])
                    .inc_by(prometheus_u64(value));
            }
        }
    }
}

static SYSTEMD_METRICS: OnceLock<SystemdMetrics> = OnceLock::new();

fn metrics() -> &'static SystemdMetrics {
    SYSTEMD_METRICS.get_or_init(SystemdMetrics::new)
}

fn unit_class(name: &str) -> &str {
    name.rsplit_once('.')
        .map_or("unknown", |(_, suffix)| suffix)
}

fn known_u64(value: u64) -> Option<u64> {
    (value != u64::MAX).then_some(value)
}

fn usec_to_seconds(value: u64) -> Option<f64> {
    (value != u64::MAX).then_some(prometheus_u64(value) / 1_000_000.0)
}

fn systemd_version_value(version: &str) -> f64 {
    let Ok(regex) = Regex::new(r"[0-9]{3,}(?:\.[0-9]+)?") else {
        return 0.0;
    };
    regex
        .find(version)
        .and_then(|matched| matched.as_str().parse::<f64>().ok())
        .unwrap_or(0.0)
}

const fn virtualization_label(value: &str) -> &str {
    if value.is_empty() { "none" } else { value }
}

fn compile_filter(pattern: &str) -> Result<Regex, regex::Error> {
    Regex::new(&format!(r"^(?:{pattern})$"))
}

fn filter_units(
    raw: Vec<RawUnit>,
    include: &Regex,
    exclude: &Regex,
    max_units: usize,
) -> Result<Vec<UnitInfo>, String> {
    let mut units = raw
        .into_iter()
        .filter(|unit| {
            unit.2 == "loaded" && include.is_match(&unit.0) && !exclude.is_match(&unit.0)
        })
        .map(|unit| UnitInfo {
            unit_class: unit_class(&unit.0).to_string(),
            state_type: String::new(),
            name: unit.0,
            active_state: unit.3,
            path: unit.6,
        })
        .collect::<Vec<_>>();
    units.sort_unstable_by(|a, b| a.name.cmp(&b.name));
    if units.len() > max_units {
        return Err(format!(
            "systemd matched {} loaded units, exceeding systemd_max_units={max_units}",
            units.len()
        ));
    }
    Ok(units)
}

fn optional_property_error(error: &zbus::Error) -> bool {
    match error {
        zbus::Error::FDO(error) => matches!(
            error.as_ref(),
            zbus::fdo::Error::UnknownObject(_)
                | zbus::fdo::Error::UnknownInterface(_)
                | zbus::fdo::Error::UnknownProperty(_)
        ),
        zbus::Error::MethodError(name, _, _) => matches!(
            name.as_str(),
            "org.freedesktop.systemd1.NoSuchUnit"
                | "org.freedesktop.DBus.Error.UnknownObject"
                | "org.freedesktop.DBus.Error.UnknownInterface"
                | "org.freedesktop.DBus.Error.UnknownProperty"
        ),
        _ => false,
    }
}

fn read_property<T>(
    result: Result<T, zbus::Error>,
    report: &mut CollectionReport,
    unit: &str,
    property: &str,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) if optional_property_error(&error) => None,
        Err(error) => {
            report.record_error();
            if debug_enabled() {
                eprintln!("systemd: property collection failed: {unit}.{property}: {error}");
            }
            None
        }
    }
}

async fn service_proxy<'a>(
    conn: &'a Connection,
    unit: &UnitInfo,
) -> Result<ServiceProxy<'a>, zbus::Error> {
    ServiceProxy::builder(conn)
        .path(unit.path.clone())
        .cache_properties(CacheProperties::No)
        .build()
        .await
}

async fn build_service_status(
    conn: Connection,
    unit: UnitInfo,
) -> Result<(ServiceStatus, CollectionReport), zbus::Error> {
    let proxy = service_proxy(&conn, &unit).await?;
    let mut report = CollectionReport::success();
    let (restarts, service_type) = tokio::join!(proxy.n_restarts(), proxy.type_property());
    let restarts = read_property(restarts, &mut report, &unit.name, "NRestarts").map(u64::from);
    let service_type = read_property(service_type, &mut report, &unit.name, "Type");
    Ok((
        ServiceStatus {
            name: unit.name,
            restarts,
            service_type,
        },
        report,
    ))
}

async fn build_mount_status(
    conn: Connection,
    unit: UnitInfo,
) -> Result<(MountStatus, CollectionReport), zbus::Error> {
    let proxy = MountProxy::builder(&conn)
        .path(unit.path.clone())
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let mut report = CollectionReport::success();
    let mount_type = read_property(proxy.type_property().await, &mut report, &unit.name, "Type");
    Ok((
        MountStatus {
            name: unit.name,
            mount_type,
        },
        report,
    ))
}

async fn build_service_runtime(
    conn: Connection,
    unit: UnitInfo,
) -> Result<(ServiceRuntime, CollectionReport), zbus::Error> {
    let proxy = service_proxy(&conn, &unit).await?;
    let base = UnitProxy::builder(&conn)
        .path(unit.path.clone())
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let mut report = CollectionReport::success();
    let (start, current, max) = tokio::join!(
        base.active_enter_timestamp(),
        proxy.tasks_current(),
        proxy.tasks_max(),
    );
    let start_time_seconds = read_property(start, &mut report, &unit.name, "ActiveEnterTimestamp")
        .and_then(usec_to_seconds);
    let tasks_current =
        read_property(current, &mut report, &unit.name, "TasksCurrent").and_then(known_u64);
    let tasks_max = read_property(max, &mut report, &unit.name, "TasksMax").and_then(known_u64);
    Ok((
        ServiceRuntime {
            name: unit.name,
            start_time_seconds,
            tasks_current,
            tasks_max,
        },
        report,
    ))
}

async fn build_timer_detail(
    conn: Connection,
    unit: UnitInfo,
) -> Result<(TimerDetails, CollectionReport), zbus::Error> {
    let proxy = TimerProxy::builder(&conn)
        .path(unit.path.clone())
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let mut report = CollectionReport::success();
    let last_trigger_seconds = read_property(
        proxy.last_trigger_u_sec().await,
        &mut report,
        &unit.name,
        "LastTriggerUSec",
    )
    .and_then(usec_to_seconds);
    Ok((
        TimerDetails {
            name: unit.name,
            last_trigger_seconds,
        },
        report,
    ))
}

async fn build_socket_detail(
    conn: Connection,
    unit: UnitInfo,
) -> Result<(SocketDetails, CollectionReport), zbus::Error> {
    let proxy = SocketProxy::builder(&conn)
        .path(unit.path.clone())
        .cache_properties(CacheProperties::No)
        .build()
        .await?;
    let mut report = CollectionReport::success();
    let (accepted, current, refused) =
        tokio::join!(proxy.n_accepted(), proxy.n_connections(), proxy.n_refused(),);
    let accepted = read_property(accepted, &mut report, &unit.name, "NAccepted").map(u64::from);
    let current = read_property(current, &mut report, &unit.name, "NConnections").map(u64::from);
    let refused = read_property(refused, &mut report, &unit.name, "NRefused").map(u64::from);
    Ok((
        SocketDetails {
            name: unit.name,
            accepted,
            current,
            refused,
        },
        report,
    ))
}

async fn parallel_collect<T, F, Fut>(
    conn: &Connection,
    units: &[UnitInfo],
    collect: F,
    deadline: Instant,
) -> (Vec<T>, CollectionReport)
where
    F: Fn(Connection, UnitInfo) -> Fut + Copy,
    Fut: Future<Output = Result<(T, CollectionReport), zbus::Error>>,
{
    if units.is_empty() {
        return (Vec::new(), CollectionReport::success());
    }

    let workers = PROPERTY_WORKERS.min(units.len());
    let outcomes = stream::iter(units.iter().cloned().map(|unit| {
        let conn = conn.clone();
        async move {
            let name = unit.name.clone();
            (name, collect(conn, unit).await)
        }
    }))
    .buffer_unordered(workers);

    collect_outcomes(outcomes, units.len(), deadline).await
}

async fn collect_outcomes<T>(
    outcomes: impl Stream<Item = (String, Result<(T, CollectionReport), zbus::Error>)>,
    expected: usize,
    deadline: Instant,
) -> (Vec<T>, CollectionReport) {
    let mut outcomes = std::pin::pin!(outcomes);
    let mut output = Vec::with_capacity(expected);
    let mut report = CollectionReport::success();
    for _ in 0..expected {
        if Instant::now() >= deadline {
            report.record_error();
            break;
        }
        match timeout_at(deadline, outcomes.next()).await {
            Ok(Some((_, Ok((value, result_report))))) => {
                output.push(value);
                report.merge(result_report);
            }
            Ok(Some((_, Err(error)))) if optional_property_error(&error) => {}
            Ok(Some((name, Err(error)))) => {
                report.record_error();
                if debug_enabled() {
                    eprintln!("systemd: property collection failed: {name}: {error}");
                }
            }
            Ok(None) | Err(_) => {
                report.record_error();
                break;
            }
        }
    }
    (output, report)
}

struct UnitGroups {
    services: Vec<UnitInfo>,
    mounts: Vec<UnitInfo>,
    timers: Vec<UnitInfo>,
    sockets: Vec<UnitInfo>,
}

impl UnitGroups {
    fn from_units(units: &[UnitInfo]) -> Self {
        let by_class = |class: &str| {
            units
                .iter()
                .filter(|unit| unit.unit_class == class)
                .cloned()
                .collect::<Vec<_>>()
        };
        Self {
            services: by_class("service"),
            mounts: by_class("mount"),
            timers: by_class("timer"),
            sockets: by_class("socket"),
        }
    }
}

async fn collect_unit_types(
    conn: &Connection,
    units: &mut [UnitInfo],
    groups: &UnitGroups,
    deadline: Instant,
) -> (Vec<ServiceStatus>, CollectionReport) {
    let (services, mut report) =
        parallel_collect(conn, &groups.services, build_service_status, deadline).await;
    let (mounts, mount_report) =
        parallel_collect(conn, &groups.mounts, build_mount_status, deadline).await;
    report.merge(mount_report);

    let mut state_types = services
        .iter()
        .filter_map(|status| {
            status
                .service_type
                .as_deref()
                .map(|kind| (status.name.as_str(), kind))
        })
        .collect::<HashMap<_, _>>();
    state_types.extend(mounts.iter().filter_map(|status| {
        status
            .mount_type
            .as_deref()
            .map(|kind| (status.name.as_str(), kind))
    }));
    for unit in units {
        if let Some(kind) = state_types.get(unit.name.as_str()) {
            unit.state_type = (*kind).to_string();
        }
    }
    (services, report)
}

async fn collect_base(config: &AppConfig) -> Result<(Connection, Snapshot), String> {
    let include = compile_filter(&config.systemd_unit_include)
        .map_err(|error| format!("invalid systemd include regex: {error}"))?;
    let exclude = compile_filter(&config.systemd_unit_exclude)
        .map_err(|error| format!("invalid systemd exclude regex: {error}"))?;
    let conn = zbus::connection::Builder::system()
        .method_timeout(Duration::from_millis(config.systemd_timeout_ms.min(250)))
        .build()
        .await
        .map_err(|error| format!("connect system bus: {error}"))?;
    let manager = ManagerProxy::builder(&conn)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(|error| format!("create systemd manager proxy: {error}"))?;

    let version = manager
        .version()
        .await
        .map_err(|error| format!("read systemd version: {error}"))?;
    let virtualization = manager
        .virtualization()
        .await
        .map_err(|error| format!("read systemd virtualization: {error}"))?;
    let system_state = manager
        .system_state()
        .await
        .map_err(|error| format!("read systemd system state: {error}"))?;
    let raw: Vec<RawUnit> = manager
        .list_units()
        .await
        .map_err(|error| format!("ListUnits: {error}"))?;
    let units = filter_units(raw, &include, &exclude, config.systemd_max_units)?;
    drop(manager);
    Ok((
        conn,
        Snapshot {
            version,
            virtualization,
            system_state,
            units,
            ..Snapshot::default()
        },
    ))
}

async fn collect_snapshot_async(
    config: &AppConfig,
) -> Result<(Snapshot, CollectionReport), String> {
    let deadline = Instant::now() + Duration::from_millis(config.systemd_timeout_ms);
    let (conn, mut snapshot) = timeout_at(deadline, collect_base(config))
        .await
        .map_err(|_| "systemd base collection deadline exceeded".to_owned())??;
    let units = &mut snapshot.units;
    let groups = UnitGroups::from_units(units);
    let (services, mut report) = collect_unit_types(&conn, units, &groups, deadline).await;

    let (timers, timer_report) =
        parallel_collect(&conn, &groups.timers, build_timer_detail, deadline).await;
    let (sockets, socket_report) =
        parallel_collect(&conn, &groups.sockets, build_socket_detail, deadline).await;
    report.merge(timer_report);
    report.merge(socket_report);

    let service_runtime = if config.systemd_detailed_metrics {
        let (details, detail_report) =
            parallel_collect(&conn, &groups.services, build_service_runtime, deadline).await;
        report.merge(detail_report);
        details
    } else {
        Vec::new()
    };

    snapshot.services = services;
    snapshot.service_runtime = service_runtime;
    snapshot.timers = timers;
    snapshot.sockets = sockets;
    Ok((snapshot, report))
}

pub fn update_metrics(config: &AppConfig, runtime: &Handle) -> CollectionReport {
    match runtime.block_on(collect_snapshot_async(config)) {
        Ok((snapshot, report)) => {
            metrics().apply(&snapshot);
            report
        }
        Err(error) => {
            if debug_enabled() {
                eprintln!("systemd: collection failed: {error}");
            }
            metrics().mark_unavailable();
            CollectionReport::error()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        KNOWN_ACTIVE_STATES, RawUnit, Snapshot, UnitInfo, compile_filter, filter_units, known_u64,
        metrics, systemd_version_value, unit_class, usec_to_seconds, virtualization_label,
    };
    use zbus_systemd::zbus::OwnedObjectPath;

    fn raw_unit(name: &str, load: &str, state: &str) -> RawUnit {
        (
            name.to_string(),
            "desc".to_string(),
            load.to_string(),
            state.to_string(),
            "running".to_string(),
            String::new(),
            OwnedObjectPath::try_from("/org/freedesktop/systemd1/unit/test_2eservice").unwrap(),
            0,
            String::new(),
            OwnedObjectPath::try_from("/").unwrap(),
        )
    }

    #[test]
    fn optional_property_errors_require_a_typed_error_name() {
        use super::{read_property, zbus};
        let mut report = crate::collection::CollectionReport::success();
        let missing = zbus::Error::FDO(Box::new(zbus::fdo::Error::UnknownProperty(
            "missing".to_owned(),
        )));
        assert_eq!(
            read_property::<u32>(Err(missing), &mut report, "unit", "property"),
            None
        );
        assert!(report.is_success());
        let failure =
            zbus::Error::Failure("UnknownProperty mentioned in unrelated failure".to_owned());
        assert_eq!(
            read_property::<u32>(Err(failure), &mut report, "unit", "property"),
            None
        );
        assert_eq!(report.error_count(), 1);
        assert_eq!(
            read_property(Ok(7), &mut report, "unit", "property"),
            Some(7)
        );
        assert_eq!(report.error_count(), 1);
    }

    #[tokio::test]
    async fn detail_deadline_keeps_completed_results_and_marks_missing_work() {
        use super::{CollectionReport, Duration, Instant, collect_outcomes};
        use futures_util::stream::{self, StreamExt};
        let completed = stream::iter([
            ("ready".to_owned(), Ok((7, CollectionReport::success()))),
            ("partial".to_owned(), Ok((8, CollectionReport::error()))),
        ]);
        let deadline = Instant::now() + Duration::from_millis(100);
        let (values, report) =
            collect_outcomes(completed.chain(stream::pending()), 3, deadline).await;
        assert_eq!(values, vec![7, 8]);
        assert_eq!(report.error_count(), 2);

        let complete = stream::iter([("ready".to_owned(), Ok((9, CollectionReport::success())))]);
        let (values, report) =
            collect_outcomes(complete, 1, Instant::now() + Duration::from_secs(1)).await;
        assert_eq!(values, vec![9]);
        assert!(report.is_success());
    }

    #[test]
    fn unit_class_uses_suffix() {
        assert_eq!(unit_class("sshd.service"), "service");
        assert_eq!(unit_class("foo.timer"), "timer");
        assert_eq!(unit_class("unexpected"), "unknown");
    }

    #[test]
    fn systemd_unknown_sentinels_are_not_exported() {
        assert_eq!(known_u64(u64::MAX), None);
        assert_eq!(known_u64(42), Some(42));
        assert_eq!(usec_to_seconds(0), Some(0.0));
        assert_eq!(usec_to_seconds(u64::MAX), None);
        assert_eq!(usec_to_seconds(2_500_000), Some(2.5));
    }

    #[test]
    fn default_style_filter_excludes_noisy_and_unloaded_units() {
        let include = compile_filter(r".+").unwrap();
        let exclude = compile_filter(r".+\.(automount|device|mount|scope|slice)").unwrap();
        let units = vec![
            raw_unit("a.service", "loaded", "active"),
            raw_unit("b.timer", "loaded", "inactive"),
            raw_unit("dev-sda.device", "loaded", "active"),
            raw_unit("system.slice", "loaded", "active"),
            raw_unit("missing.service", "not-found", "inactive"),
        ];
        let filtered = filter_units(units, &include, &exclude, 10).unwrap();
        assert_eq!(
            filtered
                .iter()
                .map(|unit| unit.name.as_str())
                .collect::<Vec<_>>(),
            vec!["a.service", "b.timer"]
        );
    }

    #[test]
    fn filter_patterns_are_anchored_like_node_exporter() {
        let include = compile_filter("foo").unwrap();
        assert!(include.is_match("foo"));
        assert!(!include.is_match("foo.service"));
        assert!(!include.is_match("prefix-foo"));
    }

    #[test]
    fn unit_cap_fails_before_exporting_partial_set() {
        let include = compile_filter(r".+").unwrap();
        let exclude = compile_filter(r"$^").unwrap();
        let error = filter_units(
            vec![
                raw_unit("a.service", "loaded", "active"),
                raw_unit("b.service", "loaded", "active"),
            ],
            &include,
            &exclude,
            1,
        )
        .unwrap_err();
        assert!(error.contains("systemd_max_units=1"));
    }

    #[test]
    fn unavailable_collection_removes_stale_systemd_series() {
        let snapshot = Snapshot {
            version: "262-test".to_string(),
            virtualization: String::new(),
            system_state: "running".to_string(),
            units: vec![UnitInfo {
                name: "example.service".to_string(),
                active_state: "active".to_string(),
                unit_class: "service".to_string(),
                state_type: "simple".to_string(),
                path: OwnedObjectPath::try_from("/org/freedesktop/systemd1/unit/example_2eservice")
                    .unwrap(),
            }],
            ..Snapshot::default()
        };
        let metrics = metrics();
        metrics.apply(&snapshot);
        let series_count = |families: Vec<prometheus::proto::MetricFamily>| {
            families
                .iter()
                .map(|family| family.get_metric().len())
                .sum::<usize>()
        };
        assert_eq!(
            series_count(prometheus::core::Collector::collect(&metrics.unit_state)),
            KNOWN_ACTIVE_STATES.len()
        );
        assert_eq!(
            series_count(prometheus::core::Collector::collect(&metrics.version)),
            1
        );
        assert_eq!(
            series_count(prometheus::core::Collector::collect(
                &metrics.virtualization_info
            )),
            1
        );
        assert_eq!(metrics.system_running.get(), 1.0);

        metrics.mark_unavailable();
        assert_eq!(
            series_count(prometheus::core::Collector::collect(&metrics.unit_state)),
            0
        );
        assert_eq!(
            series_count(prometheus::core::Collector::collect(&metrics.version)),
            0
        );
        assert_eq!(
            series_count(prometheus::core::Collector::collect(
                &metrics.virtualization_info
            )),
            0
        );
        assert!(metrics.system_running.get().is_nan());
    }

    #[test]
    fn active_state_catalog_matches_node_exporter_baseline() {
        assert_eq!(
            KNOWN_ACTIVE_STATES,
            &["active", "activating", "deactivating", "inactive", "failed"]
        );
    }

    #[test]
    fn version_and_virtualization_match_node_exporter_semantics() {
        assert_eq!(systemd_version_value("262-1-arch"), 262.0);
        assert_eq!(systemd_version_value("255.4 (255.4-1)"), 255.4);
        assert_eq!(systemd_version_value("unknown"), 0.0);
        assert_eq!(virtualization_label(""), "none");
        assert_eq!(virtualization_label("kvm"), "kvm");
    }
}
