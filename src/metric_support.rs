use crate::collection::CollectionReport;
use crate::runtime::debug_enabled;
use prometheus::CounterVec;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Mutex;

/// Convert an absolute source counter into an increment. A decrease denotes
/// a source reset: count the observations from the new epoch instead of
/// freezing the exported counter until it catches the old value.
pub const fn monotonic_delta(previous: u64, current: u64) -> u64 {
    match current.checked_sub(previous) {
        Some(delta) => delta,
        None => current,
    }
}

/// Convert a kernel/user-space `u64` counter to Prometheus' sample value type.
///
/// Prometheus samples are `f64`, so integers above 2^53 cannot be represented
/// exactly at the exposition boundary regardless of the in-process metric type.
#[expect(
    clippy::cast_precision_loss,
    reason = "Prometheus sample values are f64; the precision boundary is inherent in exposition"
)]
pub const fn prometheus_u64(value: u64) -> f64 {
    value as f64
}

/// Convert a signed 64-bit sensor/kernel value to Prometheus' sample value type.
#[expect(
    clippy::cast_precision_loss,
    reason = "Prometheus sample values are f64; the precision boundary is inherent in exposition"
)]
pub const fn prometheus_i64(value: i64) -> f64 {
    value as f64
}

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct CounterKey<F> {
    pub family: F,
    pub labels: Vec<String>,
}

#[derive(Debug)]
pub struct CounterSample<F> {
    pub key: CounterKey<F>,
    pub value: u64,
    pub scale: f64,
}

impl<F> CounterSample<F> {
    pub fn new(family: F, labels: &[&str], value: u64, scale: f64) -> Self {
        Self {
            key: CounterKey {
                family,
                labels: labels.iter().map(|label| (*label).to_owned()).collect(),
            },
            value,
            scale,
        }
    }
}

pub fn validate_counter_samples<F: Eq + Hash>(samples: &[CounterSample<F>]) -> Result<(), String> {
    let mut keys = HashSet::with_capacity(samples.len());
    for sample in samples {
        if !keys.insert(&sample.key) {
            return Err(format!("duplicate counter labels {:?}", sample.key.labels));
        }
    }
    Ok(())
}

/// Apply raw absolute counter observations, preserving previous values for
/// missing series only when the caller identifies a failed source. Validate
/// the complete sample set before changing counter state.
pub fn apply_counter_samples<'a, F: Copy + Eq + Hash>(
    previous: &Mutex<HashMap<CounterKey<F>, u64>>,
    samples: Vec<CounterSample<F>>,
    counter_vec: impl Fn(F) -> &'a CounterVec,
    retain_missing: impl Fn(&CounterKey<F>) -> bool,
    source: &str,
) -> CollectionReport {
    if let Err(error) = validate_counter_samples(&samples) {
        if debug_enabled() {
            eprintln!("{source}: {error}");
        }
        return CollectionReport::error();
    }
    let Ok(mut previous) = previous.lock() else {
        return CollectionReport::error();
    };
    let mut seen = HashSet::with_capacity(samples.len());
    for sample in samples {
        let old = previous
            .insert(sample.key.clone(), sample.value)
            .unwrap_or(0);
        let labels: Vec<&str> = sample.key.labels.iter().map(String::as_str).collect();
        counter_vec(sample.key.family)
            .with_label_values(&labels)
            .inc_by(prometheus_u64(monotonic_delta(old, sample.value)) * sample.scale);
        let _inserted = seen.insert(sample.key);
    }
    let mut report = CollectionReport::success();
    previous.retain(|key, _| {
        if seen.contains(key) || retain_missing(key) {
            return true;
        }
        let labels: Vec<&str> = key.labels.iter().map(String::as_str).collect();
        if let Err(error) = counter_vec(key.family).remove_label_values(&labels) {
            report.record_error();
            if debug_enabled() {
                eprintln!("{source}: failed to remove stale counter labels {labels:?}: {error}");
            }
        }
        false
    });
    report
}

/// Publish a directly observed integer counter without adding another
/// exporter-owned accumulation epoch.
pub fn publish_absolute_integer(
    metric: &prometheus::IntCounterVec,
    labels: &[&str],
    value: u64,
    report: &mut CollectionReport,
) {
    if let Err(error) = metric
        .get_metric_with_label_values(labels)
        .and_then(|counter| counter.set_absolute(value))
    {
        report.record_error();
        if debug_enabled() {
            eprintln!("absolute counter observation {labels:?}: {error}");
        }
    }
}

/// Convert Prometheus registration failures into an explicit process-level
/// startup/collection failure instead of a hidden panic.
///
/// Registration can fail only when the program defines an invalid descriptor
/// or attempts to register a duplicate descriptor. Continuing would expose an
/// incomplete or ambiguous metric set, so this is a fatal software error.
pub trait RegisterMetricResultExt<T> {
    fn or_exit(self, metric_name: &'static str) -> T;
}

impl<T> RegisterMetricResultExt<T> for Result<T, prometheus::Error> {
    fn or_exit(self, metric_name: &'static str) -> T {
        match self {
            Ok(metric) => metric,
            Err(error) => {
                eprintln!("failed to register Prometheus metric {metric_name}: {error}");
                std::process::exit(70);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_snapshot_validation_reset_and_selective_cleanup() {
        let counter = CounterVec::new(
            prometheus::Opts::new("test_counter_total", "test"),
            &["name"],
        )
        .unwrap();
        let previous = Mutex::new(HashMap::new());
        let sample = |label: &str, value| CounterSample::new((), &[label], value, 0.5);
        let apply = |samples, retain: bool| {
            apply_counter_samples(
                &previous,
                samples,
                |()| &counter,
                |key| retain && key.labels[0] == "a",
                "test",
            )
        };
        assert!(apply(vec![sample("a", 10), sample("b", 6)], false).is_success());
        assert!(!apply(vec![sample("a", 20), sample("a", 1)], false).is_success());
        assert_eq!(counter.with_label_values(&["a"]).get(), 5.0);
        assert!(apply(Vec::new(), true).is_success());
        assert_eq!(previous.lock().unwrap().len(), 1);
        assert!(apply(vec![sample("a", 14)], false).is_success());
        assert_eq!(counter.with_label_values(&["a"]).get(), 7.0);
        assert!(apply(vec![sample("a", 2)], false).is_success());
        assert_eq!(counter.with_label_values(&["a"]).get(), 8.0);
        assert!(apply(Vec::new(), false).is_success());
        assert!(previous.lock().unwrap().is_empty());
        assert_eq!(
            prometheus::core::Collector::collect(&counter)[0].get_metric(),
            &[] as &[prometheus::proto::Metric]
        );
    }

    #[test]
    fn monotonic_delta_tracks_increments_resets_and_integer_limits() {
        for (previous, current, expected) in [
            (0, 0, 0),
            (0, 10, 10),
            (10, 10, 0),
            (10, 15, 5),
            (15, 3, 3),
            (15, 0, 0),
            (u64::MAX - 1, u64::MAX, 1),
            (0, u64::MAX, u64::MAX),
            (u64::MAX, 2, 2),
        ] {
            assert_eq!(monotonic_delta(previous, current), expected);
        }
    }
}
