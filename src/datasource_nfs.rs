use crate::collection::CollectionReport;
use crate::metric_support::{
    CounterKey, CounterSample, RegisterMetricResultExt, apply_counter_samples, prometheus_u64,
    validate_counter_samples,
};
use crate::refresh::{RefreshState, poll_background};
use crate::runtime::debug_enabled;
use prometheus::{CounterVec, GaugeVec};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const NFS_PATH: &str = "/proc/net/rpc/nfs";
const NFSD_PATH: &str = "/proc/net/rpc/nfsd";

const V2_METHODS: &[&str] = &[
    "Null", "GetAttr", "SetAttr", "Root", "Lookup", "ReadLink", "Read", "WrCache", "Write",
    "Create", "Remove", "Rename", "Link", "SymLink", "MkDir", "RmDir", "ReadDir", "FsStat",
];
const V3_METHODS: &[&str] = &[
    "Null",
    "GetAttr",
    "SetAttr",
    "Lookup",
    "Access",
    "ReadLink",
    "Read",
    "Write",
    "Create",
    "MkDir",
    "SymLink",
    "MkNod",
    "Remove",
    "RmDir",
    "Rename",
    "Link",
    "ReadDir",
    "ReadDirPlus",
    "FsStat",
    "FsInfo",
    "PathConf",
    "Commit",
];
// The NFSv4 client table is a Linux-internal index, not an RPC opcode.
// Linux 6.18 inserts ZERO_RANGE at slot 57; only the common prefix can be
// named without evidence from the running kernel's mountstats table.
// Reference: https://github.com/torvalds/linux/blob/v6.18/include/linux/nfs4.h
const CLIENT_V4_COMMON_PREFIX: &[&str] = &[
    "NULL",
    "READ",
    "WRITE",
    "COMMIT",
    "OPEN",
    "OPEN_CONFIRM",
    "OPEN_NOATTR",
    "OPEN_DOWNGRADE",
    "CLOSE",
    "SETATTR",
    "FSINFO",
    "RENEW",
    "SETCLIENTID",
    "SETCLIENTID_CONFIRM",
    "LOCK",
    "LOCKT",
    "LOCKU",
    "ACCESS",
    "GETATTR",
    "LOOKUP",
    "LOOKUP_ROOT",
    "REMOVE",
    "RENAME",
    "LINK",
    "SYMLINK",
    "CREATE",
    "PATHCONF",
    "STATFS",
    "READLINK",
    "READDIR",
    "SERVER_CAPS",
    "DELEGRETURN",
    "GETACL",
    "SETACL",
    "FS_LOCATIONS",
    "RELEASE_LOCKOWNER",
    "SECINFO",
    "FSID_PRESENT",
    "EXCHANGE_ID",
    "CREATE_SESSION",
    "DESTROY_SESSION",
    "SEQUENCE",
    "GET_LEASE_TIME",
    "RECLAIM_COMPLETE",
    "LAYOUTGET",
    "GETDEVICEINFO",
    "LAYOUTCOMMIT",
    "LAYOUTRETURN",
    "SECINFO_NO_NAME",
    "TEST_STATEID",
    "FREE_STATEID",
    "GETDEVICELIST",
    "BIND_CONN_TO_SESSION",
    "DESTROY_CLIENTID",
    "SEEK",
    "ALLOCATE",
    "DEALLOCATE",
];
// NFSv4 server slots are the protocol's operation numbers.
const SERVER_V4_METHODS: &[&str] = &[
    "op_0",
    "op_1",
    "op_2",
    "ACCESS",
    "CLOSE",
    "COMMIT",
    "CREATE",
    "DELEGPURGE",
    "DELEGRETURN",
    "GETATTR",
    "GETFH",
    "LINK",
    "LOCK",
    "LOCKT",
    "LOCKU",
    "LOOKUP",
    "LOOKUPP",
    "NVERIFY",
    "OPEN",
    "OPENATTR",
    "OPEN_CONFIRM",
    "OPEN_DOWNGRADE",
    "PUTFH",
    "PUTPUBFH",
    "PUTROOTFH",
    "READ",
    "READDIR",
    "READLINK",
    "REMOVE",
    "RENAME",
    "RENEW",
    "RESTOREFH",
    "SAVEFH",
    "SECINFO",
    "SETATTR",
    "SETCLIENTID",
    "SETCLIENTID_CONFIRM",
    "VERIFY",
    "WRITE",
    "RELEASE_LOCKOWNER",
    "BACKCHANNEL_CTL",
    "BIND_CONN_TO_SESSION",
    "EXCHANGE_ID",
    "CREATE_SESSION",
    "DESTROY_SESSION",
    "FREE_STATEID",
    "GET_DIR_DELEGATION",
    "GETDEVICEINFO",
    "GETDEVICELIST",
    "LAYOUTCOMMIT",
    "LAYOUTGET",
    "LAYOUTRETURN",
    "SECINFO_NO_NAME",
    "SEQUENCE",
    "SET_SSV",
    "TEST_STATEID",
    "WANT_DELEGATION",
    "DESTROY_CLIENTID",
    "RECLAIM_COMPLETE",
    "ALLOCATE",
    "COPY",
    "COPY_NOTIFY",
    "DEALLOCATE",
    "IO_ADVISE",
    "LAYOUTERROR",
    "LAYOUTSTATS",
    "OFFLOAD_CANCEL",
    "OFFLOAD_STATUS",
    "READ_PLUS",
    "SEEK",
    "WRITE_SAME",
    "CLONE",
    "GETXATTR",
    "SETXATTR",
    "LISTXATTRS",
    "REMOVEXATTR",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ClientFamily {
    Packets,
    Connections,
    Rpcs,
    Retransmissions,
    AuthRefreshes,
    Requests,
    V4Procedures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum ServerFamily {
    ReplyCacheHits,
    ReplyCacheMisses,
    ReplyCacheNoCache,
    FileHandlesStale,
    DiskBytesRead,
    DiskBytesWritten,
    ReadAheadNotFound,
    Packets,
    Connections,
    RpcErrors,
    ServerRpcs,
    Requests,
    V4Operations,
    WriteDelegationGetattr,
}

#[derive(Debug, Default)]
struct ClientSnapshot {
    counters: Vec<CounterSample<ClientFamily>>,
    v4_slots: Option<usize>,
}

#[derive(Debug, Default)]
struct ServerSnapshot {
    counters: Vec<CounterSample<ServerFamily>>,
    server_threads: Option<u64>,
    read_ahead_cache_size_blocks: Option<u64>,
}

fn push_counter<F: Copy>(
    counters: &mut Vec<CounterSample<F>>,
    family: F,
    labels: &[&str],
    value: u64,
) {
    counters.push(CounterSample::new(family, labels, value, 1.0));
}

fn parse_u64_values(line_number: usize, key: &str, fields: &[&str]) -> Result<Vec<u64>, String> {
    fields
        .iter()
        .map(|value| {
            value.parse::<u64>().map_err(|error| {
                format!("line {line_number}: {key} invalid integer {value:?}: {error}")
            })
        })
        .collect()
}

fn require_len(
    line_number: usize,
    key: &str,
    values: &[u64],
    expected: usize,
) -> Result<(), String> {
    if values.len() == expected {
        Ok(())
    } else {
        Err(format!(
            "line {line_number}: {key} has {} values, expected {expected}",
            values.len()
        ))
    }
}

fn method_name(names: &[&str], index: usize) -> String {
    names
        .get(index)
        .map_or_else(|| format!("op_{index}"), |name| (*name).to_string())
}

#[derive(Clone, Copy)]
struct ProcedureSpec<'a> {
    proto: Option<&'a str>,
    names: &'a [&'a str],
    minimum: usize,
}

fn counted_samples<'a>(
    values: &'a [u64],
    line_number: usize,
    key: &str,
    minimum: usize,
) -> Result<&'a [u64], String> {
    let Some((&declared, samples)) = values.split_first() else {
        return Err(format!("line {line_number}: {key} has no procedure count"));
    };
    let declared = usize::try_from(declared)
        .map_err(|_| format!("line {line_number}: {key} procedure count is too large"))?;
    if samples.len() != declared || declared < minimum {
        return Err(format!(
            "line {line_number}: {key} declares {declared} procedures but has {} values; minimum is {minimum}",
            samples.len()
        ));
    }
    Ok(samples)
}

fn push_counted_procedures<F: Copy>(
    counters: &mut Vec<CounterSample<F>>,
    family: F,
    values: &[u64],
    line_number: usize,
    key: &str,
    spec: ProcedureSpec<'_>,
) -> Result<(), String> {
    let ProcedureSpec {
        proto,
        names,
        minimum,
    } = spec;
    let samples = counted_samples(values, line_number, key, minimum)?;
    for (index, &value) in samples.iter().enumerate() {
        let method = method_name(names, index);
        if let Some(proto) = proto {
            push_counter(counters, family, &[proto, &method], value);
        } else {
            push_counter(counters, family, &[&method], value);
        }
    }
    Ok(())
}

fn parse_client_basic_line(
    snapshot: &mut ClientSnapshot,
    line_number: usize,
    key: &str,
    values: &[u64],
) -> Result<(), String> {
    match key {
        "net" => {
            require_len(line_number, key, values, 4)?;
            push_counter(
                &mut snapshot.counters,
                ClientFamily::Packets,
                &["udp"],
                values[1],
            );
            push_counter(
                &mut snapshot.counters,
                ClientFamily::Packets,
                &["tcp"],
                values[2],
            );
            push_counter(
                &mut snapshot.counters,
                ClientFamily::Connections,
                &[],
                values[3],
            );
        }
        "rpc" => {
            require_len(line_number, key, values, 3)?;
            push_counter(&mut snapshot.counters, ClientFamily::Rpcs, &[], values[0]);
            push_counter(
                &mut snapshot.counters,
                ClientFamily::Retransmissions,
                &[],
                values[1],
            );
            push_counter(
                &mut snapshot.counters,
                ClientFamily::AuthRefreshes,
                &[],
                values[2],
            );
        }
        _ => unreachable!("client basic keys are exhaustively matched"),
    }
    Ok(())
}

fn parse_client_procedure_line(
    snapshot: &mut ClientSnapshot,
    line_number: usize,
    key: &str,
    values: &[u64],
) -> Result<(), String> {
    if key == "proc4" {
        let samples = counted_samples(values, line_number, key, 0)?;
        if snapshot.v4_slots.replace(samples.len()).is_some() {
            return Err(format!("line {line_number}: duplicate NFSv4 client table"));
        }
        for (index, &value) in samples.iter().enumerate() {
            push_counter(
                &mut snapshot.counters,
                ClientFamily::V4Procedures,
                &[&index.to_string()],
                value,
            );
        }
        return Ok(());
    }
    let spec = match key {
        "proc2" => ProcedureSpec {
            proto: Some("2"),
            names: V2_METHODS,
            minimum: V2_METHODS.len(),
        },
        "proc3" => ProcedureSpec {
            proto: Some("3"),
            names: V3_METHODS,
            minimum: V3_METHODS.len(),
        },
        _ => unreachable!("client procedure keys are exhaustively matched"),
    };
    push_counted_procedures(
        &mut snapshot.counters,
        ClientFamily::Requests,
        values,
        line_number,
        key,
        spec,
    )
}

fn parse_client(contents: &str) -> Result<ClientSnapshot, String> {
    let mut snapshot = ClientSnapshot::default();
    for (line_index, line) in contents.lines().enumerate() {
        let line_number = line_index + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let key = fields
            .next()
            .ok_or_else(|| format!("line {line_number}: missing metric key"))?;
        let raw = fields.collect::<Vec<_>>();
        match key {
            "net" | "rpc" => {
                let values = parse_u64_values(line_number, key, &raw)?;
                parse_client_basic_line(&mut snapshot, line_number, key, &values)?;
            }
            "proc2" | "proc3" | "proc4" => {
                let values = parse_u64_values(line_number, key, &raw)?;
                parse_client_procedure_line(&mut snapshot, line_number, key, &values)?;
            }
            _ => {
                if debug_enabled() {
                    eprintln!("nfs: ignoring unknown metric line {key:?}");
                }
            }
        }
    }
    if snapshot.counters.is_empty() {
        return Err("no recognized NFS client metrics found".to_string());
    }
    validate_counter_samples(&snapshot.counters)?;
    Ok(snapshot)
}

fn parse_server_thread(
    snapshot: &mut ServerSnapshot,
    line_number: usize,
    raw: &[&str],
) -> Result<(), String> {
    let Some(threads) = raw.first() else {
        return Err(format!("line {line_number}: th has no thread count"));
    };
    snapshot.server_threads = Some(threads.parse::<u64>().map_err(|error| {
        format!("line {line_number}: invalid nfsd thread count {threads:?}: {error}")
    })?);
    Ok(())
}

fn parse_server_cache_io_line(
    snapshot: &mut ServerSnapshot,
    line_number: usize,
    key: &str,
    values: &[u64],
) -> Result<(), String> {
    match key {
        "rc" => {
            require_len(line_number, key, values, 3)?;
            for (family, value) in [
                (ServerFamily::ReplyCacheHits, values[0]),
                (ServerFamily::ReplyCacheMisses, values[1]),
                (ServerFamily::ReplyCacheNoCache, values[2]),
            ] {
                push_counter(&mut snapshot.counters, family, &[], value);
            }
        }
        "fh" => {
            require_len(line_number, key, values, 5)?;
            push_counter(
                &mut snapshot.counters,
                ServerFamily::FileHandlesStale,
                &[],
                values[0],
            );
        }
        "io" => {
            require_len(line_number, key, values, 2)?;
            push_counter(
                &mut snapshot.counters,
                ServerFamily::DiskBytesRead,
                &[],
                values[0],
            );
            push_counter(
                &mut snapshot.counters,
                ServerFamily::DiskBytesWritten,
                &[],
                values[1],
            );
        }
        "ra" => {
            require_len(line_number, key, values, 12)?;
            snapshot.read_ahead_cache_size_blocks = Some(values[0]);
            push_counter(
                &mut snapshot.counters,
                ServerFamily::ReadAheadNotFound,
                &[],
                values[11],
            );
        }
        _ => unreachable!("server cache/I/O keys are exhaustively matched"),
    }
    Ok(())
}

fn parse_server_network_rpc_line(
    snapshot: &mut ServerSnapshot,
    line_number: usize,
    key: &str,
    values: &[u64],
) -> Result<(), String> {
    match key {
        "net" => {
            require_len(line_number, key, values, 4)?;
            push_counter(
                &mut snapshot.counters,
                ServerFamily::Packets,
                &["udp"],
                values[1],
            );
            push_counter(
                &mut snapshot.counters,
                ServerFamily::Packets,
                &["tcp"],
                values[2],
            );
            push_counter(
                &mut snapshot.counters,
                ServerFamily::Connections,
                &[],
                values[3],
            );
        }
        "rpc" => {
            require_len(line_number, key, values, 5)?;
            push_counter(
                &mut snapshot.counters,
                ServerFamily::ServerRpcs,
                &[],
                values[0],
            );
            for (error, value) in [("fmt", values[2]), ("auth", values[3]), ("cInt", values[4])] {
                push_counter(
                    &mut snapshot.counters,
                    ServerFamily::RpcErrors,
                    &[error],
                    value,
                );
            }
        }
        _ => unreachable!("server network/RPC keys are exhaustively matched"),
    }
    Ok(())
}

fn parse_server_procedure_line(
    snapshot: &mut ServerSnapshot,
    line_number: usize,
    key: &str,
    values: &[u64],
) -> Result<(), String> {
    if key == "wdeleg_getattr" {
        require_len(line_number, key, values, 1)?;
        push_counter(
            &mut snapshot.counters,
            ServerFamily::WriteDelegationGetattr,
            &[],
            values[0],
        );
        return Ok(());
    }
    let spec = match key {
        "proc2" => ProcedureSpec {
            proto: Some("2"),
            names: V2_METHODS,
            minimum: V2_METHODS.len(),
        },
        "proc3" => ProcedureSpec {
            proto: Some("3"),
            names: V3_METHODS,
            minimum: V3_METHODS.len(),
        },
        "proc4" => ProcedureSpec {
            proto: Some("4"),
            names: &["Null", "Compound"],
            minimum: 2,
        },
        "proc4ops" => ProcedureSpec {
            proto: None,
            names: SERVER_V4_METHODS,
            minimum: 0,
        },
        _ => unreachable!("server procedure keys are exhaustively matched"),
    };
    push_counted_procedures(
        &mut snapshot.counters,
        if key == "proc4ops" {
            ServerFamily::V4Operations
        } else {
            ServerFamily::Requests
        },
        values,
        line_number,
        key,
        spec,
    )
}

fn parse_server(contents: &str) -> Result<ServerSnapshot, String> {
    let mut snapshot = ServerSnapshot::default();
    let mut seen = HashSet::new();
    for (line_index, line) in contents.lines().enumerate() {
        let line_number = line_index + 1;
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let key = fields
            .next()
            .ok_or_else(|| format!("line {line_number}: missing metric key"))?;
        if matches!(key, "th" | "ra") && !seen.insert(key) {
            return Err(format!(
                "line {line_number}: duplicate NFS server row {key:?}"
            ));
        }
        let raw = fields.collect::<Vec<_>>();
        if key == "th" {
            parse_server_thread(&mut snapshot, line_number, &raw)?;
            continue;
        }
        match key {
            "rc" | "fh" | "io" | "ra" => {
                let values = parse_u64_values(line_number, key, &raw)?;
                parse_server_cache_io_line(&mut snapshot, line_number, key, &values)?;
            }
            "net" | "rpc" => {
                let values = parse_u64_values(line_number, key, &raw)?;
                parse_server_network_rpc_line(&mut snapshot, line_number, key, &values)?;
            }
            "proc2" | "proc3" | "proc4" | "proc4ops" | "wdeleg_getattr" => {
                let values = parse_u64_values(line_number, key, &raw)?;
                parse_server_procedure_line(&mut snapshot, line_number, key, &values)?;
            }
            _ => {
                if debug_enabled() {
                    eprintln!("nfsd: ignoring unknown metric line {key:?}");
                }
            }
        }
    }
    if snapshot.counters.is_empty() && snapshot.server_threads.is_none() {
        return Err("no recognized NFS server metrics found".to_string());
    }
    validate_counter_samples(&snapshot.counters)?;
    Ok(snapshot)
}

// The kernel emits one mountstats row per cl_procinfo slot in index order.
// Mount paths may contain non-UTF-8 bytes; only parse the RPC metadata and
// operation rows, not unrelated mount descriptions.
fn v4_names_from_mountstats(contents: &[u8]) -> Result<Option<Vec<String>>, String> {
    let mut result = None;
    let mut names = Vec::new();
    let mut v4 = false;
    let mut in_ops = false;
    for line in contents
        .split(|&byte| byte == b'\n')
        .map(<[u8]>::trim_ascii)
    {
        if line.is_empty() || line.starts_with(b"device ") {
            if in_ops {
                merge_v4_names(&mut result, std::mem::take(&mut names))?;
            }
            v4 = false;
            in_ops = false;
        } else if line.starts_with(b"RPC iostats version:") {
            let header = std::str::from_utf8(line).map_err(|error| error.to_string())?;
            v4 = header
                .split_once("p/v:")
                .is_some_and(|(_, fields)| fields.split_whitespace().next() == Some("100003/4"));
        } else if v4 && line == b"per-op statistics" {
            in_ops = true;
        } else if in_ops {
            let line = std::str::from_utf8(line).map_err(|error| error.to_string())?;
            let (name, values) = line
                .split_once(':')
                .ok_or_else(|| format!("invalid NFSv4 mountstats operation row {line:?}"))?;
            let name = name.trim();
            if name.is_empty()
                || !name
                    .bytes()
                    .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
                || values.split_whitespace().next().is_none()
            {
                return Err(format!("invalid NFSv4 mountstats operation row {line:?}"));
            }
            if name.bytes().all(|byte| byte.is_ascii_digit()) {
                let index = name.parse::<usize>().map_err(|error| error.to_string())?;
                if index != names.len() {
                    return Err(format!("invalid numeric NFSv4 mountstats slot {name:?}"));
                }
                names.push(format!("op_{index}"));
            } else {
                names.push(name.to_owned());
            }
        }
    }
    if in_ops {
        merge_v4_names(&mut result, names)?;
    }
    Ok(result)
}

fn merge_v4_names(result: &mut Option<Vec<String>>, names: Vec<String>) -> Result<(), String> {
    if names.is_empty() {
        return Err("empty NFSv4 mountstats operation table".to_owned());
    }
    if let Some(previous) = result.as_ref() {
        if *previous != names {
            return Err("conflicting NFSv4 mountstats operation tables".to_owned());
        }
    } else {
        *result = Some(names);
    }
    Ok(())
}

type V4Names = Option<Vec<String>>;
static V4_NAMES_REFRESH: Mutex<RefreshState<V4Names>> = Mutex::new(RefreshState::new());

fn collect_v4_names() -> Result<V4Names, String> {
    let contents =
        fs::read("/proc/self/mountstats").map_err(|error| format!("read mountstats: {error}"))?;
    v4_names_from_mountstats(&contents)
}

fn publish_slot_names(metric: &GaugeVec, count: usize, resolved: Option<&[String]>) {
    metric.reset();
    for index in 0..count {
        let slot = index.to_string();
        let fallback;
        let name = if let Some(name) = resolved
            .and_then(|names| names.get(index))
            .map(String::as_str)
            .or_else(|| CLIENT_V4_COMMON_PREFIX.get(index).copied())
        {
            name
        } else {
            fallback = format!("op_{index}");
            &fallback
        };
        metric.with_label_values(&[&slot, name]).set(1.0);
    }
}

struct ClientMetrics {
    packets_total: CounterVec,
    connections_total: CounterVec,
    rpcs_total: CounterVec,
    rpc_retransmissions_total: CounterVec,
    rpc_authentication_refreshes_total: CounterVec,
    requests_total: CounterVec,
    v4_procedures_total: CounterVec,
    v4_procedure_info: GaugeVec,
    v4_names: Mutex<Option<Vec<String>>>,
    previous: Mutex<HashMap<CounterKey<ClientFamily>, u64>>,
}

impl ClientMetrics {
    fn new() -> Self {
        Self {
            packets_total: prometheus::register_counter_vec!(
                "nfs_packets_total",
                "Total NFS network packets by protocol type.",
                &["protocol"]
            )
            .or_exit("nfs_packets_total"),
            connections_total: prometheus::register_counter_vec!(
                "nfs_connections_total",
                "Total number of NFS TCP connections.",
                &[]
            )
            .or_exit("nfs_connections_total"),
            rpcs_total: prometheus::register_counter_vec!(
                "nfs_rpcs_total",
                "Total number of NFS RPCs performed.",
                &[]
            )
            .or_exit("nfs_rpcs_total"),
            rpc_retransmissions_total: prometheus::register_counter_vec!(
                "nfs_rpc_retransmissions_total",
                "Total number of NFS RPC retransmissions performed.",
                &[]
            )
            .or_exit("nfs_rpc_retransmissions_total"),
            rpc_authentication_refreshes_total: prometheus::register_counter_vec!(
                "nfs_rpc_authentication_refreshes_total",
                "Total number of NFS RPC authentication refreshes performed.",
                &[]
            )
            .or_exit("nfs_rpc_authentication_refreshes_total"),
            requests_total: prometheus::register_counter_vec!(
                "nfs_requests_total",
                "Number of NFSv2/v3 client procedures invoked.",
                &["proto", "method"]
            )
            .or_exit("nfs_requests_total"),
            v4_procedures_total: prometheus::register_counter_vec!(
                "nfs_client_v4_procedures_total",
                "Cumulative NFSv4 client procedures by Linux kernel slot.",
                &["slot"]
            )
            .or_exit("nfs_client_v4_procedures_total"),
            v4_procedure_info: prometheus::register_gauge_vec!(
                "nfs_client_v4_procedure_info",
                "Mapping of NFSv4 client kernel procedure slots to operation names.",
                &["slot", "method"]
            )
            .or_exit("nfs_client_v4_procedure_info"),
            v4_names: Mutex::new(None),
            previous: Mutex::new(HashMap::new()),
        }
    }

    const fn counter_vec(&self, family: ClientFamily) -> &CounterVec {
        match family {
            ClientFamily::Packets => &self.packets_total,
            ClientFamily::Connections => &self.connections_total,
            ClientFamily::Rpcs => &self.rpcs_total,
            ClientFamily::Retransmissions => &self.rpc_retransmissions_total,
            ClientFamily::AuthRefreshes => &self.rpc_authentication_refreshes_total,
            ClientFamily::Requests => &self.requests_total,
            ClientFamily::V4Procedures => &self.v4_procedures_total,
        }
    }

    fn publish_v4_names(&self, count: Option<usize>) -> CollectionReport {
        let Some(count) = count else {
            self.v4_procedure_info.reset();
            return CollectionReport::success();
        };
        // Mountstats can call filesystem-specific code; never read it on the
        // serialized scrape path. A name discovery failure does not invalidate
        // the numeric procedure counters.
        let mut report = poll_background(
            &V4_NAMES_REFRESH,
            Duration::from_secs(60),
            "nfs_v4_names",
            || collect_v4_names,
            |names, _| {
                let Some(names) = names else {
                    return CollectionReport::success();
                };
                if names.len() != count {
                    return CollectionReport::error();
                }
                let Ok(mut cached) = self.v4_names.lock() else {
                    return CollectionReport::error();
                };
                *cached = Some(names);
                CollectionReport::success()
            },
        );
        let Ok(names) = self.v4_names.lock() else {
            report.record_error();
            publish_slot_names(&self.v4_procedure_info, count, None);
            return report;
        };
        let names = names.as_deref().filter(|names| names.len() == count);
        publish_slot_names(&self.v4_procedure_info, count, names);
        report
    }

    fn apply(&self, snapshot: ClientSnapshot) -> CollectionReport {
        let mut report = self.publish_v4_names(snapshot.v4_slots);
        report.merge(apply_counter_samples(
            &self.previous,
            snapshot.counters,
            |family| self.counter_vec(family),
            |_| false,
            "nfs",
        ));
        report
    }

    fn clear(&self) -> CollectionReport {
        self.v4_procedure_info.reset();
        apply_counter_samples(
            &self.previous,
            Vec::new(),
            |family| self.counter_vec(family),
            |_| false,
            "nfs",
        )
    }
}

struct ServerMetrics {
    reply_cache_hits_total: CounterVec,
    reply_cache_misses_total: CounterVec,
    reply_cache_nocache_total: CounterVec,
    file_handles_stale_total: CounterVec,
    disk_bytes_read_total: CounterVec,
    disk_bytes_written_total: CounterVec,
    read_ahead_cache_not_found_total: CounterVec,
    packets_total: CounterVec,
    connections_total: CounterVec,
    rpc_errors_total: CounterVec,
    server_rpcs_total: CounterVec,
    requests_total: CounterVec,
    v4_operations_total: CounterVec,
    write_delegation_getattr_total: CounterVec,
    server_threads: GaugeVec,
    read_ahead_cache_size_blocks: GaugeVec,
    previous: Mutex<HashMap<CounterKey<ServerFamily>, u64>>,
}

impl ServerMetrics {
    fn new() -> Self {
        Self {
            reply_cache_hits_total: counter_vec(
                "nfsd_reply_cache_hits_total",
                "Total NFSd reply cache hits.",
                &[],
            ),
            reply_cache_misses_total: counter_vec(
                "nfsd_reply_cache_misses_total",
                "Total NFSd reply cache misses.",
                &[],
            ),
            reply_cache_nocache_total: counter_vec(
                "nfsd_reply_cache_nocache_total",
                "Total NFSd reply cache non-cacheable operations.",
                &[],
            ),
            file_handles_stale_total: counter_vec(
                "nfsd_file_handles_stale_total",
                "Total number of NFSd stale file handles.",
                &[],
            ),
            disk_bytes_read_total: counter_vec(
                "nfsd_disk_bytes_read_total",
                "Total NFSd bytes read.",
                &[],
            ),
            disk_bytes_written_total: counter_vec(
                "nfsd_disk_bytes_written_total",
                "Total NFSd bytes written.",
                &[],
            ),
            read_ahead_cache_not_found_total: counter_vec(
                "nfsd_read_ahead_cache_not_found_total",
                "Total NFSd read-ahead cache misses.",
                &[],
            ),
            packets_total: counter_vec(
                "nfsd_packets_total",
                "Total NFSd network packets by protocol type.",
                &["proto"],
            ),
            connections_total: counter_vec(
                "nfsd_connections_total",
                "Total number of NFSd TCP connections.",
                &[],
            ),
            rpc_errors_total: counter_vec(
                "nfsd_rpc_errors_total",
                "Total number of NFSd RPC errors by error type.",
                &["error"],
            ),
            server_rpcs_total: counter_vec(
                "nfsd_server_rpcs_total",
                "Total number of NFSd RPCs.",
                &[],
            ),
            requests_total: counter_vec(
                "nfsd_requests_total",
                "Total number of NFSd RPC requests by protocol and method.",
                &["proto", "method"],
            ),
            v4_operations_total: prometheus::register_counter_vec!(
                "nfsd_v4_operations_total",
                "Cumulative NFSv4 server compound operations by protocol opcode.",
                &["operation"]
            )
            .or_exit("nfsd_v4_operations_total"),
            write_delegation_getattr_total: prometheus::register_counter_vec!(
                "nfsd_write_delegation_getattr_total",
                "Cumulative NFSv4 server write-delegation GETATTR callbacks.",
                &[]
            )
            .or_exit("nfsd_write_delegation_getattr_total"),
            server_threads: prometheus::register_gauge_vec!(
                "nfsd_server_threads",
                "Number of NFSd kernel threads currently running.",
                &[]
            )
            .or_exit("nfsd_server_threads"),
            read_ahead_cache_size_blocks: prometheus::register_gauge_vec!(
                "nfsd_read_ahead_cache_size_blocks",
                "NFSd read-ahead cache size in blocks.",
                &[]
            )
            .or_exit("nfsd_read_ahead_cache_size_blocks"),
            previous: Mutex::new(HashMap::new()),
        }
    }

    const fn counter_vec(&self, family: ServerFamily) -> &CounterVec {
        match family {
            ServerFamily::ReplyCacheHits => &self.reply_cache_hits_total,
            ServerFamily::ReplyCacheMisses => &self.reply_cache_misses_total,
            ServerFamily::ReplyCacheNoCache => &self.reply_cache_nocache_total,
            ServerFamily::FileHandlesStale => &self.file_handles_stale_total,
            ServerFamily::DiskBytesRead => &self.disk_bytes_read_total,
            ServerFamily::DiskBytesWritten => &self.disk_bytes_written_total,
            ServerFamily::ReadAheadNotFound => &self.read_ahead_cache_not_found_total,
            ServerFamily::Packets => &self.packets_total,
            ServerFamily::Connections => &self.connections_total,
            ServerFamily::RpcErrors => &self.rpc_errors_total,
            ServerFamily::ServerRpcs => &self.server_rpcs_total,
            ServerFamily::Requests => &self.requests_total,
            ServerFamily::V4Operations => &self.v4_operations_total,
            ServerFamily::WriteDelegationGetattr => &self.write_delegation_getattr_total,
        }
    }

    fn apply(&self, snapshot: ServerSnapshot) -> CollectionReport {
        self.server_threads.reset();
        if let Some(value) = snapshot.server_threads {
            self.server_threads
                .with_label_values(&[] as &[&str])
                .set(prometheus_u64(value));
        }
        self.read_ahead_cache_size_blocks.reset();
        if let Some(value) = snapshot.read_ahead_cache_size_blocks {
            self.read_ahead_cache_size_blocks
                .with_label_values(&[] as &[&str])
                .set(prometheus_u64(value));
        }
        apply_counter_samples(
            &self.previous,
            snapshot.counters,
            |family| self.counter_vec(family),
            |_| false,
            "nfsd",
        )
    }

    fn clear(&self) -> CollectionReport {
        self.server_threads.reset();
        self.read_ahead_cache_size_blocks.reset();
        apply_counter_samples(
            &self.previous,
            Vec::new(),
            |family| self.counter_vec(family),
            |_| false,
            "nfsd",
        )
    }
}

fn counter_vec(name: &'static str, help: &'static str, labels: &[&str]) -> CounterVec {
    prometheus::register_counter_vec!(name, help, labels).or_exit(name)
}

static CLIENT_METRICS: OnceLock<ClientMetrics> = OnceLock::new();
static SERVER_METRICS: OnceLock<ServerMetrics> = OnceLock::new();

fn client_metrics() -> &'static ClientMetrics {
    CLIENT_METRICS.get_or_init(ClientMetrics::new)
}

fn server_metrics() -> &'static ServerMetrics {
    SERVER_METRICS.get_or_init(ServerMetrics::new)
}

fn update_from_path<T>(
    path: &Path,
    source: &str,
    parse: impl FnOnce(&str) -> Result<T, String>,
    apply: impl FnOnce(T) -> CollectionReport,
    clear: impl FnOnce() -> CollectionReport,
) -> CollectionReport {
    let contents = match crate::sysfs::read_optional_text(path) {
        Ok(Some(contents)) => contents,
        Ok(None) => return clear(),
        Err(error) => {
            if debug_enabled() {
                eprintln!("{source}: failed to read {}: {error}", path.display());
            }
            return CollectionReport::error();
        }
    };
    match parse(&contents) {
        Ok(snapshot) => apply(snapshot),
        Err(error) => {
            if debug_enabled() {
                eprintln!("{source}: failed to parse {}: {error}", path.display());
            }
            CollectionReport::error()
        }
    }
}

pub fn update_client_metrics() -> CollectionReport {
    update_from_path(
        Path::new(NFS_PATH),
        "nfs",
        parse_client,
        |snapshot| client_metrics().apply(snapshot),
        || client_metrics().clear(),
    )
}

pub fn update_server_metrics() -> CollectionReport {
    update_from_path(
        Path::new(NFSD_PATH),
        "nfsd",
        parse_server,
        |snapshot| server_metrics().apply(snapshot),
        || server_metrics().clear(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLIENT_FIXTURE: &str = "net 18628 0 18628 6\nrpc 4329785 0 4338291\nproc2 18 2 69 0 0 4410 0 0 0 0 0 0 0 0 0 0 0 99 2\nproc3 22 1 4084749 29200 94754 32580 186 47747 7981 8639 0 6356 0 6962 0 7958 0 0 241 4 4 2 39\nproc4 61 1 0 0 0 0 0 0 0 0 0 0 1 1 0 0 0 0 0 0 0 2 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\n";
    const SERVER_FIXTURE: &str = "rc 0 6 18622\nfh 0 0 0 0 0\nio 157286400 0\nth 8 0 0.000 0.000 0.000 0.000 0.000 0.000 0.000 0.000 0.000 0.000\nra 32 0 0 0 0 0 0 0 0 0 0 0\nnet 18628 0 18628 6\nrpc 18628 0 0 0 0\nproc2 18 2 69 0 0 4410 0 0 0 0 0 0 0 0 0 0 0 99 2\nproc3 22 2 112 0 2719 111 0 0 0 0 0 0 0 0 0 0 0 27 216 0 2 1 0\nproc4 2 2 10853\nproc4ops 72 0 0 0 1098 2 0 0 0 0 8179 5896 0 0 0 0 5900 0 0 2 0 2 0 9609 0 2 150 1272 0 0 0 1236 0 0 0 0 3 3 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0\nwdeleg_getattr 16\n";

    fn find_client(
        snapshot: &ClientSnapshot,
        family: ClientFamily,
        labels: &[&str],
    ) -> Option<u64> {
        snapshot.counters.iter().find_map(|sample| {
            (sample.key.family == family
                && sample
                    .key
                    .labels
                    .iter()
                    .map(String::as_str)
                    .eq(labels.iter().copied()))
            .then_some(sample.value)
        })
    }

    fn find_server(
        snapshot: &ServerSnapshot,
        family: ServerFamily,
        labels: &[&str],
    ) -> Option<u64> {
        snapshot.counters.iter().find_map(|sample| {
            (sample.key.family == family
                && sample
                    .key
                    .labels
                    .iter()
                    .map(String::as_str)
                    .eq(labels.iter().copied()))
            .then_some(sample.value)
        })
    }

    #[test]
    fn parses_upstream_client_fixture() {
        let snapshot = parse_client(CLIENT_FIXTURE).unwrap();
        assert_eq!(
            find_client(&snapshot, ClientFamily::Packets, &["tcp"]),
            Some(18_628)
        );
        assert_eq!(
            find_client(&snapshot, ClientFamily::Connections, &[]),
            Some(6)
        );
        assert_eq!(
            find_client(&snapshot, ClientFamily::Rpcs, &[]),
            Some(4_329_785)
        );
        assert_eq!(
            find_client(&snapshot, ClientFamily::Requests, &["3", "GetAttr"]),
            Some(4_084_749)
        );
        assert_eq!(
            find_client(&snapshot, ClientFamily::V4Procedures, &["12"]),
            Some(1)
        );
        assert_eq!(
            find_client(&snapshot, ClientFamily::V4Procedures, &["58"]),
            Some(0)
        );
    }

    #[test]
    fn client_v4_short_lists_do_not_fabricate_unreported_operations() {
        let short = parse_client("proc4 2 7 8\n").unwrap();
        assert_eq!(
            find_client(&short, ClientFamily::V4Procedures, &["0"]),
            Some(7)
        );
        assert_eq!(
            find_client(&short, ClientFamily::V4Procedures, &["2"]),
            None
        );
        let future = parse_client(&format!(
            "proc4 {} {}\n",
            CLIENT_V4_COMMON_PREFIX.len() + 1,
            std::iter::repeat_n("1", CLIENT_V4_COMMON_PREFIX.len() + 1)
                .collect::<Vec<_>>()
                .join(" ")
        ))
        .unwrap();
        assert_eq!(
            find_client(
                &future,
                ClientFamily::V4Procedures,
                &[CLIENT_V4_COMMON_PREFIX.len().to_string().as_str()]
            ),
            Some(1)
        );
    }

    #[test]
    fn mountstats_names_are_ordered_and_ignore_other_protocols_and_mount_paths() {
        let table = b"device x mounted on /x with fstype nfs3\n RPC iostats version: 1.1 p/v: 100003/3 (nfs)\n per-op statistics\n NULL: 0 0\n\ndevice \xff mounted on /x with fstype nfs4\n RPC iostats version: 1.1 p/v: 100003/4 (nfs)\n per-op statistics\n NULL: 0 0\n READ: 1 1\n ZERO_RANGE: 0 0\n LAYOUTSTATS: 1 1\n";
        let names = v4_names_from_mountstats(table).unwrap().unwrap();
        assert_eq!(names, ["NULL", "READ", "ZERO_RANGE", "LAYOUTSTATS"]);
        assert_eq!(
            v4_names_from_mountstats(b"device local mounted on / with fstype zfs").unwrap(),
            None
        );
        let mut conflicting = table.to_vec();
        conflicting.extend_from_slice(b"\ndevice y mounted on /y with fstype nfs4\n RPC iostats version: 1.1 p/v: 100003/4 (nfs)\n per-op statistics\n NULL: 0\n READ: 0\n LAYOUTSTATS: 0\n ZERO_RANGE: 0\n");
        assert!(v4_names_from_mountstats(&conflicting).is_err());
    }

    #[test]
    fn ambiguous_tail_names_do_not_change_numeric_counter_identity() {
        let metric = GaugeVec::new(
            prometheus::Opts::new("test_nfs_slot_info", "test"),
            &["slot", "method"],
        )
        .unwrap();
        let count = CLIENT_V4_COMMON_PREFIX.len() + 2;
        assert_eq!(CLIENT_V4_COMMON_PREFIX[44], "LAYOUTGET");
        assert_eq!(CLIENT_V4_COMMON_PREFIX[45], "GETDEVICEINFO");
        publish_slot_names(&metric, count, None);
        assert_eq!(metric.with_label_values(&["57", "op_57"]).get(), 1.0);
        let mut resolved = CLIENT_V4_COMMON_PREFIX
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        resolved.extend(["ZERO_RANGE".to_owned(), "LAYOUTSTATS".to_owned()]);
        publish_slot_names(&metric, count, Some(&resolved));
        assert_eq!(metric.with_label_values(&["57", "ZERO_RANGE"]).get(), 1.0);
        let families = prometheus::core::Collector::collect(&metric);
        assert_eq!(families[0].get_metric().len(), count);
    }

    #[test]
    fn server_rpc_requests_and_compound_operations_are_distinct() {
        let snapshot =
            parse_server("proc4 2 2 7\nproc4ops 5 0 0 0 9 10\nwdeleg_getattr 4\n").unwrap();
        assert_eq!(
            find_server(&snapshot, ServerFamily::Requests, &["4", "Compound"]),
            Some(7)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::V4Operations, &["ACCESS"]),
            Some(9)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::V4Operations, &["CLOSE"]),
            Some(10)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::WriteDelegationGetattr, &[]),
            Some(4)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::Requests, &["4", "ACCESS"]),
            None
        );
    }

    #[test]
    fn parses_upstream_server_fixture_and_retains_new_v4_ops() {
        let snapshot = parse_server(SERVER_FIXTURE).unwrap();
        assert_eq!(snapshot.server_threads, Some(8));
        assert_eq!(snapshot.read_ahead_cache_size_blocks, Some(32));
        assert_eq!(
            find_server(&snapshot, ServerFamily::DiskBytesRead, &[]),
            Some(157_286_400)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::Packets, &["tcp"]),
            Some(18_628)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::V4Operations, &["GETATTR"]),
            Some(8_179)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::WriteDelegationGetattr, &[]),
            Some(16)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::V4Operations, &["BACKCHANNEL_CTL"]),
            Some(0)
        );
        assert_eq!(
            find_server(&snapshot, ServerFamily::V4Operations, &["CLONE"]),
            Some(0)
        );
    }

    #[test]
    fn malformed_known_lines_are_rejected_but_unknown_lines_are_ignored() {
        assert!(parse_client("rpc 1 2\n").is_err());
        assert!(parse_server("rc 1 2\n").is_err());
        assert!(parse_client("future text 2.5 nope\nrpc 1 2 3\n").is_ok());
        assert!(parse_server("future text 2.5 nope\nth 4\n").is_ok());
    }

    #[test]
    fn rejects_duplicate_series_before_counter_accumulation() {
        assert!(parse_client("rpc 1 2 3\nrpc 4 5 6\n").is_err());
        assert!(parse_client("proc4 2 1 2\nproc4 2 3 4\n").is_err());
        assert!(parse_server("th 1\nth 2\n").is_err());
        assert!(parse_server("rc 1 2 3\nrc 4 5 6\n").is_err());
    }

    #[test]
    fn read_failure_retains_snapshot_but_missing_file_clears() {
        use std::{cell::Cell, fs};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("nfs");
        let applied = Cell::new(0);
        let cleared = Cell::new(0);
        let update = || {
            update_from_path(
                &path,
                "test-nfs",
                parse_client,
                |_| {
                    applied.set(applied.get() + 1);
                    CollectionReport::success()
                },
                || {
                    cleared.set(cleared.get() + 1);
                    CollectionReport::success()
                },
            )
        };
        fs::write(&path, "rpc 1 2 3\n").unwrap();
        assert!(update().is_success());
        fs::write(&path, "invalid").unwrap();
        assert!(!update().is_success());
        assert_eq!(applied.get(), 1);
        assert_eq!(cleared.get(), 0);
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(!update().is_success());
        assert_eq!(cleared.get(), 0);
        fs::remove_dir(&path).unwrap();
        assert!(update().is_success());
        assert_eq!(cleared.get(), 1);
    }
}
