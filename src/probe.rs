use serde::Deserialize;
use std::net::IpAddr;
use std::process::Command;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct PingResult {
    pub success: bool,
    pub rtt_seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraceHop {
    pub hop: u32,
    pub address: Option<String>,
    pub rtt_seconds: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TraceResult {
    pub success: bool,
    pub reached: bool,
    pub hops: Vec<TraceHop>,
}

#[derive(Debug, Deserialize)]
struct MtrDocument {
    report: MtrReport,
}

#[derive(Debug, Deserialize)]
struct MtrReport {
    mtr: MtrMetadata,
    hubs: Vec<MtrHub>,
}

#[derive(Debug, Deserialize)]
struct MtrMetadata {
    dst: String,
}

#[derive(Debug, Deserialize)]
struct MtrHub {
    count: u32,
    host: String,
    #[serde(rename = "Loss%")]
    loss_percent: f64,
    #[serde(rename = "Last")]
    last_ms: f64,
}

fn parse_ping_rtt(output: &str) -> Option<f64> {
    output.lines().find_map(|line| {
        let marker = " time=";
        let start = line.find(marker)? + marker.len();
        let tail = &line[start..];
        let end = tail.find(" ms")?;
        tail[..end]
            .parse::<f64>()
            .ok()
            .filter(|ms| ms.is_finite() && *ms >= 0.0)
            .map(|ms| ms / 1_000.0)
    })
}

pub fn run_ping(binary: &str, address: &str, timeout: Duration) -> Result<PingResult, String> {
    let timeout_secs = timeout.as_secs_f64().ceil().max(1.0);
    let mut command = Command::new(binary);
    let _command = command.env("LC_ALL", "C").args([
        "-n",
        "-c",
        "1",
        "-W",
        &timeout_secs.to_string(),
        "--",
        address,
    ]);
    match crate::subprocess::run_bounded(
        command,
        timeout + Duration::from_secs(1),
        64 * 1024,
        "ping",
    ) {
        Ok(output) => Ok(PingResult {
            success: true,
            rtt_seconds: parse_ping_rtt(&output),
        }),
        Err(error) if error.exit_code() == Some(1) => Ok(PingResult {
            success: false,
            rtt_seconds: None,
        }),
        Err(error) => Err(error.to_string()),
    }
}

fn parse_mtr(output: &str) -> Result<TraceResult, String> {
    let document: MtrDocument =
        serde_json::from_str(output).map_err(|error| format!("parse mtr JSON: {error}"))?;
    let destination = document.report.mtr.dst;
    let mut reached = false;
    let hops = document
        .report
        .hubs
        .into_iter()
        .map(|hub| {
            let responsive = hub.loss_percent < 100.0 && hub.host != "???";
            if responsive && hub.host == destination {
                reached = true;
            }
            TraceHop {
                hop: hub.count,
                address: responsive.then_some(hub.host),
                rtt_seconds: responsive.then_some(hub.last_ms / 1_000.0),
            }
        })
        .collect();
    Ok(TraceResult {
        success: true,
        reached,
        hops,
    })
}

fn traceroute_target(address: &str, timeout: Duration) -> Result<String, String> {
    if let Ok(ip) = address.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    // getaddrinfo inside this process cannot be cancelled. The system NSS
    // resolver command preserves normal host resolution but is killable under
    // the same deadline as the trace. getent is part of GNU libc-bin.
    let mut command = Command::new("getent");
    let _command = command.args(["--", "ahosts", address]);
    let output =
        crate::subprocess::run_bounded(command, timeout, 64 * 1024, "resolve traceroute target")
            .map_err(|error| format!("resolve traceroute target {address:?}: {error}"))?;
    parse_resolved_address(&output)
        .map(|ip| ip.to_string())
        .ok_or_else(|| format!("traceroute target {address:?} resolved to no addresses"))
}

fn parse_resolved_address(output: &str) -> Option<IpAddr> {
    output
        .lines()
        .find_map(|line| line.split_whitespace().next()?.parse().ok())
}

pub fn run_traceroute(
    binary: &str,
    address: &str,
    timeout: Duration,
    max_hops: u32,
) -> Result<TraceResult, String> {
    let started = Instant::now();
    let target = traceroute_target(address, timeout)?;
    let remaining = timeout
        .checked_sub(started.elapsed())
        .filter(|duration| !duration.is_zero())
        .ok_or_else(|| {
            format!(
                "traceroute timed out after {} ms resolving {address:?}",
                timeout.as_millis()
            )
        })?;
    let mut command = Command::new(binary);
    let _command = command.env("LC_ALL", "C").args([
        "--json",
        "-n",
        "-c",
        "1",
        "-m",
        &max_hops.to_string(),
        "--",
        &target,
    ]);
    let output = crate::subprocess::run_bounded(command, remaining, 512 * 1024, "mtr traceroute")
        .map_err(|error| error.to_string())?;
    parse_mtr(&output)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ping_rtt() {
        let output = "64 bytes from 1.1.1.1: icmp_seq=1 ttl=55 time=12.345 ms\n";
        assert_eq!(parse_ping_rtt(output), Some(0.012_345));
        assert_eq!(parse_ping_rtt(" time=NaN ms"), None);
        assert_eq!(parse_ping_rtt(" time=-1 ms"), None);
    }

    #[test]
    fn traceroute_target_preserves_numeric_addresses() {
        assert_eq!(
            traceroute_target("1.1.1.1", Duration::from_secs(1)),
            Ok("1.1.1.1".to_string())
        );
        assert_eq!(
            traceroute_target("2001:db8::1", Duration::from_secs(1)),
            Ok("2001:db8::1".to_string())
        );
    }

    #[test]
    fn parses_system_resolver_results_in_order() {
        assert_eq!(
            parse_resolved_address("2001:db8::1 STREAM example\n192.0.2.1 DGRAM example"),
            Some("2001:db8::1".parse().expect("IPv6 fixture"))
        );
        assert_eq!(parse_resolved_address("invalid STREAM example"), None);
    }

    #[test]
    fn ping_no_reply_is_distinct_from_command_error() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("test directory");
        let command = dir.path().join("ping");
        let path = command.to_str().expect("UTF-8 path");
        for (code, no_reply) in [(1, true), (2, false)] {
            std::fs::write(&command, format!("#!/bin/sh\nexit {code}\n")).expect("write fixture");
            std::fs::set_permissions(&command, std::fs::Permissions::from_mode(0o700))
                .expect("executable fixture");
            let result = run_ping(path, "localhost", Duration::from_secs(1));
            if no_reply {
                assert!(!result.expect("normal unreachable host").success);
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[test]
    fn parses_mtr_hops_without_using_address_in_rtt_identity() {
        let output = r#"{
          "report": {
            "mtr": {"dst":"1.1.1.1"},
            "hubs": [
              {"count":1,"host":"10.0.0.1","Loss%":0.0,"Last":1.5},
              {"count":2,"host":"???","Loss%":100.0,"Last":0.0},
              {"count":3,"host":"1.1.1.1","Loss%":0.0,"Last":20.25}
            ]
          }
        }"#;
        let trace = parse_mtr(output).unwrap();
        assert!(trace.reached);
        assert_eq!(trace.hops[0].rtt_seconds, Some(0.001_5));
        assert_eq!(trace.hops[1].address, None);
        assert_eq!(trace.hops[2].address.as_deref(), Some("1.1.1.1"));
    }
}
