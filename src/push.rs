use crate::config::AppConfig;
use crate::metric_support::prometheus_u64;
use lurkmoar::{Client, ClientBuilder, Error, HealthMetric, HealthMetricKind};
use prometheus::proto::{Counter, Gauge, Metric, MetricFamily, MetricType};
use std::io;
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};
use tokio::{runtime::Handle, sync::oneshot};

static CLIENT: OnceLock<Client> = OnceLock::new();

pub fn start(
    config: &'static AppConfig,
    runtime: Handle,
) -> io::Result<Option<oneshot::Receiver<Error>>> {
    let Some(url) = config.push_url.as_deref() else {
        return Ok(None);
    };

    CLIENT
        .set(
            ClientBuilder::new(url)
                .timeout(Duration::from_millis(config.push_timeout_ms))
                .retry_interval(Duration::from_secs(1))
                .spill_after(Duration::from_secs(config.push_spill_after_seconds))
                .spool(&config.push_spool_dir, config.push_spool_max_bytes)
                .build()
                .map_err(io::Error::other)?,
        )
        .map_err(|_| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "active metrics push already started",
            )
        })?;
    // Successful insertion guarantees initialization for the process lifetime.
    let sender = CLIENT.wait();

    let interval = Duration::from_millis(config.push_interval_ms);
    let (failure_tx, failure_rx) = oneshot::channel();
    let _worker = thread::Builder::new()
        .name("metrics-collect".into())
        .spawn(move || {
            let error = run_sampler(sender, interval, &runtime);
            let _ = failure_tx.send(error);
        })?;
    Ok(Some(failure_rx))
}

fn handle_submission(result: Result<(), Error>) -> Result<(), Error> {
    match result {
        Ok(()) => Ok(()),
        Err(Error::Closed) => Err(Error::Closed),
        Err(error) => {
            // A temporary full queue or a malformed sample must not
            // permanently stop the sampler.
            eprintln!("active metrics push enqueue failed: {error}");
            Ok(())
        }
    }
}

fn run_sampler(client: &Client, interval: Duration, runtime: &Handle) -> Error {
    let mut next_tick = Instant::now();
    loop {
        next_tick += interval;
        match crate::collect_fresh_text(runtime) {
            Ok(text) => {
                if let Err(error) = handle_submission(client.submit_prometheus_text(&text)) {
                    return error;
                }
            }
            Err(error) => eprintln!("active metrics collection failed: {error}"),
        }
        let now = Instant::now();
        if now < next_tick {
            thread::sleep(next_tick - now);
        } else {
            next_tick = now;
        }
    }
}

fn health_family(observation: HealthMetric) -> MetricFamily {
    let mut family = MetricFamily::default();
    family.set_name(format!("metrics_push_{}", observation.suffix));
    family.set_help(observation.help.to_owned());
    let mut sample = Metric::default();
    let value = prometheus_u64(observation.value);
    match observation.kind {
        HealthMetricKind::Counter => {
            family.set_field_type(MetricType::COUNTER);
            let mut counter = Counter::default();
            counter.set_value(value);
            sample.set_counter(counter);
        }
        HealthMetricKind::Gauge => {
            family.set_field_type(MetricType::GAUGE);
            let mut gauge = Gauge::default();
            gauge.set_value(value);
            sample.set_gauge(gauge);
        }
    }
    family.set_metric(vec![sample]);
    family
}

/// Generate the sender health families from one point-in-time client snapshot.
/// Both pull formats and the active push sampler consume these same families.
pub fn metric_families() -> impl Iterator<Item = MetricFamily> {
    CLIENT
        .get()
        .into_iter()
        .flat_map(|client| client.health().metrics())
        .map(health_family)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_health_contract_matches_schema_and_both_expositions() {
        let snapshot = lurkmoar::HealthSnapshot {
            attempts_total: 123,
            outstanding_payloads: 17,
            ..lurkmoar::HealthSnapshot::default()
        };
        let schema: serde_json::Value =
            serde_json::from_str(include_str!("../METRICS.schema.json")).unwrap();
        let documented = schema["metrics"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|metric| metric["group"] == "push_health")
            .collect::<Vec<_>>();
        let families = snapshot.metrics().map(health_family);
        assert_eq!(documented.len(), families.len());
        let refs = families.iter().collect::<Vec<_>>();
        let json = crate::exposition::json_from_families(&refs).unwrap();
        let rows: Vec<serde_json::Value> = serde_json::from_str(&json).unwrap();
        let text = prometheus::TextEncoder::new()
            .encode_to_string(&families)
            .unwrap();
        assert_eq!(rows.len(), families.len());
        for (observation, family) in snapshot.metrics().into_iter().zip(&families) {
            let name = family.name();
            let metric = documented
                .iter()
                .find(|metric| metric["name"] == name)
                .unwrap();
            let expected_type = match observation.kind {
                HealthMetricKind::Counter => "Counter",
                HealthMetricKind::Gauge => "Gauge",
            };
            assert_eq!(metric["type"], expected_type);
            assert_eq!(metric["description"], observation.help);
            assert_eq!(
                metric["labels"].as_array().unwrap().as_slice(),
                &[] as &[serde_json::Value]
            );
            assert!(text.contains(&format!("# TYPE {name} {}\n", observation.kind.as_str())));
            let row = rows.iter().find(|row| row["_name_"] == name).unwrap();
            assert_eq!(
                row["_value_"].as_f64(),
                Some(prometheus_u64(observation.value))
            );
        }
        assert!(text.contains("metrics_push_attempts_total 123\n"));
        assert!(text.contains("metrics_push_outstanding_payloads 17\n"));
    }

    #[test]
    fn only_a_closed_delivery_worker_is_terminal() {
        assert!(handle_submission(Err(Error::Backpressure)).is_ok());
        assert!(handle_submission(Err(Error::InvalidMetric("bad sample".to_owned()))).is_ok());
        assert!(handle_submission(Err(Error::PayloadTooLarge { bytes: 2, limit: 1 })).is_ok());
        assert!(handle_submission(Ok(())).is_ok());
        assert!(matches!(
            handle_submission(Err(Error::Closed)),
            Err(Error::Closed)
        ));
    }
}
