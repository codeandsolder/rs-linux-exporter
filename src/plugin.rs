use prometheus::proto::{Counter, Gauge, LabelPair, Metric, MetricFamily, MetricType, Untyped};
use rustix::fs::{FlockOperation, Mode, OFlags, flock, open};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const PROTOCOL_VERSION: u32 = 2;
const MAX_MESSAGE_BYTES: usize = 1 << 20;
const MAX_PLUGINS: usize = 64;
const MAX_METRICS_PER_PLUGIN: usize = 256;
const MAX_SAMPLES_PER_METRIC: usize = 4_096;
const MAX_LABELS_PER_SAMPLE: usize = 16;
const MAX_TTL_SECONDS: u64 = 3_600;
const MESSAGE_TIMEOUT: Duration = Duration::from_secs(2);
const EXPIRED_HEALTH_RETENTION: Duration = Duration::from_secs(3_600);

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum PluginMetricType {
    Counter,
    Gauge,
    Untyped,
}

#[derive(Clone, Debug, Deserialize)]
struct PluginSample {
    #[serde(default)]
    labels: BTreeMap<String, String>,
    value: f64,
}

#[derive(Clone, Debug, Deserialize)]
struct PluginMetric {
    name: String,
    #[serde(default)]
    help: String,
    #[serde(rename = "type")]
    metric_type: PluginMetricType,
    samples: Vec<PluginSample>,
}

#[derive(Clone, Debug, Deserialize)]
struct PluginSnapshot {
    version: u32,
    plugin: String,
    ttl_seconds: u64,
    metrics: Vec<PluginMetric>,
}

#[derive(Serialize)]
struct Ack<'a> {
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a str>,
}

#[derive(Clone)]
struct StoredSnapshot {
    received: Instant,
    ttl: Duration,
    families: Option<Arc<[MetricFamily]>>,
}

impl StoredSnapshot {
    fn age(&self, now: Instant) -> Duration {
        now.saturating_duration_since(self.received)
    }

    fn is_valid(&self, now: Instant) -> bool {
        self.age(now) < self.ttl
    }
}

#[derive(Default)]
struct SnapshotStore {
    entries: HashMap<String, StoredSnapshot>,
}

impl SnapshotStore {
    fn expire(&mut self, now: Instant) {
        self.entries.retain(|_, entry| {
            let age = entry.age(now);
            if age >= entry.ttl {
                entry.families = None;
            }
            age < entry.ttl + EXPIRED_HEALTH_RETENTION
        });
    }

    fn insert(
        &mut self,
        plugin: String,
        ttl: Duration,
        families: Arc<[MetricFamily]>,
        now: Instant,
    ) -> Result<(), String> {
        self.expire(now);
        if !self.entries.contains_key(&plugin) && self.entries.len() >= MAX_PLUGINS {
            // Reclaim expired health records, never evict a valid publisher.
            let oldest = self
                .entries
                .iter()
                .filter(|(_, entry)| !entry.is_valid(now))
                .min_by(|(left_name, left), (right_name, right)| {
                    (left.received, left_name).cmp(&(right.received, right_name))
                })
                .map(|(name, _)| name.clone());
            let Some(oldest) = oldest else {
                return Err(format!(
                    "plugin limit of {MAX_PLUGINS} active publishers reached"
                ));
            };
            let _expired = self.entries.remove(&oldest);
        }
        let _previous = self.entries.insert(
            plugin,
            StoredSnapshot {
                received: now,
                ttl,
                families: Some(families),
            },
        );
        Ok(())
    }
}

static SNAPSHOTS: OnceLock<Mutex<SnapshotStore>> = OnceLock::new();

fn snapshots() -> &'static Mutex<SnapshotStore> {
    SNAPSHOTS.get_or_init(|| Mutex::new(SnapshotStore::default()))
}

fn valid_name(value: &str) -> bool {
    let mut chars = value.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

fn validate_metric(metric: &PluginMetric) -> Result<(), String> {
    if !valid_name(&metric.name) {
        return Err(format!("invalid metric name {:?}", metric.name));
    }
    if metric.help.contains('\n') || metric.help.contains('\r') {
        return Err(format!("metric {:?} help contains a newline", metric.name));
    }
    if metric.samples.len() > MAX_SAMPLES_PER_METRIC {
        return Err(format!(
            "metric {:?} has too many samples ({})",
            metric.name,
            metric.samples.len()
        ));
    }
    let mut label_names: Option<Vec<&str>> = None;
    let mut identities = HashSet::new();
    for sample in &metric.samples {
        if sample.labels.len() > MAX_LABELS_PER_SAMPLE {
            return Err(format!(
                "metric {:?} sample has too many labels",
                metric.name
            ));
        }
        if !sample.value.is_finite() {
            return Err(format!(
                "metric {:?} sample value is not finite",
                metric.name
            ));
        }
        if metric.metric_type == PluginMetricType::Counter && sample.value < 0.0 {
            return Err(format!("counter {:?} has a negative sample", metric.name));
        }
        for label in sample.labels.keys() {
            if !valid_name(label)
                || label.starts_with("__")
                || matches!(label.as_str(), "_name_" | "_value_")
            {
                return Err(format!(
                    "metric {:?} has invalid label {label:?}",
                    metric.name
                ));
            }
        }
        let current_names: Vec<_> = sample.labels.keys().map(String::as_str).collect();
        if label_names
            .as_ref()
            .is_some_and(|names| *names != current_names)
        {
            return Err(format!(
                "metric {:?} samples do not use one stable label schema",
                metric.name
            ));
        }
        if label_names.is_none() {
            label_names = Some(current_names);
        }
        let identity: Vec<_> = sample
            .labels
            .iter()
            .map(|(name, value)| (name.as_str(), value.as_str()))
            .collect();
        if !identities.insert(identity) {
            return Err(format!(
                "metric {:?} has a duplicate label set",
                metric.name
            ));
        }
    }
    Ok(())
}

fn validate_snapshot(snapshot: &PluginSnapshot) -> Result<(), String> {
    if snapshot.version != PROTOCOL_VERSION {
        return Err(format!(
            "unsupported plugin protocol version {}, expected {PROTOCOL_VERSION}",
            snapshot.version
        ));
    }
    if !valid_name(&snapshot.plugin) {
        return Err(format!("invalid plugin name {:?}", snapshot.plugin));
    }
    if snapshot.ttl_seconds == 0 || snapshot.ttl_seconds > MAX_TTL_SECONDS {
        return Err(format!(
            "ttl_seconds must be between 1 and {MAX_TTL_SECONDS}"
        ));
    }
    if snapshot.metrics.len() > MAX_METRICS_PER_PLUGIN {
        return Err(format!(
            "plugin {:?} has too many metrics ({})",
            snapshot.plugin,
            snapshot.metrics.len()
        ));
    }
    let mut names = HashSet::new();
    for metric in &snapshot.metrics {
        if !names.insert(metric.name.as_str()) {
            return Err(format!("duplicate metric name {:?}", metric.name));
        }
        validate_metric(metric)?;
    }
    Ok(())
}

fn store_snapshot(snapshot: PluginSnapshot) -> Result<(), String> {
    validate_snapshot(&snapshot)?;
    let families = snapshot
        .metrics
        .iter()
        .filter_map(|metric| metric_family(&snapshot.plugin, metric))
        .collect::<Arc<[_]>>();
    snapshots()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
            snapshot.plugin,
            Duration::from_secs(snapshot.ttl_seconds),
            families,
            Instant::now(),
        )
}

fn label_pair(name: &str, value: &str) -> LabelPair {
    let mut pair = LabelPair::default();
    pair.set_name(name.to_string());
    pair.set_value(value.to_string());
    pair
}

fn build_metric(sample: &PluginSample, metric_type: PluginMetricType) -> Metric {
    let mut metric = Metric::from_label(
        sample
            .labels
            .iter()
            .map(|(name, value)| label_pair(name, value))
            .collect(),
    );
    match metric_type {
        PluginMetricType::Counter => {
            let mut counter = Counter::default();
            counter.set_value(sample.value);
            metric.set_counter(counter);
        }
        PluginMetricType::Gauge => {
            let mut gauge = Gauge::default();
            gauge.set_value(sample.value);
            metric.set_gauge(gauge);
        }
        PluginMetricType::Untyped => {
            let mut untyped = Untyped::default();
            untyped.set_value(sample.value);
            metric.set_untyped(untyped);
        }
    }
    metric
}

// A length prefix makes the pair (plugin, metric) injective, including
// names containing underscores. Exporter-owned families and health use
// separate namespaces.
fn family_name(plugin: &str, metric: &str) -> String {
    format!("plugin_metric_{}_{plugin}_{metric}", plugin.len())
}

fn metric_family(plugin: &str, metric: &PluginMetric) -> Option<MetricFamily> {
    if metric.samples.is_empty() {
        return None;
    }
    let mut family = MetricFamily::default();
    family.set_name(family_name(plugin, &metric.name));
    family.set_help(metric.help.clone());
    family.set_field_type(match metric.metric_type {
        PluginMetricType::Counter => MetricType::COUNTER,
        PluginMetricType::Gauge => MetricType::GAUGE,
        PluginMetricType::Untyped => MetricType::UNTYPED,
    });
    family.set_metric(
        metric
            .samples
            .iter()
            .map(|sample| build_metric(sample, metric.metric_type))
            .collect(),
    );
    Some(family)
}

fn health_family(name: &str, help: &str, samples: Vec<(&str, f64)>) -> MetricFamily {
    let mut family = MetricFamily::default();
    family.set_name(name.to_string());
    family.set_help(help.to_string());
    family.set_field_type(MetricType::GAUGE);
    family.set_metric(
        samples
            .into_iter()
            .map(|(plugin, value)| {
                let mut metric = Metric::from_label(vec![label_pair("plugin", plugin)]);
                let mut gauge = Gauge::default();
                gauge.set_value(value);
                metric.set_gauge(gauge);
                metric
            })
            .collect(),
    );
    family
}

/// Owns only the shared immutable payload handles and newly generated
/// health families. A scrape keeps its snapshot alive independently of
/// publishers replacing or expiring it.
pub struct PluginFamilies {
    payloads: Vec<Arc<[MetricFamily]>>,
    health: Vec<MetricFamily>,
}

impl PluginFamilies {
    pub fn iter(&self) -> impl Iterator<Item = &MetricFamily> {
        self.payloads
            .iter()
            .flat_map(|payload| payload.iter())
            .chain(&self.health)
    }

    fn from_entries(mut entries: Vec<(String, StoredSnapshot)>, now: Instant) -> Self {
        let mut payloads = Vec::with_capacity(entries.len());
        let mut ages = Vec::with_capacity(entries.len());
        let mut valid = Vec::with_capacity(entries.len());
        for (plugin, entry) in &mut entries {
            ages.push((plugin.as_str(), entry.age(now).as_secs_f64()));
            let is_valid = entry.is_valid(now);
            valid.push((plugin.as_str(), f64::from(is_valid)));
            if is_valid && let Some(payload) = entry.families.take() {
                payloads.push(payload);
            }
        }
        let health = if ages.is_empty() {
            Vec::new()
        } else {
            vec![
                health_family(
                    "plugin_snapshot_age_seconds",
                    "Age of the most recently received plugin snapshot",
                    ages,
                ),
                health_family(
                    "plugin_snapshot_valid",
                    "Whether the cached plugin snapshot is still within its declared TTL",
                    valid,
                ),
            ]
        };
        Self { payloads, health }
    }
}

pub fn metric_families() -> PluginFamilies {
    let now = Instant::now();
    let stored = {
        let mut guard = snapshots()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.expire(now);
        guard
            .entries
            .iter()
            .map(|(name, entry)| (name.clone(), entry.clone()))
            .collect()
    };
    PluginFamilies::from_entries(stored, now)
}

fn write_ack(stream: &mut UnixStream, ack: &Ack<'_>) -> Result<(), String> {
    let body = serde_json::to_vec(ack).map_err(|error| format!("serialize plugin ACK: {error}"))?;
    let len = u32::try_from(body.len()).map_err(|_| "plugin ACK too large".to_string())?;
    stream
        .write_all(&len.to_be_bytes())
        .and_then(|()| stream.write_all(&body))
        .map_err(|error| format!("write plugin ACK: {error}"))
}

// A per-read socket timeout is not an end-to-end message deadline: a peer
// can drip bytes indefinitely. Recompute the remaining budget after each read.
fn read_exact_until(
    stream: &mut UnixStream,
    mut buffer: &mut [u8],
    deadline: Instant,
) -> io::Result<()> {
    while !buffer.is_empty() {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "plugin message deadline exceeded",
            ));
        }
        stream.set_read_timeout(Some(remaining))?;
        match stream.read(buffer) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "incomplete plugin message",
                ));
            }
            Ok(n) => buffer = &mut buffer[n..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn handle_connection(mut stream: UnixStream) -> Result<(), String> {
    let deadline = Instant::now() + MESSAGE_TIMEOUT;
    stream
        .set_write_timeout(Some(MESSAGE_TIMEOUT))
        .map_err(|error| format!("set plugin socket write timeout: {error}"))?;
    let mut header = [0_u8; 4];
    read_exact_until(&mut stream, &mut header, deadline)
        .map_err(|error| format!("read plugin message length: {error}"))?;
    let length = usize::try_from(u32::from_be_bytes(header))
        .map_err(|_| "plugin message length does not fit usize".to_string())?;
    if length == 0 || length > MAX_MESSAGE_BYTES {
        let error = format!("plugin message length {length} is outside 1..={MAX_MESSAGE_BYTES}");
        let _ = write_ack(
            &mut stream,
            &Ack {
                ok: false,
                error: Some(&error),
            },
        );
        return Err(error);
    }
    let mut body = vec![0_u8; length];
    read_exact_until(&mut stream, &mut body, deadline)
        .map_err(|error| format!("read plugin message: {error}"))?;
    let result = serde_json::from_slice::<PluginSnapshot>(&body)
        .map_err(|error| format!("parse plugin snapshot JSON: {error}"))
        .and_then(store_snapshot);
    match result {
        Ok(()) => write_ack(
            &mut stream,
            &Ack {
                ok: true,
                error: None,
            },
        ),
        Err(error) => {
            let _ = write_ack(
                &mut stream,
                &Ack {
                    ok: false,
                    error: Some(&error),
                },
            );
            Err(error)
        }
    }
}

struct BoundSocket {
    listener: UnixListener,
    // Cooperating instances serialize stale-socket inspection and binding.
    // Keep the lock for the entire listening lifetime. Never unlink the lock.
    _lock: fs::File,
}

fn lock_socket_path(path: &Path) -> Result<fs::File, String> {
    let parent = path
        .parent()
        .ok_or_else(|| "plugin socket has no parent".to_owned())?;
    fs::create_dir_all(parent).map_err(|error| {
        format!(
            "create plugin socket directory {}: {error}",
            parent.display()
        )
    })?;
    let metadata = fs::metadata(parent).map_err(|error| {
        format!(
            "inspect plugin socket directory {}: {error}",
            parent.display()
        )
    })?;
    if !metadata.is_dir()
        || metadata.uid() != rustix::process::geteuid().as_raw()
        || metadata.mode() & 0o022 != 0
    {
        return Err(format!(
            "plugin socket directory {} must be owned by the exporter and not writable by other users",
            parent.display()
        ));
    }
    let mut name = path
        .file_name()
        .ok_or_else(|| "plugin socket has no filename".to_owned())?
        .to_os_string();
    name.push(".lock");
    let lock_path = path.with_file_name(name);
    let lock = open(
        &lock_path,
        OFlags::CREATE | OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::RUSR | Mode::WUSR,
    )
    .map(fs::File::from)
    .map_err(|error| format!("open plugin socket lock {}: {error}", lock_path.display()))?;
    let metadata = lock
        .metadata()
        .map_err(|error| format!("inspect plugin socket lock: {error}"))?;
    if !metadata.is_file() || metadata.uid() != rustix::process::geteuid().as_raw() {
        return Err(format!(
            "invalid plugin socket lock {}",
            lock_path.display()
        ));
    }
    flock(&lock, FlockOperation::NonBlockingLockExclusive)
        .map_err(|error| format!("lock plugin socket {}: {error}", path.display()))?;
    Ok(lock)
}

fn check_stale_socket(path: &Path, metadata: &fs::Metadata) -> Result<(), String> {
    if !metadata.file_type().is_socket() {
        return Err(format!(
            "plugin socket path {} exists and is not a socket",
            path.display()
        ));
    }
    match crate::unix_socket::probe(path) {
        Err(rustix::io::Errno::CONNREFUSED) => {
            // Only remove the same inode we inspected. The parent-directory
            // ownership and lifetime lock prevent other exporter instances
            // from changing it between this verification and bind.
            let current = fs::symlink_metadata(path)
                .map_err(|error| format!("recheck plugin socket {}: {error}", path.display()))?;
            if !current.file_type().is_socket()
                || current.dev() != metadata.dev()
                || current.ino() != metadata.ino()
            {
                return Err(format!(
                    "plugin socket {} changed during startup",
                    path.display()
                ));
            }
            fs::remove_file(path)
                .map_err(|error| format!("remove stale plugin socket {}: {error}", path.display()))
        }
        Err(rustix::io::Errno::NOENT) => Ok(()),
        Ok(())
        | Err(
            rustix::io::Errno::AGAIN | rustix::io::Errno::INPROGRESS | rustix::io::Errno::ALREADY,
        ) => Err(format!(
            "plugin socket {} is already listening",
            path.display()
        )),
        Err(error) => Err(format!("check plugin socket {}: {error}", path.display())),
    }
}

fn prepare_socket(path: &Path) -> Result<BoundSocket, String> {
    let lock = lock_socket_path(path)?;
    match fs::symlink_metadata(path) {
        Ok(metadata) => check_stale_socket(path, &metadata)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(format!("inspect plugin socket {}: {error}", path.display())),
    }
    let listener = UnixListener::bind(path)
        .map_err(|error| format!("bind plugin socket {}: {error}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o660))
        .map_err(|error| format!("chmod plugin socket {}: {error}", path.display()))?;
    Ok(BoundSocket {
        listener,
        _lock: lock,
    })
}

pub fn start_server(path: &Path) -> Result<(), String> {
    let bound = prepare_socket(path)?;
    let path = path.to_path_buf();
    let _server_thread = std::thread::Builder::new()
        .name("rsle-plugin-socket".to_string())
        .spawn(move || {
            let BoundSocket { listener, _lock } = bound;
            for connection in listener.incoming() {
                match connection {
                    Ok(stream) => {
                        if let Err(error) = handle_connection(stream) {
                            eprintln!("plugin socket {}: {error}", path.display());
                        }
                    }
                    Err(error) => {
                        eprintln!("plugin socket {} accept failed: {error}", path.display());
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        })
        .map_err(|error| format!("start plugin socket thread: {error}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> PluginSnapshot {
        PluginSnapshot {
            version: PROTOCOL_VERSION,
            plugin: "searxrs2".to_string(),
            ttl_seconds: 30,
            metrics: vec![PluginMetric {
                name: "requests_total".to_string(),
                help: "Requests".to_string(),
                metric_type: PluginMetricType::Counter,
                samples: vec![PluginSample {
                    labels: BTreeMap::from([("engine".to_string(), "brave".to_string())]),
                    value: 42.0,
                }],
            }],
        }
    }

    #[test]
    fn metric_namespace_is_injective_and_reserved() {
        let mut names = HashSet::new();
        for (plugin, metric) in [
            ("a_b", "c"),
            ("a", "b_c"),
            ("a_", "_b"),
            ("a", "__b"),
            ("plugin", "snapshot_valid"),
            ("metrics", "requests_total"),
        ] {
            let name = family_name(plugin, metric);
            assert!(name.starts_with("plugin_metric_"));
            assert!(names.insert(name));
        }
    }

    #[test]
    fn expiry_releases_payload_and_allows_new_publishers_without_evicting_active_ones() {
        let mut store = SnapshotStore::default();
        let start = Instant::now();
        let ttl = Duration::from_secs(30);
        let empty = Arc::<[MetricFamily]>::from([]);
        for i in 0..MAX_PLUGINS {
            store
                .insert(format!("plugin{i}"), ttl, empty.clone(), start)
                .expect("admit");
        }
        assert!(
            store
                .insert("extra".to_owned(), ttl, empty.clone(), start)
                .is_err()
        );
        let expiry = start + ttl;
        store.expire(expiry);
        assert!(
            store
                .entries
                .values()
                .all(|entry| entry.families.is_none() && !entry.is_valid(expiry))
        );
        assert_eq!(store.entries.len(), MAX_PLUGINS);
        store
            .insert("extra".to_owned(), ttl, empty, expiry)
            .expect("reclaim expired entry");
        assert_eq!(store.entries.len(), MAX_PLUGINS);
        assert!(store.entries["extra"].is_valid(expiry));
        store.expire(expiry + ttl + EXPIRED_HEALTH_RETENTION);
        assert!(store.entries.is_empty());
    }

    #[test]
    fn exposition_borrows_immutable_families_and_keeps_snapshot_alive() {
        let snapshot = snapshot();
        let family = metric_family(&snapshot.plugin, &snapshot.metrics[0]).unwrap();
        let payload = Arc::<[MetricFamily]>::from([family]);
        let now = Instant::now();
        let mut store = SnapshotStore::default();
        store
            .insert(
                snapshot.plugin,
                Duration::from_secs(30),
                payload.clone(),
                now,
            )
            .unwrap();
        let view = PluginFamilies::from_entries(
            store
                .entries
                .iter()
                .map(|(name, entry)| (name.clone(), entry.clone()))
                .collect(),
            now,
        );
        assert!(std::ptr::eq(
            view.iter().next().unwrap(),
            &raw const payload[0]
        ));
        store.expire(now + Duration::from_secs(30));
        assert!(store.entries.values().all(|entry| entry.families.is_none()));
        assert!(std::ptr::eq(
            view.iter().next().unwrap(),
            &raw const payload[0]
        ));
        let expired = PluginFamilies::from_entries(
            store.entries.into_iter().collect(),
            now + Duration::from_secs(30),
        );
        assert_eq!(expired.iter().count(), 2);
    }

    #[test]
    fn full_unix_listener_backlog_does_not_block_or_remove_the_socket() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("plugins.sock");
        let (listener, peer) = crate::unix_socket::saturated_listener(&path);
        assert!(prepare_socket(&path).is_err());
        assert!(
            fs::symlink_metadata(&path)
                .expect("retained socket")
                .file_type()
                .is_socket()
        );
        drop(peer);
        drop(listener);
        let _replacement = prepare_socket(&path).expect("stale socket");
    }

    #[test]
    fn rejects_writable_directory_and_symlink_lock() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("plugins.sock");
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o777)).expect("permissions");
        assert!(prepare_socket(&path).is_err());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).expect("permissions");
        let victim = dir.path().join("victim");
        fs::write(&victim, "keep").expect("fixture");
        std::os::unix::fs::symlink(&victim, dir.path().join("plugins.sock.lock")).expect("link");
        assert!(prepare_socket(&path).is_err());
        assert_eq!(fs::read_to_string(victim).expect("victim"), "keep");
    }

    #[test]
    fn refuses_to_remove_non_socket_paths() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("plugins.sock");
        fs::write(&path, "retain me").expect("write fixture");
        assert!(prepare_socket(&path).is_err());
        assert_eq!(
            fs::read_to_string(&path).expect("retained file"),
            "retain me"
        );
        let link = dir.path().join("link.sock");
        std::os::unix::fs::symlink(&path, &link).expect("create symlink");
        assert!(prepare_socket(&link).is_err());
        assert!(
            fs::symlink_metadata(&link)
                .expect("retained symlink")
                .is_symlink()
        );
    }

    #[test]
    fn refuses_live_socket_and_recovers_stale_socket() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let path = dir.path().join("plugins.sock");
        let listener = prepare_socket(&path).expect("bind fixture");
        assert!(prepare_socket(&path).is_err());
        drop(listener);
        let _replacement = prepare_socket(&path).expect("replace stale socket");
    }

    #[test]
    fn message_deadline_is_not_reset_by_partial_reads() {
        let (mut reader, mut writer) = UnixStream::pair().expect("socket pair");
        let sender = std::thread::spawn(move || {
            for _ in 0..10 {
                if writer.write_all(b"x").is_err() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        });
        let mut bytes = [0; 10];
        let result = read_exact_until(
            &mut reader,
            &mut bytes,
            Instant::now() + Duration::from_millis(120),
        );
        drop(reader);
        sender.join().expect("sender finished");
        let error = result.expect_err("partial message must time out");
        assert!(matches!(
            error.kind(),
            io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
        ));
    }

    #[test]
    fn rejects_labels_reserved_for_json_exposition() {
        for label in ["_name_", "_value_"] {
            let mut snapshot = snapshot();
            let _previous = snapshot.metrics[0].samples[0]
                .labels
                .insert(label.to_string(), "reserved".to_string());
            assert!(validate_snapshot(&snapshot).is_err());
        }
    }

    #[test]
    fn validates_and_namespaces_snapshots() {
        let snapshot = snapshot();
        validate_snapshot(&snapshot).unwrap();
        let family =
            metric_family(&snapshot.plugin, &snapshot.metrics[0]).expect("nonempty metric");
        assert_eq!(family.name(), "plugin_metric_8_searxrs2_requests_total");
        assert_eq!(family.get_metric()[0].get_counter().get_value(), 42.0);
    }

    #[test]
    fn native_model_encodes_untyped_plugin_samples() {
        let mut snapshot = snapshot();
        let metric = &mut snapshot.metrics[0];
        metric.metric_type = PluginMetricType::Untyped;
        metric.samples[0].value = -7.25;
        let family = metric_family(&snapshot.plugin, metric).expect("nonempty metric");
        let text = prometheus::TextEncoder::new()
            .encode_to_string(&[family])
            .expect("encode untyped metric");
        assert!(text.contains("# TYPE plugin_metric_8_searxrs2_requests_total untyped\n"));
        assert!(text.contains("plugin_metric_8_searxrs2_requests_total{engine=\"brave\"} -7.25\n"));
    }

    #[test]
    fn empty_plugin_series_does_not_produce_an_empty_metric_family() {
        let mut snapshot = snapshot();
        snapshot.metrics[0].samples.clear();
        assert!(metric_family(&snapshot.plugin, &snapshot.metrics[0]).is_none());
    }

    #[test]
    fn rejects_duplicate_metric_names_and_negative_counters() {
        let mut snapshot = snapshot();
        snapshot.metrics.push(snapshot.metrics[0].clone());
        assert!(validate_snapshot(&snapshot).is_err());
        let removed = snapshot.metrics.pop();
        assert!(removed.is_some());
        snapshot.metrics[0].samples[0].value = -1.0;
        assert!(validate_snapshot(&snapshot).is_err());
    }

    #[test]
    fn rejects_label_schema_drift() {
        let mut snapshot = snapshot();
        snapshot.metrics[0].samples.push(PluginSample {
            labels: BTreeMap::from([("provider".to_string(), "qwant".to_string())]),
            value: 1.0,
        });
        assert!(validate_snapshot(&snapshot).is_err());
    }
}
