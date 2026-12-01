use crate::collection::CollectionReport;
use crate::metric_support::{RegisterMetricResultExt, prometheus_u64};
use crate::sysfs::{numbered_name, read_optional_number, read_optional_text, scan_entries};
use prometheus::GaugeVec;
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

struct AmdgpuMetrics {
    busy_ratio: GaugeVec,
    memory_bytes: GaugeVec,
    performance_level: GaugeVec,
    dpm_clock_hz: GaugeVec,
}

impl AmdgpuMetrics {
    fn new() -> Self {
        Self {
            busy_ratio: prometheus::register_gauge_vec!(
                "amdgpu_busy_ratio",
                "AMDGPU-reported graphics-engine busy ratio from 0 to 1.",
                &["card"]
            )
            .or_exit("amdgpu_busy_ratio"),
            memory_bytes: prometheus::register_gauge_vec!(
                "amdgpu_memory_bytes",
                "AMDGPU memory allocation state in bytes.",
                &["card", "kind"]
            )
            .or_exit("amdgpu_memory_bytes"),
            performance_level: prometheus::register_gauge_vec!(
                "amdgpu_performance_level_info",
                "Current AMDGPU forced performance level.",
                &["card", "level"]
            )
            .or_exit("amdgpu_performance_level_info"),
            dpm_clock_hz: prometheus::register_gauge_vec!(
                "amdgpu_dpm_clock_hz",
                "Current active AMDGPU DPM clock in hertz.",
                &["card", "domain"]
            )
            .or_exit("amdgpu_dpm_clock_hz"),
        }
    }

    fn reset(&self) {
        self.busy_ratio.reset();
        self.memory_bytes.reset();
        self.performance_level.reset();
        self.dpm_clock_hz.reset();
    }
}

static METRICS: OnceLock<AmdgpuMetrics> = OnceLock::new();

fn metrics() -> &'static AmdgpuMetrics {
    METRICS.get_or_init(AmdgpuMetrics::new)
}

fn active_clock_hz(contents: &str) -> Result<Option<f64>, String> {
    let mut active = None;
    for line in contents.lines().filter(|line| line.contains('*')) {
        let hz = line
            .split_once(':')
            .and_then(|(_, fields)| fields.split_whitespace().next())
            .and_then(|value| {
                value
                    .strip_suffix("Mhz")
                    .or_else(|| value.strip_suffix("MHz"))
            })
            .and_then(|value| value.parse::<f64>().ok())
            .map(|mhz| mhz * 1_000_000.0)
            .filter(|hz| hz.is_finite() && *hz >= 0.0)
            .ok_or_else(|| format!("invalid active AMDGPU clock row {line:?}"))?;
        if active.replace(hz).is_some() {
            return Err("multiple active AMDGPU clock rows".to_owned());
        }
    }
    Ok(active)
}

fn update_card(metrics: &AmdgpuMetrics, card: &str, device: &Path) -> CollectionReport {
    match read_optional_text(&device.join("vendor")) {
        Ok(Some(vendor)) if vendor.trim() == "0x1002" => {}
        Ok(_) => return CollectionReport::success(),
        Err(_) => return CollectionReport::error(),
    }
    let mut report = CollectionReport::success();
    match read_optional_number::<u64>(&device.join("gpu_busy_percent")) {
        Ok(Some(busy)) if busy <= 100 => metrics
            .busy_ratio
            .with_label_values(&[card])
            .set(prometheus_u64(busy) / 100.0),
        Ok(None) => {}
        _ => report.record_error(),
    }
    for (kind, file) in [
        ("vram_total", "mem_info_vram_total"),
        ("vram_used", "mem_info_vram_used"),
        ("gtt_total", "mem_info_gtt_total"),
        ("gtt_used", "mem_info_gtt_used"),
    ] {
        match read_optional_number::<u64>(&device.join(file)) {
            Ok(Some(value)) => metrics
                .memory_bytes
                .with_label_values(&[card, kind])
                .set(prometheus_u64(value)),
            Ok(None) => {}
            Err(_) => report.record_error(),
        }
    }
    match read_optional_text(&device.join("power_dpm_force_performance_level")) {
        Ok(Some(level)) if !level.trim().is_empty() => metrics
            .performance_level
            .with_label_values(&[card, level.trim()])
            .set(1.0),
        Ok(None) => {}
        _ => report.record_error(),
    }
    for (domain, file) in [("sclk", "pp_dpm_sclk"), ("mclk", "pp_dpm_mclk")] {
        match read_optional_text(&device.join(file)) {
            Ok(Some(contents)) => match active_clock_hz(&contents) {
                Ok(Some(hz)) => metrics
                    .dpm_clock_hz
                    .with_label_values(&[card, domain])
                    .set(hz),
                Ok(None) => {}
                Err(_) => report.record_error(),
            },
            Ok(None) => {}
            Err(_) => report.record_error(),
        }
    }
    report
}

pub fn update_metrics() -> CollectionReport {
    let metrics = metrics();
    metrics.reset();
    let entries = match fs::read_dir("/sys/class/drm") {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return CollectionReport::success();
        }
        Err(_) => return CollectionReport::error(),
    };
    scan_entries(entries, |entry, report| {
        let name = entry.file_name();
        let Some(card) = name.to_str() else {
            report.record_error();
            return;
        };
        if numbered_name(card, "card") {
            report.merge(update_card(metrics, card, &entry.path().join("device")));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::active_clock_hz;

    #[test]
    fn parses_only_a_single_valid_active_dpm_clock() {
        assert_eq!(
            active_clock_hz("0: 200Mhz\n1: 800Mhz *\n2: 1600Mhz\n"),
            Ok(Some(800_000_000.0))
        );
        assert_eq!(active_clock_hz("0: 200Mhz\n"), Ok(None));
        for row in [
            "0: NaNMhz *",
            "0: -1Mhz *",
            "0: infMhz *",
            "0: 400Mhz *\n1: 800Mhz *",
        ] {
            assert!(active_clock_hz(row).is_err());
        }
    }
}
