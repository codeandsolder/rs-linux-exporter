use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::RegisterMetricResultExt;
use crate::sysfs::AttributeAvailability::{Optional, Required};
use crate::sysfs::{observe_attribute, parse_signed_display_u32, scan_entries};
use prometheus::{GaugeVec, Registry};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

const SYS_CLASS_NET: &str = "/sys/class/net";
const OPERSTATES: [&str; 7] = [
    "unknown",
    "notpresent",
    "down",
    "lowerlayerdown",
    "testing",
    "dormant",
    "up",
];
const DUPLEX_STATES: [&str; 3] = ["unknown", "half", "full"];
const AUTONEG_STATES: [&str; 3] = ["unknown", "off", "on"];

struct NetdevSysfsMetrics {
    operstate: GaugeVec,
    carrier: GaugeVec,
    carrier_changes: GaugeVec,
    dormant: GaugeVec,
    speed_mbps: GaugeVec,
    duplex: GaugeVec,
    autoneg: GaugeVec,
}

impl NetdevSysfsMetrics {
    fn new(registry: &Registry) -> Self {
        Self {
            operstate: prometheus::register_gauge_vec_with_registry!(
                "netdev_operstate",
                "Network interface operational state (1 for current state)",
                &["interface", "state"],
                registry
            )
            .or_exit("netdev_operstate"),
            carrier: prometheus::register_gauge_vec_with_registry!(
                "netdev_carrier",
                "Network interface carrier status (1 = link detected)",
                &["interface"],
                registry
            )
            .or_exit("netdev_carrier"),
            carrier_changes: prometheus::register_gauge_vec_with_registry!(
                "netdev_carrier_changes",
                "Network interface carrier change count",
                &["interface"],
                registry
            )
            .or_exit("netdev_carrier_changes"),
            dormant: prometheus::register_gauge_vec_with_registry!(
                "netdev_dormant",
                "Network interface dormant flag (1 = dormant)",
                &["interface"],
                registry
            )
            .or_exit("netdev_dormant"),
            speed_mbps: prometheus::register_gauge_vec_with_registry!(
                "netdev_speed_mbps",
                "Network interface speed in Mbps",
                &["interface"],
                registry
            )
            .or_exit("netdev_speed_mbps"),
            duplex: prometheus::register_gauge_vec_with_registry!(
                "netdev_duplex",
                "Network interface duplex (1 for current duplex)",
                &["interface", "duplex"],
                registry
            )
            .or_exit("netdev_duplex"),
            autoneg: prometheus::register_gauge_vec_with_registry!(
                "netdev_autoneg",
                "Network interface autonegotiation (1 for current state)",
                &["interface", "state"],
                registry
            )
            .or_exit("netdev_autoneg"),
        }
    }
}

static NETDEV_SYSFS_METRICS: OnceLock<NetdevSysfsMetrics> = OnceLock::new();

fn metrics() -> &'static NetdevSysfsMetrics {
    NETDEV_SYSFS_METRICS.get_or_init(|| NetdevSysfsMetrics::new(prometheus::default_registry()))
}

/// Maps the numeric autonegotiation flag onto the exported label values.
///
/// Where sysfs exposes `autoneg` at all it holds 0 or 1, so comparing against
/// "off"/"on" always fell through to "unknown". Drivers that report the words
/// directly are passed through unchanged.
fn normalized_autoneg(value: &str) -> &str {
    match value {
        "0" => "off",
        "1" => "on",
        other => other,
    }
}

fn normalized_state<'a>(value: &'a str, known: &[&'a str]) -> &'a str {
    if known.contains(&value) {
        value
    } else {
        "unknown"
    }
}

fn set_state_metric(metric: &GaugeVec, iface: &str, value: &str, known: &[&str]) {
    let state = normalized_state(value, known);
    for known_state in known {
        metric
            .with_label_values(&[iface, known_state])
            .set(if state == *known_state { 1.0 } else { 0.0 });
    }
}

fn should_skip_interface(name: &str, config: &AppConfig) -> bool {
    if config.ignore_ppp_interfaces && name.starts_with("ppp") {
        return true;
    }
    if config.ignore_veth_interfaces && (name.starts_with("veth") || name.starts_with("br-")) {
        return true;
    }
    false
}

fn update_interface(
    metrics: &NetdevSysfsMetrics,
    iface_path: &Path,
    iface: &str,
) -> CollectionReport {
    let mut report = CollectionReport::success();
    // In net/core/net-sysfs.c carrier/dormant/speed/duplex return EINVAL
    // when the link is administratively down or the driver lacks support.
    let link_optional = Optional(&[rustix::io::Errno::INVAL, rustix::io::Errno::NOTSUP]);
    let parse_text = |value: &str| (!value.is_empty()).then(|| value.to_ascii_lowercase());
    if let Some(state) = observe_attribute(
        &iface_path.join("operstate"),
        Required,
        parse_text,
        &mut report,
    ) {
        set_state_metric(&metrics.operstate, iface, &state, &OPERSTATES);
    }
    for (attribute, metric) in [("carrier", &metrics.carrier), ("dormant", &metrics.dormant)] {
        if let Some(value) = observe_attribute(
            &iface_path.join(attribute),
            link_optional,
            |value| match value {
                "0" => Some(false),
                "1" => Some(true),
                _ => None,
            },
            &mut report,
        ) {
            metric.with_label_values(&[iface]).set(f64::from(value));
        }
    }
    if let Some(changes) = observe_attribute(
        &iface_path.join("carrier_changes"),
        Required,
        parse_signed_display_u32,
        &mut report,
    ) {
        metrics
            .carrier_changes
            .with_label_values(&[iface])
            .set(f64::from(changes));
    }
    if let Some(speed) = observe_attribute(
        &iface_path.join("speed"),
        link_optional,
        |value| {
            if value == "-1" {
                Some(None)
            } else {
                value.parse::<u32>().ok().map(Some)
            }
        },
        &mut report,
    )
    .flatten()
    {
        metrics
            .speed_mbps
            .with_label_values(&[iface])
            .set(f64::from(speed));
    }
    if let Some(duplex) = observe_attribute(
        &iface_path.join("duplex"),
        link_optional,
        parse_text,
        &mut report,
    ) {
        set_state_metric(&metrics.duplex, iface, &duplex, &DUPLEX_STATES);
    }
    if let Some(autoneg) = observe_attribute(
        &iface_path.join("autoneg"),
        link_optional,
        parse_text,
        &mut report,
    ) {
        set_state_metric(
            &metrics.autoneg,
            iface,
            normalized_autoneg(&autoneg),
            &AUTONEG_STATES,
        );
    }
    report
}

pub fn update_metrics(config: &AppConfig) -> CollectionReport {
    let metrics = metrics();
    // Interfaces are created and destroyed constantly on container hosts.
    metrics.operstate.reset();
    metrics.carrier.reset();
    metrics.carrier_changes.reset();
    metrics.dormant.reset();
    metrics.speed_mbps.reset();
    metrics.duplex.reset();
    metrics.autoneg.reset();

    let Ok(entries) = fs::read_dir(SYS_CLASS_NET) else {
        return CollectionReport::error();
    };

    scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            report.record_error();
            return;
        };
        if !should_skip_interface(name, config) {
            report.merge(update_interface(metrics, &entry.path(), name));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    #[test]
    fn autoneg_numeric_flag_maps_to_a_known_state() {
        assert_eq!(normalized_autoneg("0"), "off");
        assert_eq!(normalized_autoneg("1"), "on");
        // Anything else is left for normalized_state to classify.
        assert_eq!(normalized_autoneg("on"), "on");
        assert_eq!(normalized_autoneg("garbage"), "garbage");
    }

    #[test]
    fn autoneg_numeric_flag_is_no_longer_unknown() {
        assert_eq!(
            normalized_state(normalized_autoneg("1"), &AUTONEG_STATES),
            "on"
        );
        assert_eq!(
            normalized_state(normalized_autoneg("garbage"), &AUTONEG_STATES),
            "unknown"
        );
    }

    #[test]
    fn operstate_and_duplex_are_classified() {
        assert_eq!(normalized_state("up", &OPERSTATES), "up");
        assert_eq!(normalized_state("weird", &OPERSTATES), "unknown");
        assert_eq!(normalized_state("full", &DUPLEX_STATES), "full");
    }

    #[test]
    fn update_interface_reads_sysfs_attributes() {
        let dir = TempDir::new().unwrap();
        let iface = dir.path().join("eth0");
        fs::create_dir_all(&iface).unwrap();
        fs::write(iface.join("operstate"), "up\n").unwrap();
        fs::write(iface.join("carrier"), "1\n").unwrap();
        fs::write(iface.join("carrier_changes"), "-1\n").unwrap();
        fs::write(iface.join("speed"), "1000\n").unwrap();
        fs::write(iface.join("duplex"), "full\n").unwrap();
        fs::write(iface.join("autoneg"), "1\n").unwrap();

        let registry = Registry::new();
        let metrics = &NetdevSysfsMetrics::new(&registry);
        assert!(update_interface(metrics, &iface, "eth0").is_success());
        assert_eq!(
            metrics.carrier_changes.with_label_values(&["eth0"]).get(),
            f64::from(u32::MAX)
        );

        assert_eq!(
            metrics.autoneg.with_label_values(&["eth0", "on"]).get(),
            1.0
        );
        assert_eq!(
            metrics.autoneg.with_label_values(&["eth0", "off"]).get(),
            0.0
        );
        assert_eq!(
            metrics.speed_mbps.with_label_values(&["eth0"]).get(),
            1000.0
        );
        assert_eq!(
            metrics.operstate.with_label_values(&["eth0", "up"]).get(),
            1.0
        );
        assert_eq!(
            metrics.operstate.with_label_values(&["eth0", "down"]).get(),
            0.0
        );
    }
    #[test]
    fn partial_link_reads_preserve_other_attributes_and_report_malformed_data() {
        let dir = TempDir::new().unwrap();
        let metrics = NetdevSysfsMetrics::new(&Registry::new());
        fs::write(dir.path().join("operstate"), "down").unwrap();
        fs::write(dir.path().join("carrier_changes"), "-2147483648").unwrap();
        fs::write(dir.path().join("speed"), "-1").unwrap();
        fs::write(dir.path().join("carrier"), "2").unwrap();
        let report = update_interface(&metrics, dir.path(), "eth0");
        assert_eq!(report.error_count(), 1);
        assert_eq!(
            metrics.carrier_changes.with_label_values(&["eth0"]).get(),
            2_147_483_648.0
        );
        assert_eq!(
            metrics.operstate.with_label_values(&["eth0", "down"]).get(),
            1.0
        );
        assert_eq!(
            prometheus::core::Collector::collect(&metrics.speed_mbps)[0].get_metric(),
            &[] as &[prometheus::proto::Metric]
        );
        assert_eq!(
            prometheus::core::Collector::collect(&metrics.carrier)[0].get_metric(),
            &[] as &[prometheus::proto::Metric]
        );
        assert_eq!(parse_signed_display_u32("4294967295"), Some(u32::MAX));
        assert_eq!(parse_signed_display_u32("4294967296"), None);
    }
}
