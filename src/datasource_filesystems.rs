use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::RegisterMetricResultExt;
use crate::metric_support::prometheus_u64;
use crate::runtime::debug_enabled;
use prometheus::GaugeVec;
use rustix::fs::{AtFlags, Mode, OFlags, StatVfs, StatxFlags, fstatvfs, open, statx};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

// A single budget for the entire mount set, not a timeout per mount.
// A Linux task blocked in uninterruptible filesystem I/O cannot reliably be
// cancelled. Keep its slot reserved until it actually returns.
const SCRAPE_BUDGET: Duration = Duration::from_millis(250);
const MAX_MOUNT_JOBS: usize = 16;

struct FilesystemMetrics {
    size_bytes: GaugeVec,
    free_bytes: GaugeVec,
    avail_bytes: GaugeVec,
    used_bytes: GaugeVec,
    files: GaugeVec,
    files_free: GaugeVec,
    files_used: GaugeVec,
    stat_success: GaugeVec,
    stat_timestamp_seconds: GaugeVec,
}

impl FilesystemMetrics {
    fn new() -> Self {
        Self {
            size_bytes: prometheus::register_gauge_vec!(
                "filesystem_size_bytes",
                "Total filesystem size in bytes",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_size_bytes"),
            free_bytes: prometheus::register_gauge_vec!(
                "filesystem_free_bytes",
                "Free filesystem space in bytes",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_free_bytes"),
            avail_bytes: prometheus::register_gauge_vec!(
                "filesystem_avail_bytes",
                "Available filesystem space in bytes",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_avail_bytes"),
            used_bytes: prometheus::register_gauge_vec!(
                "filesystem_used_bytes",
                "Used filesystem space in bytes",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_used_bytes"),
            files: prometheus::register_gauge_vec!(
                "filesystem_files",
                "Total inode count",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_files"),
            files_free: prometheus::register_gauge_vec!(
                "filesystem_files_free",
                "Free inode count",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_files_free"),
            files_used: prometheus::register_gauge_vec!(
                "filesystem_files_used",
                "Used inode count",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_files_used"),
            stat_success: prometheus::register_gauge_vec!(
                "filesystem_stat_success",
                "Whether filesystem statistics were collected",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_stat_success"),
            stat_timestamp_seconds: prometheus::register_gauge_vec!(
                "filesystem_stat_timestamp_seconds",
                "Unix timestamp of the filesystem statistics sample",
                &["mountpoint", "device", "fstype"]
            )
            .or_exit("filesystem_stat_timestamp_seconds"),
        }
    }
}

static FILESYSTEM_METRICS: OnceLock<FilesystemMetrics> = OnceLock::new();

fn metrics() -> &'static FilesystemMetrics {
    FILESYSTEM_METRICS.get_or_init(FilesystemMetrics::new)
}

fn pseudo_filesystems() -> &'static HashSet<&'static str> {
    static PSEUDO: OnceLock<HashSet<&'static str>> = OnceLock::new();
    PSEUDO.get_or_init(|| {
        [
            "proc",
            "sysfs",
            "devtmpfs",
            "devpts",
            "tmpfs",
            "cgroup",
            "cgroup2",
            "pstore",
            "securityfs",
            "debugfs",
            "tracefs",
            "configfs",
            "fusectl",
            "mqueue",
            "hugetlbfs",
            "rpc_pipefs",
            "bpf",
            "efivarfs",
            "overlay",
            "autofs",
            "binfmt_misc",
            "nsfs",
            "fuse.portal",
            "portal",
        ]
        .into_iter()
        .collect()
    })
}

fn is_pseudo_fs(fstype: &str) -> bool {
    pseudo_filesystems().contains(fstype)
}

fn reset_metrics(metrics: &FilesystemMetrics) {
    metrics.size_bytes.reset();
    metrics.free_bytes.reset();
    metrics.avail_bytes.reset();
    metrics.used_bytes.reset();
    metrics.files.reset();
    metrics.files_free.reset();
    metrics.files_used.reset();
    metrics.stat_success.reset();
    metrics.stat_timestamp_seconds.reset();
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
struct Mount {
    id: u64,
    parent: u64,
    device_number: (u32, u32),
    root: OsString,
    path: PathBuf,
    source: OsString,
    fstype: String,
}

impl Mount {
    fn labels(&self) -> [Cow<'_, str>; 3] {
        [
            mount_label(self.path.as_os_str()),
            mount_label(&self.source),
            self.fstype.as_str().into(),
        ]
    }
}

// Prometheus label values must be UTF-8. Escape invalid bytes and literal
// backslashes without conflating different paths with replacement characters.
fn mount_label(value: &OsStr) -> Cow<'_, str> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let bytes = value.as_encoded_bytes();
    if let Some(text) = value.to_str()
        && !text.contains('\\')
    {
        return Cow::Borrowed(text);
    }
    let mut label = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for character in chunk.valid().chars() {
            if character == '\\' {
                label.push('\\');
            }
            label.push(character);
        }
        for &byte in chunk.invalid() {
            label.push_str("\\x");
            label.push(char::from(HEX[usize::from(byte >> 4)]));
            label.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
    }
    Cow::Owned(label)
}

// Mountinfo is a byte-oriented kernel interface. Decode escaped bytes exactly
// once, including spaces and literal backslashes; do not corrupt non-UTF8 paths.
fn unescape_mount_field(field: &[u8]) -> OsString {
    let mut decoded = Vec::with_capacity(field.len());
    let mut remaining = field;
    while let Some((&first, tail)) = remaining.split_first() {
        let escape = match remaining.get(..4) {
            Some(br"\040") => Some(b' '),
            Some(br"\011") => Some(b'\t'),
            Some(br"\012") => Some(b'\n'),
            Some(br"\134") => Some(b'\\'),
            _ => None,
        };
        if let Some(byte) = escape {
            decoded.push(byte);
            remaining = &remaining[4..];
        } else {
            decoded.push(first);
            remaining = tail;
        }
    }
    OsString::from_vec(decoded)
}

fn parse_mount(line: &[u8]) -> Result<Mount, String> {
    let mut fields = line.split(|byte| *byte == b' ');
    let mut next = || {
        fields
            .next()
            .ok_or_else(|| "truncated mountinfo record".to_owned())
    };
    let parse_id = |field: &[u8]| {
        std::str::from_utf8(field)
            .ok()
            .and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(|| "invalid mountinfo ID".to_owned())
    };
    let id = parse_id(next()?)?;
    let parent = parse_id(next()?)?;
    let device = std::str::from_utf8(next()?).map_err(|error| error.to_string())?;
    let (major, minor) = device
        .split_once(':')
        .ok_or_else(|| "invalid mountinfo device number".to_owned())?;
    let device_number = (
        major.parse::<u32>().map_err(|error| error.to_string())?,
        minor.parse::<u32>().map_err(|error| error.to_string())?,
    );
    let root = unescape_mount_field(next()?);
    let path = PathBuf::from(unescape_mount_field(next()?));
    if !path.is_absolute() {
        return Err("mountinfo path is not absolute".to_owned());
    }
    let _options = next()?;
    // Optional fields have no fixed count. The separator is required.
    loop {
        if next()? == b"-" {
            break;
        }
    }
    let fstype = std::str::from_utf8(next()?)
        .map_err(|error| error.to_string())?
        .to_owned();
    let source = unescape_mount_field(next()?);
    let _super_options = next()?;
    Ok(Mount {
        id,
        parent,
        device_number,
        root,
        path,
        source,
        fstype,
    })
}

fn hidden_mounts(mounts: &[Mount]) -> HashSet<u64> {
    // Same-path children are mount stacks. A hidden lower mount's other
    // children (and their subtrees) are inaccessible through the namespace,
    // while the same-path upper mount and its subtree remain visible.
    let by_id: HashMap<_, _> = mounts.iter().map(|mount| (mount.id, mount)).collect();
    let mut children: HashMap<u64, Vec<&Mount>> = HashMap::new();
    let mut hidden = HashSet::new();
    for mount in mounts.iter().filter(|mount| mount.parent != mount.id) {
        children.entry(mount.parent).or_default().push(mount);
        if by_id
            .get(&mount.parent)
            .is_some_and(|parent| parent.path == mount.path)
        {
            let _new = hidden.insert(mount.parent);
        }
    }
    let mut queue = VecDeque::new();
    for id in &hidden {
        if let (Some(parent), Some(descendants)) = (by_id.get(id), children.get(id)) {
            queue.extend(
                descendants
                    .iter()
                    .filter(|child| child.path != parent.path)
                    .map(|child| child.id),
            );
        }
    }
    let mut visited = HashSet::new();
    while let Some(id) = queue.pop_front() {
        if visited.insert(id) {
            let _new = hidden.insert(id);
            if let Some(descendants) = children.get(&id) {
                queue.extend(descendants.iter().map(|child| child.id));
            }
        }
    }
    hidden
}

fn parse_mounts(contents: &[u8], config: &AppConfig) -> Result<Vec<Mount>, String> {
    let mounts = contents
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(parse_mount)
        .collect::<Result<Vec<_>, _>>()?;
    let mut ids = HashSet::with_capacity(mounts.len());
    if mounts.iter().any(|mount| !ids.insert(mount.id)) {
        return Err("duplicate mountinfo ID".to_owned());
    }
    let hidden = hidden_mounts(&mounts);
    let mut mounts: Vec<_> = mounts
        .into_iter()
        .filter(|mount| {
            !(hidden.contains(&mount.id)
                || is_pseudo_fs(&mount.fstype)
                || config.ignore_ramfs_filesystems && mount.fstype == "ramfs"
                || config.ignore_loop_devices
                    && (mount.source.as_encoded_bytes().starts_with(b"/dev/loop")
                        || mount.source == "loop"))
        })
        .collect();
    mounts.sort_unstable_by(|left, right| left.path.cmp(&right.path).then(left.id.cmp(&right.id)));
    Ok(mounts)
}

#[derive(Debug)]
struct Sample {
    values: [f64; 7],
    timestamp_seconds: f64,
}

fn sample_mount(mount: &Mount) -> Result<Sample, String> {
    // Pin the actual mounted object, then check its mount ID. A path may be
    // overmounted or unmounted/reused between mountinfo and open.
    let fd = open(&mount.path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())
        .map_err(|error| format!("open mount: {error}"))?;
    let identity = statx(
        &fd,
        "",
        AtFlags::EMPTY_PATH | AtFlags::STATX_DONT_SYNC,
        StatxFlags::MNT_ID | StatxFlags::BASIC_STATS,
    )
    .map_err(|error| format!("identify mount: {error}"))?;
    if identity.stx_mask & StatxFlags::MNT_ID.bits() == 0
        || identity.stx_mnt_id != mount.id
        || (identity.stx_dev_major, identity.stx_dev_minor) != mount.device_number
    {
        return Err("mount identity changed or unavailable".to_owned());
    }
    let stat = fstatvfs(&fd).map_err(|error| format!("statvfs: {error}"))?;
    Ok(Sample {
        values: stat_values(&stat),
        timestamp_seconds: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |duration| duration.as_secs_f64()),
    })
}

fn stat_values(stat: &StatVfs) -> [f64; 7] {
    let block_size = if stat.f_frsize > 0 {
        stat.f_frsize
    } else {
        stat.f_bsize
    };
    // Convert before multiplying to avoid saturating at u64::MAX. Calculate
    // the used block count in integer space before the f64 exposition boundary.
    let bytes = |blocks| prometheus_u64(blocks) * prometheus_u64(block_size);
    [
        bytes(stat.f_blocks),
        bytes(stat.f_bfree),
        bytes(stat.f_bavail),
        bytes(stat.f_blocks.saturating_sub(stat.f_bfree)),
        prometheus_u64(stat.f_files),
        prometheus_u64(stat.f_ffree),
        prometheus_u64(stat.f_files.saturating_sub(stat.f_ffree)),
    ]
}

struct Completion {
    mount: Mount,
    result: Result<Sample, String>,
}

struct MountJobs {
    // False means this mount disappeared during an outstanding operation.
    // Retain the reservation, but never publish its eventual result.
    running: HashMap<Mount, bool>,
    last_started: HashMap<Mount, Instant>,
    sender: mpsc::SyncSender<Completion>,
    receiver: mpsc::Receiver<Completion>,
}

impl MountJobs {
    fn new() -> Self {
        let (sender, receiver) = mpsc::sync_channel(MAX_MOUNT_JOBS);
        Self {
            running: HashMap::new(),
            last_started: HashMap::new(),
            sender,
            receiver,
        }
    }

    fn start(
        &mut self,
        mount: Mount,
        collect: fn(&Mount) -> Result<Sample, String>,
    ) -> Result<(), String> {
        let _previous = self.last_started.insert(mount.clone(), Instant::now());
        let sender = self.sender.clone();
        let worker_mount = mount.clone();
        let _worker = thread::Builder::new()
            .name("filesystem-stat".to_owned())
            .spawn(move || {
                let result = std::panic::catch_unwind(|| collect(&worker_mount))
                    .unwrap_or_else(|_| Err("filesystem worker panicked".to_owned()));
                let _ = sender.send(Completion {
                    mount: worker_mount,
                    result,
                });
            })
            .map_err(|error| format!("spawn filesystem worker: {error}"))?;
        let _previous = self.running.insert(mount, true);
        Ok(())
    }

    fn receive(
        &mut self,
        completion: Completion,
        wanted: &HashSet<&Mount>,
        results: &mut HashMap<Mount, Result<Sample, String>>,
    ) {
        let valid = self.running.remove(&completion.mount).unwrap_or(false);
        if valid && wanted.contains(&completion.mount) {
            let _previous = results.insert(completion.mount, completion.result);
        }
    }

    fn collect(
        &mut self,
        mounts: &[Mount],
        budget: Duration,
        collect: fn(&Mount) -> Result<Sample, String>,
    ) -> HashMap<Mount, Result<Sample, String>> {
        let start = Instant::now();
        let wanted: HashSet<_> = mounts.iter().collect();
        self.last_started.retain(|mount, _| wanted.contains(mount));
        for (mount, valid) in &mut self.running {
            *valid &= wanted.contains(mount);
        }
        let mut results = HashMap::with_capacity(mounts.len());
        while let Ok(completion) = self.receiver.try_recv() {
            self.receive(completion, &wanted, &mut results);
        }

        // Oldest attempted first; never starve later mounts when a large
        // mount table exceeds the per-scrape budget.
        let mut pending: Vec<_> = mounts
            .iter()
            .filter(|mount| !results.contains_key(*mount))
            .collect();
        pending.sort_by_key(|mount| self.last_started.get(*mount).copied());
        let mut pending = VecDeque::from(pending);
        loop {
            while self.running.len() < MAX_MOUNT_JOBS && start.elapsed() < budget {
                let Some(mount) = pending.pop_front() else {
                    break;
                };
                if self.running.contains_key(mount) || results.contains_key(mount) {
                    continue;
                }
                if let Err(error) = self.start(mount.clone(), collect) {
                    let _previous = results.insert(mount.clone(), Err(error));
                }
            }
            if results.len() == mounts.len() || self.running.is_empty() {
                break;
            }
            // Only wait on this scrape's desired mounts. Detached/unmounted
            // jobs still consume capacity but should not delay an empty scrape.
            if pending.is_empty() && !self.running.keys().any(|mount| wanted.contains(mount)) {
                break;
            }
            let Some(remaining) = budget.checked_sub(start.elapsed()) else {
                break;
            };
            match self.receiver.recv_timeout(remaining) {
                Ok(completion) => self.receive(completion, &wanted, &mut results),
                Err(_) => break,
            }
        }
        results
    }
}

fn apply_sample(metrics: &FilesystemMetrics, labels: &[&str], sample: &Sample) {
    for (metric, value) in [
        &metrics.size_bytes,
        &metrics.free_bytes,
        &metrics.avail_bytes,
        &metrics.used_bytes,
        &metrics.files,
        &metrics.files_free,
        &metrics.files_used,
    ]
    .into_iter()
    .zip(sample.values)
    {
        metric.with_label_values(labels).set(value);
    }
    metrics
        .stat_timestamp_seconds
        .with_label_values(labels)
        .set(sample.timestamp_seconds);
}

pub fn update_metrics(config: &AppConfig) -> CollectionReport {
    static JOBS: OnceLock<Mutex<MountJobs>> = OnceLock::new();
    let metrics = metrics();
    reset_metrics(metrics);
    let mounts = match std::fs::read("/proc/self/mountinfo")
        .map_err(|error| error.to_string())
        .and_then(|contents| parse_mounts(&contents, config))
    {
        Ok(mounts) => mounts,
        Err(error) => {
            if debug_enabled() {
                eprintln!("filesystems mountinfo: {error}");
            }
            return CollectionReport::error();
        }
    };
    let mut results = JOBS
        .get_or_init(|| Mutex::new(MountJobs::new()))
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .collect(&mounts, SCRAPE_BUDGET, sample_mount);
    let mut report = CollectionReport::success();
    for mount in mounts {
        let labels = mount.labels();
        let labels = labels.each_ref().map(AsRef::as_ref);
        match results.remove(&mount) {
            Some(Ok(sample)) => {
                apply_sample(metrics, &labels, &sample);
                metrics.stat_success.with_label_values(&labels).set(1.0);
            }
            result => {
                metrics.stat_success.with_label_values(&labels).set(0.0);
                report.record_error();
                if debug_enabled() {
                    let error = match &result {
                        Some(Err(error)) => error.as_str(),
                        _ => "collection budget exhausted",
                    };
                    eprintln!("filesystems {}: {error}", mount.path.display());
                }
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn mount(id: u64, name: &str) -> Mount {
        Mount {
            id,
            parent: 0,
            device_number: (0, 1),
            root: "/".into(),
            path: name.into(),
            source: "device".into(),
            fstype: "test".to_owned(),
        }
    }

    #[test]
    fn mountinfo_decodes_escaped_and_non_utf8_paths_and_filters_hidden_mounts() {
        let text = b"1 0 0:1 / /mnt/a\\040b rw - ext4 /dev/a rw\n2 1 0:2 / /mnt/a\\040b rw shared:1 - tmpfs tmpfs rw\n3 0 0:3 / /mnt/\\134040\xff rw - ext4 /dev/b rw\n";
        let mounts = parse_mounts(text, &AppConfig::default()).expect("mountinfo");
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].id, 3);
        assert_eq!(mounts[0].path.as_os_str().as_bytes(), b"/mnt/\\040\xff");
        assert!(parse_mount(b"1 0 0:1 / /mnt rw").is_err());
    }

    #[test]
    fn hidden_mount_subtrees_are_excluded_but_upper_subtrees_are_kept() {
        let contents = b"1 0 0:1 / /mnt rw - ext4 /dev/a rw\n2 1 0:2 / /mnt/hidden rw - ext4 /dev/b rw\n3 2 0:3 / /mnt/hidden rw - ext4 /dev/c rw\n4 1 0:4 / /mnt rw - ext4 /dev/d rw\n5 4 0:5 / /mnt/visible rw - ext4 /dev/e rw\n";
        let mounts = parse_mounts(contents, &AppConfig::default()).expect("mounts");
        assert_eq!(
            mounts.iter().map(|mount| mount.id).collect::<Vec<_>>(),
            vec![4, 5]
        );
    }

    #[test]
    fn mount_labels_distinguish_invalid_bytes_from_literal_escapes() {
        assert_eq!(mount_label(OsStr::from_bytes(b"/mnt/a b")), "/mnt/a b");
        let invalid = OsStr::from_bytes(b"/mnt/\xff");
        let literal = OsStr::new(r"/mnt/\xff");
        assert_ne!(mount_label(invalid), mount_label(literal));
        assert_ne!(mount_label(invalid), mount_label(OsStr::new("/mnt/�")));
    }

    #[test]
    fn mount_identity_matches_live_kernel_mount_table() {
        let contents = std::fs::read("/proc/self/mountinfo").expect("mountinfo");
        let root = contents
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty())
            .map(parse_mount)
            .collect::<Result<Vec<_>, _>>()
            .expect("parse")
            .into_iter()
            .find(|mount| mount.path == std::path::Path::new("/"))
            .expect("root mount");
        let sample = sample_mount(&root).expect("live mount statistics");
        assert!(sample.values[0] > 0.0);
        let root_id = root.id;
        let mut wrong = root;
        wrong.id = u64::MAX;
        assert!(sample_mount(&wrong).is_err());
        wrong.id = root_id;
        wrong.device_number = (u32::MAX, u32::MAX);
        assert!(sample_mount(&wrong).is_err());
    }

    #[test]
    fn hung_mount_cannot_delay_other_samples_or_spawn_again() {
        static BLOCKED: AtomicUsize = AtomicUsize::new(0);
        static RELEASE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        fn sample(mount: &Mount) -> Sample {
            if mount.id == 1 {
                let _previous = BLOCKED.fetch_add(1, Ordering::SeqCst);
                let deadline = Instant::now() + Duration::from_secs(3);
                while !RELEASE.load(Ordering::SeqCst) && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(1));
                }
            }
            Sample {
                values: [1.0; 7],
                timestamp_seconds: 1.0,
            }
        }
        let collect = |mount: &Mount| Ok(sample(mount));
        let mut jobs = MountJobs::new();
        let mounts = [mount(1, "/hung"), mount(2, "/healthy")];
        let start = Instant::now();
        let first = jobs.collect(&mounts, Duration::from_millis(100), collect);
        assert!(first.get(&mounts[1]).is_some_and(Result::is_ok));
        assert!(!first.contains_key(&mounts[0]));
        assert!(start.elapsed() < Duration::from_secs(1));
        let second = jobs.collect(&mounts, Duration::from_millis(100), collect);
        assert!(second.get(&mounts[1]).is_some_and(Result::is_ok));
        assert_eq!(BLOCKED.load(Ordering::SeqCst), 1);
        // Observe an unmount, then the same identity reappearing. The old
        // completion cannot be attributed to the new incarnation.
        let _empty = jobs.collect(&[], Duration::from_millis(100), collect);
        RELEASE.store(true, Ordering::SeqCst);
        let end = Instant::now() + Duration::from_secs(1);
        while jobs.running.contains_key(&mounts[0]) && Instant::now() < end {
            let _empty = jobs.collect(&[], Duration::from_millis(100), collect);
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!jobs.running.contains_key(&mounts[0]));
        let recovered = jobs.collect(&mounts, Duration::from_millis(100), collect);
        assert!(recovered.get(&mounts[0]).is_some_and(Result::is_ok));
        assert_eq!(BLOCKED.load(Ordering::SeqCst), 2);
    }
}
