use prometheus::TextEncoder;
use prometheus::proto::MetricFamily;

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

pub fn render_text() -> Result<String, prometheus::Error> {
    let snapshot = ExpositionSnapshot::gather();
    let encoder = TextEncoder::new();
    let mut output = String::new();
    for family in snapshot.ordered_families() {
        encoder.encode_utf8(std::slice::from_ref(family), &mut output)?;
    }
    Ok(output)
}
