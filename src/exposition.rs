use prometheus::TextEncoder;
use prometheus::proto::{Histogram, LabelPair, MetricFamily, MetricType, Summary};
use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};
use std::borrow::Cow;
use std::fmt;

#[derive(Debug)]
pub enum RenderError {
    Prometheus(prometheus::Error),
    Json(serde_json::Error),
}

impl fmt::Display for RenderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Prometheus(err) => write!(formatter, "Prometheus encoding failed: {err}"),
            Self::Json(err) => write!(formatter, "JSON encoding failed: {err}"),
        }
    }
}

impl std::error::Error for RenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Prometheus(error) => Some(error),
            Self::Json(error) => Some(error),
        }
    }
}

/// Serialize one flat JSON sample using borrowed Prometheus labels. The
/// serializer writes directly into the final output buffer; no intermediate
/// JSON value tree, copied label strings, or per-row map is required.
struct JsonSample<'a, V> {
    name: &'a str,
    labels: &'a [LabelPair],
    extra: Option<(&'a str, &'a str)>,
    value: V,
}

impl<V: Serialize> Serialize for JsonSample<'_, V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut row = serializer.serialize_map(Some(
            self.labels.len() + 2 + usize::from(self.extra.is_some()),
        ))?;
        row.serialize_entry("_name_", self.name)?;
        for label in self.labels {
            row.serialize_entry(label.name(), label.value())?;
        }
        if let Some((name, value)) = self.extra {
            row.serialize_entry(name, value)?;
        }
        row.serialize_entry("_value_", &self.value)?;
        row.end()
    }
}

fn json_sample<S: SerializeSeq>(
    samples: &mut S,
    name: &str,
    labels: &[LabelPair],
    extra: Option<(&str, &str)>,
    value: impl Serialize,
) -> Result<(), S::Error> {
    samples.serialize_element(&JsonSample {
        name,
        labels,
        extra,
        value,
    })
}

fn float_label(value: f64) -> Cow<'static, str> {
    if value == f64::INFINITY {
        Cow::Borrowed("+Inf")
    } else if value == f64::NEG_INFINITY {
        Cow::Borrowed("-Inf")
    } else if value.is_nan() {
        Cow::Borrowed("NaN")
    } else {
        Cow::Owned(value.to_string())
    }
}

fn json_count_sum<S: SerializeSeq>(
    samples: &mut S,
    name: &str,
    labels: &[LabelPair],
    count: u64,
    sum: f64,
) -> Result<(), S::Error> {
    json_sample(samples, &format!("{name}_sum"), labels, None, sum)?;
    json_sample(samples, &format!("{name}_count"), labels, None, count)
}

fn json_histogram<S: SerializeSeq>(
    samples: &mut S,
    name: &str,
    labels: &[LabelPair],
    histogram: &Histogram,
) -> Result<(), S::Error> {
    let bucket_name = format!("{name}_bucket");
    let mut has_inf = false;
    for bucket in histogram.get_bucket() {
        let upper_bound = bucket.upper_bound();
        has_inf |= upper_bound == f64::INFINITY;
        json_sample(
            samples,
            &bucket_name,
            labels,
            Some(("le", &float_label(upper_bound))),
            bucket.cumulative_count(),
        )?;
    }
    if !has_inf {
        json_sample(
            samples,
            &bucket_name,
            labels,
            Some(("le", "+Inf")),
            histogram.get_sample_count(),
        )?;
    }
    json_count_sum(
        samples,
        name,
        labels,
        histogram.get_sample_count(),
        histogram.get_sample_sum(),
    )
}

fn json_summary<S: SerializeSeq>(
    samples: &mut S,
    name: &str,
    labels: &[LabelPair],
    summary: &Summary,
) -> Result<(), S::Error> {
    for quantile in summary.get_quantile() {
        // Quantiles use the base name, not a separate _quantile suffix.
        json_sample(
            samples,
            name,
            labels,
            Some(("quantile", &float_label(quantile.quantile()))),
            quantile.value(),
        )?;
    }
    json_count_sum(
        samples,
        name,
        labels,
        summary.sample_count(),
        summary.sample_sum(),
    )
}

struct JsonFamilies<'a>(&'a [&'a MetricFamily]);

impl Serialize for JsonFamilies<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut samples = serializer.serialize_seq(None)?;
        for family in self.0 {
            let name = family.name();
            let metric_type = family.get_field_type();
            for metric in family.get_metric() {
                let labels = metric.get_label();
                match metric_type {
                    MetricType::COUNTER => json_sample(
                        &mut samples,
                        name,
                        labels,
                        None,
                        metric.get_counter().get_value(),
                    )?,
                    MetricType::GAUGE => json_sample(
                        &mut samples,
                        name,
                        labels,
                        None,
                        metric.get_gauge().get_value(),
                    )?,
                    MetricType::UNTYPED => json_sample(
                        &mut samples,
                        name,
                        labels,
                        None,
                        metric.get_untyped().get_value(),
                    )?,
                    MetricType::HISTOGRAM => {
                        json_histogram(&mut samples, name, labels, metric.get_histogram())?;
                    }
                    MetricType::SUMMARY => {
                        json_summary(&mut samples, name, labels, metric.get_summary())?;
                    }
                }
            }
        }
        samples.end()
    }
}

pub(crate) fn json_from_families(families: &[&MetricFamily]) -> Result<String, RenderError> {
    serde_json::to_string(&JsonFamilies(families)).map_err(RenderError::Json)
}

struct ExpositionSnapshot {
    registry: Vec<MetricFamily>,
    plugins: crate::plugin::PluginFamilies,
}

impl ExpositionSnapshot {
    fn gather() -> Self {
        let mut registry = prometheus::gather();
        registry.extend(crate::push::metric_families());
        Self {
            registry,
            plugins: crate::plugin::metric_families(),
        }
    }

    fn ordered_families(&self) -> Vec<&MetricFamily> {
        let mut families = self
            .registry
            .iter()
            .chain(self.plugins.iter())
            .collect::<Vec<_>>();
        families.sort_unstable_by(|left, right| left.name().cmp(right.name()));
        families
    }
}

pub fn render_json() -> Result<String, RenderError> {
    json_from_families(&ExpositionSnapshot::gather().ordered_families())
}

pub fn render_text() -> Result<String, RenderError> {
    let snapshot = ExpositionSnapshot::gather();
    let encoder = TextEncoder::new();
    let mut output = String::new();
    for family in snapshot.ordered_families() {
        encoder
            .encode_utf8(std::slice::from_ref(family), &mut output)
            .map_err(RenderError::Prometheus)?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::json_from_families;
    use prometheus::proto::{
        Bucket, Histogram, Metric, MetricFamily, MetricType, Quantile, Summary, Untyped,
    };
    use serde_json::Value;

    fn family(name: &str, metric_type: MetricType, metric: Metric) -> MetricFamily {
        let mut family = MetricFamily::default();
        family.set_name(name.to_string());
        family.set_field_type(metric_type);
        family.set_metric(vec![metric]);
        family
    }

    #[test]
    fn summary_quantiles_use_base_name_and_quantile_label() {
        let mut quantile = Quantile::default();
        quantile.set_quantile(0.5);
        quantile.set_value(12.5);
        let mut summary = Summary::default();
        summary.set_sample_count(4);
        summary.set_sample_sum(50.0);
        summary.set_quantile(vec![quantile]);
        let mut metric = Metric::default();
        metric.set_summary(summary);

        let body = json_from_families(&[&family("latency_seconds", MetricType::SUMMARY, metric)])
            .expect("serialize summary");
        let rows: Vec<Value> = serde_json::from_str(&body).expect("parse JSON");

        assert!(rows.iter().any(|row| {
            row["_name_"] == "latency_seconds" && row["quantile"] == "0.5" && row["_value_"] == 12.5
        }));
        assert!(
            !rows
                .iter()
                .any(|row| row["_name_"] == "latency_seconds_quantile")
        );
    }

    #[test]
    fn histogram_infinity_bucket_matches_text_exposition() {
        for explicit_infinity in [false, true] {
            let mut finite = Bucket::default();
            finite.set_upper_bound(1.0);
            finite.set_cumulative_count(2);
            let mut buckets = vec![finite];
            if explicit_infinity {
                let mut infinite = Bucket::default();
                infinite.set_upper_bound(f64::INFINITY);
                infinite.set_cumulative_count(4);
                buckets.push(infinite);
            }
            let mut histogram = Histogram::default();
            histogram.set_sample_count(4);
            histogram.set_sample_sum(9.0);
            histogram.set_bucket(buckets);
            let mut metric = Metric::default();
            metric.set_histogram(histogram);
            let body =
                json_from_families(&[&family("latency_seconds", MetricType::HISTOGRAM, metric)])
                    .expect("serialize histogram");
            let rows: Vec<Value> = serde_json::from_str(&body).expect("parse JSON");
            let infinities: Vec<_> = rows
                .iter()
                .filter(|row| row["_name_"] == "latency_seconds_bucket" && row["le"] == "+Inf")
                .collect();
            assert_eq!(infinities.len(), 1);
            assert_eq!(infinities[0]["_value_"], 4);
        }
    }

    #[test]
    fn untyped_metrics_are_not_silently_dropped() {
        let mut untyped = Untyped::default();
        untyped.set_value(7.25);
        let mut metric = Metric::default();
        metric.set_untyped(untyped);

        let body = json_from_families(&[&family("legacy_value", MetricType::UNTYPED, metric)])
            .expect("serialize untyped metric");
        let rows: Vec<Value> = serde_json::from_str(&body).expect("parse JSON");

        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["_name_"], "legacy_value");
        assert_eq!(rows[0]["_value_"], 7.25);
    }
    #[test]
    fn streaming_json_preserves_labels_escaping_nonfinite_and_integer_counts() {
        use prometheus::proto::{Gauge, LabelPair};
        let mut label = LabelPair::default();
        label.set_name("device".to_owned());
        label.set_value("unicode: Ω \\ \" newline\n".to_owned());
        let mut gauge = Gauge::default();
        gauge.set_value(f64::NAN);
        let mut metric = Metric::from_label(vec![label]);
        metric.set_gauge(gauge);
        let family = family("sensor_value", MetricType::GAUGE, metric);
        let body = json_from_families(&[&family]).unwrap();
        let rows: Vec<Value> = serde_json::from_str(&body).unwrap();
        assert_eq!(rows[0]["device"], "unicode: Ω \\ \" newline\n");
        assert!(rows[0]["_value_"].is_null());
        let mut histogram = Histogram::default();
        histogram.set_sample_count(u64::MAX);
        let mut metric = Metric::default();
        metric.set_histogram(histogram);
        let mut counts = MetricFamily::default();
        counts.set_name("large_count".to_owned());
        counts.set_field_type(MetricType::HISTOGRAM);
        counts.set_metric(vec![metric]);
        let rows: Vec<Value> =
            serde_json::from_str(&json_from_families(&[&counts]).unwrap()).unwrap();
        for row in rows.iter().filter(|row| row["_name_"] != "large_count_sum") {
            assert_eq!(row["_value_"].as_u64(), Some(u64::MAX));
        }
    }
}
