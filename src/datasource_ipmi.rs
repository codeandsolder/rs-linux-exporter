use crate::collection::CollectionReport;
use crate::config::AppConfig;
use crate::metric_support::RegisterMetricResultExt;
use crate::refresh::{RefreshState, poll_background};
use crate::runtime::debug_enabled;
use ipmi_rs::connection::IpmiConnection;
use ipmi_rs::sensor_event::{GetSensorReading, ThresholdReading};
use ipmi_rs::storage::sdr::Unit;
use ipmi_rs::storage::sdr::record::{
    FullSensorRecord, IdentifiableSensor, InstancedSensor, ModifierUnit, RecordContents, SensorKey,
    SensorUnits, WithSensorRecordCommon,
};
use ipmi_rs::{File, Ipmi, IpmiError, SdrCursor};
use prometheus::{Gauge, GaugeVec};
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const IPMI_DEVICE: &str = "/dev/ipmi0";
const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

struct IpmiMetrics {
    sensor_reading: GaugeVec,
    refresh_in_progress: Gauge,
    refresh_success: Gauge,
    last_refresh_timestamp_seconds: Gauge,
}

impl IpmiMetrics {
    fn new() -> Self {
        Self {
            sensor_reading: prometheus::register_gauge_vec!(
                "ipmi_sensor_reading",
                "IPMI analog sensor reading in the unit indicated by its label",
                &["sensor", "sensor_key", "type", "unit"]
            )
            .or_exit("ipmi_sensor_reading"),
            refresh_in_progress: prometheus::register_gauge!(
                "ipmi_refresh_in_progress",
                "Whether the background IPMI worker is currently collecting sensors"
            )
            .or_exit("ipmi_refresh_in_progress"),
            refresh_success: prometheus::register_gauge!(
                "ipmi_refresh_success",
                "Whether the most recent IPMI refresh completed without errors"
            )
            .or_exit("ipmi_refresh_success"),
            last_refresh_timestamp_seconds: prometheus::register_gauge!(
                "ipmi_last_refresh_timestamp_seconds",
                "Unix timestamp of the last completed IPMI collection"
            )
            .or_exit("ipmi_last_refresh_timestamp_seconds"),
        }
    }

    fn apply(&self, snapshot: Snapshot, refreshed: f64) -> CollectionReport {
        self.sensor_reading.reset();
        for sample in snapshot.samples {
            self.sensor_reading
                .with_label_values(&[&sample.name, &sample.key, &sample.kind, &sample.unit])
                .set(sample.value);
        }
        self.last_refresh_timestamp_seconds.set(refreshed);
        self.refresh_success.set(if snapshot.report.is_success() {
            1.0
        } else {
            0.0
        });
        snapshot.report
    }
}

static METRICS: OnceLock<IpmiMetrics> = OnceLock::new();
static REFRESH: Mutex<RefreshState<Snapshot>> = Mutex::new(RefreshState::new());

fn metrics() -> &'static IpmiMetrics {
    METRICS.get_or_init(IpmiMetrics::new)
}

#[derive(Debug)]
struct Sample {
    name: String,
    key: String,
    kind: String,
    unit: String,
    value: f64,
}

#[derive(Debug, Default)]
struct Snapshot {
    samples: Vec<Sample>,
    report: CollectionReport,
}

fn sensor_key_label(key: SensorKey) -> String {
    format!(
        "0x{:02x}:{}:{}:0x{:02x}",
        u8::from(key.owner_id),
        key.owner_channel.value(),
        key.owner_lun.value(),
        key.sensor_number.get(),
    )
}

fn unit_label(units: SensorUnits) -> String {
    let mut label = if units.is_percentage {
        if units.base_unit == Unit::Unspecified {
            "percent".to_owned()
        } else {
            format!("percent({:?})", units.base_unit)
        }
    } else {
        format!("{:?}", units.base_unit)
    };
    if let Some(modifier) = units.modifier {
        use std::fmt::Write as _;
        match modifier {
            ModifierUnit::BasUnitDivByModifier(unit) => {
                let _ = write!(label, "/{unit:?}");
            }
            ModifierUnit::BaseUnitMulByModifier(unit) => {
                let _ = write!(label, "*{unit:?}");
            }
        }
    }
    if let Some(rate) = units.rate {
        use std::fmt::Write as _;
        let _ = write!(label, "/{rate:?}");
    }
    label
}

fn command_timeout(deadline: Instant, now: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(now)
        .filter(|remaining| !remaining.is_zero())
        .map(|remaining| remaining.min(COMMAND_TIMEOUT))
}

fn prepare_command<C: IpmiConnection>(
    ipmi: &mut Ipmi<C>,
    deadline: Instant,
    set_timeout: &mut impl FnMut(&mut C, Duration),
) -> bool {
    let Some(timeout) = command_timeout(deadline, Instant::now()) else {
        return false;
    };
    set_timeout(ipmi.inner_mut(), timeout);
    true
}

fn report_error(report: &mut CollectionReport, error: impl std::fmt::Display) {
    report.record_error();
    if debug_enabled() {
        eprintln!("ipmi: {error}");
    }
}

enum SensorOutcome {
    Sample(Sample),
    Omitted,
    TransportFailure,
}

fn collect_sensor<C: IpmiConnection>(
    ipmi: &mut Ipmi<C>,
    full: &FullSensorRecord,
    key: String,
    report: &mut CollectionReport,
) -> SensorOutcome {
    let raw = match ipmi.send_recv(GetSensorReading::for_sensor_key(full.key_data())) {
        Ok(reading) => reading,
        Err(error) => {
            report_error(
                report,
                format_args!("read sensor {}: {error:?}", full.id_string()),
            );
            // The Linux transport may still have a late reply queued after a
            // timeout. Stop this refresh rather than issuing another command
            // against a potentially desynchronized connection.
            return if matches!(
                error,
                IpmiError::Connection(_) | IpmiError::UnexpectedResponse { .. }
            ) {
                SensorOutcome::TransportFailure
            } else {
                SensorOutcome::Omitted
            };
        }
    };
    let reading = ThresholdReading::from(&raw);
    if reading.scanning_disabled {
        return SensorOutcome::Omitted;
    }
    let Some(raw) = reading.reading else {
        return SensorOutcome::Omitted;
    };
    let Some(value) = full.numeric_reading(raw) else {
        report_error(
            report,
            format_args!(
                "unsupported or nonfinite conversion for {}",
                full.id_string()
            ),
        );
        return SensorOutcome::Omitted;
    };
    SensorOutcome::Sample(Sample {
        name: full.id_string().to_string(),
        key,
        kind: full.ty().to_string(),
        unit: unit_label(full.common().sensor_units),
        value,
    })
}

fn collect_from<C: IpmiConnection>(
    ipmi: &mut Ipmi<C>,
    deadline: Instant,
    mut set_timeout: impl FnMut(&mut C, Duration),
) -> Snapshot {
    let mut snapshot = Snapshot::default();
    let mut cursor = SdrCursor::new();
    let mut sensors = HashSet::new();
    loop {
        if !prepare_command(ipmi, deadline, &mut set_timeout) {
            report_error(&mut snapshot.report, "collection deadline exceeded");
            break;
        }
        let Some(record) = cursor.next(ipmi) else {
            break;
        };
        let record = match record {
            Ok(record) => record,
            Err(error) => {
                report_error(
                    &mut snapshot.report,
                    format_args!("SDR enumeration: {error:?}"),
                );
                // The cursor advances recoverable decode failures and ends on
                // a transport failure or cycle. Every error is visible.
                continue;
            }
        };
        let RecordContents::FullSensor(full) = record.contents else {
            continue;
        };
        if full.analog_data_format.is_none() {
            continue;
        }
        let key = sensor_key_label(*full.key_data());
        if !sensors.insert(key.clone()) {
            report_error(
                &mut snapshot.report,
                format_args!("duplicate sensor key {key}"),
            );
            continue;
        }
        if !prepare_command(ipmi, deadline, &mut set_timeout) {
            report_error(&mut snapshot.report, "collection deadline exceeded");
            break;
        }
        match collect_sensor(ipmi, &full, key, &mut snapshot.report) {
            SensorOutcome::Sample(sample) => snapshot.samples.push(sample),
            SensorOutcome::Omitted => {}
            SensorOutcome::TransportFailure => break,
        }
    }
    snapshot
}

fn collect(timeout: Duration) -> Snapshot {
    let deadline = Instant::now() + timeout;
    match File::new(IPMI_DEVICE, timeout.min(COMMAND_TIMEOUT)) {
        Ok(file) => collect_from(&mut Ipmi::new(file), deadline, File::set_recv_timeout),
        Err(error) => {
            let mut snapshot = Snapshot::default();
            report_error(
                &mut snapshot.report,
                format_args!("open {IPMI_DEVICE}: {error}"),
            );
            snapshot
        }
    }
}

pub fn update_metrics(config: &AppConfig) -> CollectionReport {
    let metrics = metrics();
    let mut applied = false;
    let (report, refreshing) = poll_background(
        &REFRESH,
        Duration::from_secs(config.ipmi_interval_seconds),
        "ipmi",
        || {
            let timeout = Duration::from_millis(config.ipmi_timeout_ms);
            move || Ok(collect(timeout))
        },
        |snapshot, refreshed| {
            applied = true;
            metrics.apply(snapshot, refreshed)
        },
    );
    metrics
        .refresh_in_progress
        .set(if refreshing { 1.0 } else { 0.0 });
    if !applied && !report.is_success() {
        // Worker launch/panic errors do not yield a snapshot. Do not retain
        // old measurements as if they were a newly completed refresh.
        metrics.sensor_reading.reset();
        metrics.refresh_success.set(0.0);
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use ipmi_rs::connection::{Message, NetFn, Request, Response};
    use std::collections::VecDeque;

    #[test]
    fn sensor_identity_distinguishes_owner_channel_lun_and_number() {
        let first = SensorKey::parse(&[0x20, 0x00, 0x04]).expect("key");
        assert_eq!(sensor_key_label(first), "0x20:0:0:0x04");
        for raw in [[0x22, 0, 4], [0x20, 0x10, 4], [0x20, 0x02, 4], [0x20, 0, 5]] {
            assert_ne!(
                sensor_key_label(first),
                sensor_key_label(SensorKey::parse(&raw).expect("key"))
            );
        }
    }

    #[test]
    fn engineering_units_preserve_rate_and_modifier() {
        assert_eq!(unit_label(SensorUnits::from(0, 4, 0)), "Volt");
        assert_eq!(unit_label(SensorUnits::from(1, 0, 0)), "percent");
        let units = SensorUnits::from(0b0001_1010, 4, 5);
        assert!(unit_label(units).ends_with("/Second"));
        assert_ne!(unit_label(units), unit_label(SensorUnits::from(0, 4, 0)));
    }

    #[test]
    fn command_timeout_uses_the_remaining_whole_refresh_budget() {
        let start = Instant::now();
        let deadline = start + Duration::from_secs(10);
        assert_eq!(command_timeout(deadline, start), Some(COMMAND_TIMEOUT));
        assert_eq!(
            command_timeout(deadline, deadline - Duration::from_millis(5)),
            Some(Duration::from_millis(5)),
        );
        assert_eq!(command_timeout(deadline, deadline), None);
    }

    struct Mock {
        replies: VecDeque<Result<Response, &'static str>>,
        commands: Vec<u8>,
        timeouts: Vec<Duration>,
    }

    impl IpmiConnection for Mock {
        type SendError = &'static str;
        type RecvError = &'static str;
        type Error = &'static str;
        fn send(&mut self, _: &mut Request) -> Result<(), Self::SendError> {
            Err("unexpected send")
        }
        fn recv(&mut self) -> Result<Response, Self::RecvError> {
            Err("unexpected recv")
        }
        fn send_recv(&mut self, request: &mut Request) -> Result<Response, Self::Error> {
            self.commands.push(request.cmd());
            self.replies.pop_front().expect("expected command")
        }
    }

    fn sdr_reply(id: u16, next: u16, number: u8, linearization: u8) -> Response {
        let mut bytes = vec![0];
        bytes.extend(next.to_le_bytes());
        bytes.extend(id.to_le_bytes());
        bytes.extend([0x51, 1, 43]);
        let mut record = [0; 43];
        record[0] = 0x20;
        record[2] = number;
        record[7] = 1;
        record[8] = 1;
        record[16] = 1; // degrees Celsius
        record[18] = linearization;
        record[19] = 1;
        record[42] = 0xc0; // empty ID, distinct sensor keys still distinguish readings
        bytes.extend(record);
        Response::new(Message::new_response(NetFn::Storage, 0x23, bytes), 0).expect("response")
    }

    fn sensor_reply(raw: u8, flags: u8) -> Response {
        Response::new(
            Message::new_response(NetFn::SensorEvent, 0x2d, vec![0, raw, flags]),
            0,
        )
        .expect("response")
    }

    #[test]
    fn interleaves_records_and_sensor_reads_and_preserves_partial_data() {
        let mut ipmi = Ipmi::new(Mock {
            replies: VecDeque::from([
                Ok(sdr_reply(1, 2, 4, 9)), // cube
                Ok(sensor_reply(3, 0xc0)),
                Ok(sdr_reply(2, 3, 5, 0)),
                Ok(sensor_reply(40, 0x80)), // scanning disabled
                Ok(sdr_reply(3, 0xffff, 6, 0)),
                Err("transport failed"),
            ]),
            commands: Vec::new(),
            timeouts: Vec::new(),
        });
        let snapshot = collect_from(
            &mut ipmi,
            Instant::now() + Duration::from_secs(10),
            |mock, timeout| mock.timeouts.push(timeout),
        );
        assert_eq!(snapshot.samples.len(), 1);
        assert_eq!(snapshot.samples[0].value, 27.0);
        assert_eq!(snapshot.samples[0].key, "0x20:0:0:0x04");
        assert_eq!(snapshot.report.error_count(), 1);
        let mock = ipmi.release();
        assert_eq!(mock.commands, vec![0x23, 0x2d, 0x23, 0x2d, 0x23, 0x2d]);
        assert!(
            mock.timeouts
                .iter()
                .all(|timeout| *timeout <= COMMAND_TIMEOUT)
        );
    }
}
