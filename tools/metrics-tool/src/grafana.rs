use super::schema::{FieldRate, Metric, Schema};
use regex::Regex;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;

const DOLLAR: char = '$';
#[repr(u8)]
#[derive(Clone, Copy, Debug)]
pub enum Switch {
    List = 1,
    All = 2,
    Dashboard = 4,
    DisableRate = 8,
    LiteralDatasource = 16,
    Pretty = 32,
}

#[derive(Debug)]
pub struct Options {
    pub flags: u8,
    pub schema: String,
    pub datasource: String,
    pub datasource_type: String,
    pub instance_var: String,
    pub job_var: String,
    pub sections: Vec<String>,
    pub metrics: Vec<String>,
    pub metric_regex: Option<String>,
    pub dashboard_title: String,
    pub time_from: String,
    pub time_to: String,
    pub dashboard_refresh: String,
    pub rate_window: String,
    pub panel_width: i64,
    pub panel_height: i64,
    pub format: String,
    pub title_prefix: String,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            flags: 0,
            schema: "METRICS.schema.json".to_owned(),
            datasource: "DS_PROMETHEUS".to_owned(),
            datasource_type: "prometheus".to_owned(),
            instance_var: "instance".to_owned(),
            job_var: String::new(),
            sections: Vec::new(),
            metrics: Vec::new(),
            metric_regex: None,
            dashboard_title: "Linux Exporter Metrics".to_owned(),
            time_from: "now-1h".to_owned(),
            time_to: "now".to_owned(),
            dashboard_refresh: String::new(),
            rate_window: "5m".to_owned(),
            panel_width: 12,
            panel_height: 8,
            format: "paste".to_owned(),
            title_prefix: String::new(),
        }
    }
}
impl Options {
    pub const fn enabled(&self, flag: Switch) -> bool {
        self.flags & flag as u8 != 0
    }

    pub const fn enable(&mut self, flag: Switch) {
        self.flags |= flag as u8;
    }
}

fn datasource(kind: &str, uid: &str) -> Value {
    json!({"type": kind, "uid": uid})
}
fn selector(metric: &str, opts: &Options) -> String {
    let mut pairs = vec![format!("__name__=\"{metric}\"")];
    if !opts.instance_var.is_empty() {
        pairs.push(format!("instance=~\"{DOLLAR}{{{}}}\"", opts.instance_var));
    }
    if !opts.job_var.is_empty() {
        pairs.push(format!("job=~\"{DOLLAR}{{{}}}\"", opts.job_var));
    }
    format!("{{{}}}", pairs.join(","))
}
fn legend(metric: &Metric) -> String {
    let mut parts = vec![metric.name.clone()];
    parts.extend(
        metric
            .labels
            .iter()
            .filter(|label| !label.is_empty() && !label.starts_with(|c: char| c.is_ascii_digit()))
            .map(|label| format!("{{{{{label}}}}}")),
    );
    parts.join(" ")
}
fn target(index: usize, expr: &str, legend: &str, opts: &Options, uid: &str) -> Value {
    let ref_id = if index < 26 {
        char::from(b'A' + u8::try_from(index).unwrap_or(0)).to_string()
    } else {
        format!("A{}", index - 25)
    };
    json!({
        "refId": ref_id, "datasource": datasource(&opts.datasource_type, uid),
        "expr": expr, "legendFormat": legend,
        "range": true, "instant": false, "editorMode": "code"
    })
}
fn counter_kind(kind: &str) -> bool {
    matches!(
        kind,
        "Counter" | "CounterVec" | "IntCounter" | "IntCounterVec"
    )
}

fn field_selector(select: &str, fields: &[&str], negate: bool) -> String {
    let matcher = fields
        .iter()
        .map(|field| regex::escape(field))
        .collect::<Vec<_>>()
        .join("|");
    let operator = if negate { "!~" } else { "=~" };
    // Quote the escaped regular expression as a PromQL string literal.
    let matcher = json!(format!("^({matcher})$"));
    format!(
        "{},field{operator}{matcher}}}",
        select.trim_end_matches('}')
    )
}

fn rate_expression(select: &str, window: &str, rate: FieldRate) -> String {
    let mut expression = format!("rate({select}[{window}])");
    if let Some(multiplier) = rate.bits_multiplier() {
        let _ = write!(expression, " * {multiplier}");
    }
    expression
}

fn append_metric_targets(targets: &mut Vec<Value>, metric: &Metric, opts: &Options, uid: &str) {
    let select = selector(&metric.name, opts);
    let legend = legend(metric);
    if opts.enabled(Switch::DisableRate) {
        targets.push(target(targets.len(), &select, &legend, opts, uid));
        return;
    }
    let counter = counter_kind(&metric.kind);
    let mut groups = BTreeMap::<FieldRate, Vec<&str>>::new();
    for (field, rate) in &metric.field_rates {
        groups.entry(*rate).or_default().push(field);
    }
    for (rate, fields) in groups {
        let selection = field_selector(&select, &fields, false);
        let expression = rate_expression(&selection, &opts.rate_window, rate);
        let name = if rate.bits_multiplier().is_some() {
            format!("{legend} (bits/s)")
        } else {
            legend.clone()
        };
        targets.push(target(targets.len(), &expression, &name, opts, uid));
    }
    // Unknown or unclassified fields of a raw mixed family remain raw, even
    // if every currently known field happens to be cumulative.
    let remaining = if metric.field_rates.is_empty() {
        select
    } else {
        let fields = metric
            .field_rates
            .keys()
            .map(String::as_str)
            .collect::<Vec<_>>();
        field_selector(&select, &fields, true)
    };
    let expression = if counter {
        rate_expression(&remaining, &opts.rate_window, FieldRate::Counter)
    } else {
        remaining
    };
    targets.push(target(targets.len(), &expression, &legend, opts, uid));
}

pub fn panel(title: &str, metrics: &[&Metric], opts: &Options, uid: &str) -> Value {
    let mut sorted = metrics.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut targets = Vec::new();
    for metric in sorted {
        if metric.name.is_empty() {
            continue;
        }
        append_metric_targets(&mut targets, metric, opts, uid);
    }
    json!({
        "type": "timeseries", "title": title,
        "datasource": datasource(&opts.datasource_type, uid),
        "targets": targets,
        "fieldConfig": {
            "defaults": {
                "color": {"mode": "palette-classic"}, "mappings": [],
                "thresholds": {"mode": "absolute", "steps": [{"color": "green", "value": null}]},
                "unit": "short"
            },
            "overrides": []
        },
        "options": {
            "legend": {"displayMode": "list", "placement": "bottom", "calcs": ["lastNotNull", "mean"]},
            "tooltip": {"mode": "single"}
        }
    })
}
fn variables(opts: &Options, uid: &str) -> Vec<Value> {
    let mut vars = Vec::new();
    if !opts.job_var.is_empty() {
        vars.push(json!({
            "type": "query", "name": opts.job_var, "label": opts.job_var,
            "description": "", "hide": 0,
            "query": "label_values({__name__=~\".+\"}, job)",
            "datasource": datasource(&opts.datasource_type, uid),
            "pluginId": "prometheus", "pluginName": "Prometheus",
            "current": {"selected": true, "text": "All", "value": "$__all"},
            "includeAll": true, "allValue": "", "multi": true,
            "refresh": 1, "regex": "", "sort": 1, "skipUrlSync": false
        }));
    }
    let mut label_filter = "__name__=~\".+\"".to_owned();
    if !opts.job_var.is_empty() {
        let _ = write!(label_filter, ",job=~\"{DOLLAR}{{{}}}\"", opts.job_var);
    }
    let query = format!("label_values({{{label_filter}}}, instance)");
    vars.push(json!({
        "type": "query", "name": opts.instance_var, "label": opts.instance_var,
        "description": "", "hide": 0, "query": query,
        "datasource": datasource(&opts.datasource_type, uid),
        "pluginId": "prometheus", "pluginName": "Prometheus",
        "current": {"selected": true, "text": "All", "value": "$__all"},
        "includeAll": true, "allValue": "", "multi": true, "refresh": 2,
        "regex": "", "sort": 1, "skipUrlSync": false,
        "definition": query, "hideLabel": true
    }));
    vars
}
pub fn dashboard(mut panels: Vec<Value>, opts: &Options, uid: &str) -> Value {
    let width = if opts.panel_width <= 0 {
        12
    } else {
        opts.panel_width.min(24)
    };
    let height = if opts.panel_height <= 0 {
        8
    } else {
        opts.panel_height
    };
    let mut x = 0;
    let mut y = 0;
    for (index, panel) in panels.iter_mut().enumerate() {
        panel["id"] = json!(index + 1);
        panel["gridPos"] = json!({"h": height, "w": width, "x": x, "y": y});
        x += width;
        if x >= 24 {
            x = 0;
            y += height;
        }
    }
    json!({
        "annotations": {"list": [{
            "builtIn": 1, "datasource": {"type": "grafana", "uid": "-- Grafana --"},
            "enable": true, "hide": true, "iconColor": "rgba(0, 211, 255, 1)",
            "name": "Annotations & Alerts", "type": "dashboard"
        }]},
        "editable": true, "fiscalYearStartMonth": 0, "graphTooltip": 0,
        "id": 1, "links": [], "panels": panels, "preload": false,
        "refresh": opts.dashboard_refresh, "schemaVersion": 42, "tags": [],
        "templating": {"list": variables(opts, uid)},
        "time": {"from": opts.time_from, "to": opts.time_to}, "timepicker": {},
        "timezone": "browser", "title": opts.dashboard_title, "uid": "",
        "version": 1
    })
}
fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn render_output(output: &Value, opts: &Options) -> io::Result<String> {
    let serialized = if opts.format == "ndjson" {
        output.as_array().map_or_else(
            || serde_json::to_string(output),
            |panels| {
                panels
                    .iter()
                    .map(serde_json::to_string)
                    .collect::<Result<Vec<_>, _>>()
                    .map(|lines| lines.join("\n"))
            },
        )
    } else if opts.enabled(Switch::Pretty) {
        serde_json::to_string_pretty(output)
    } else {
        serde_json::to_string(output)
    };
    serialized.map_err(io::Error::other)
}

pub fn generate(schema: &Schema, opts: &Options) -> io::Result<String> {
    if opts.enabled(Switch::List) {
        let mut counts = BTreeMap::new();
        for metric in &schema.metrics {
            *counts.entry(metric.group.as_str()).or_insert(0_usize) += 1;
        }
        let mut result = String::from("Available groups:");
        for (name, count) in counts {
            let _ = write!(result, "\n- {name}: {count}");
        }
        return Ok(result);
    }
    if opts.sections.is_empty()
        && opts.metrics.is_empty()
        && opts.metric_regex.is_none()
        && !opts.enabled(Switch::All)
    {
        return Err(invalid(
            "No section or metric selector provided (--all, --section, --metric, --metric-regex)",
        ));
    }
    for section in &opts.sections {
        if !schema.groups.iter().any(|g| g.name == *section) {
            return Err(invalid(&format!("Unknown section: {section}")));
        }
    }
    let regex = opts
        .metric_regex
        .as_deref()
        .map(Regex::new)
        .transpose()
        .map_err(io::Error::other)?;
    let mut selected = BTreeMap::<String, Vec<&Metric>>::new();
    for metric in &schema.metrics {
        if !opts.sections.is_empty() && !opts.sections.contains(&metric.group) {
            continue;
        }
        if !opts.metrics.is_empty() && !opts.metrics.contains(&metric.name) {
            continue;
        }
        if regex
            .as_ref()
            .is_some_and(|regex| !regex.is_match(&metric.name))
        {
            continue;
        }
        selected
            .entry(metric.group.clone())
            .or_default()
            .push(metric);
    }
    if selected.is_empty() {
        return Err(invalid("No metrics matched the selection"));
    }
    if selected.len() > 1 && !opts.enabled(Switch::All) {
        return Err(invalid(
            "Multiple sections selected; use --all or --section to return one section only",
        ));
    }
    let uid = if opts.enabled(Switch::LiteralDatasource) {
        opts.datasource.clone()
    } else {
        format!("{DOLLAR}{{{}}}", opts.datasource)
    };
    let panels = selected
        .into_iter()
        .map(|(group, metrics)| {
            let title = if opts.title_prefix.is_empty() {
                group
            } else {
                format!("{} {group}", opts.title_prefix)
            };
            panel(&title, &metrics, opts, &uid)
        })
        .collect::<Vec<_>>();
    let output = if opts.enabled(Switch::Dashboard) {
        dashboard(panels, opts, &uid)
    } else if opts.enabled(Switch::All) && opts.format != "paste" {
        Value::Array(panels)
    } else {
        panels
            .into_iter()
            .next()
            .ok_or_else(|| invalid("No panels generated"))?
    };
    render_output(&output, opts)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema;
    use std::collections::BTreeSet;
    #[test]
    fn ndjson_is_compact_even_with_pretty_enabled() -> io::Result<()> {
        let schema = schema::generate(&schema::repository_test_root()?.join("METRICS.md"), false)?;
        let mut opts = Options::default();
        opts.sections.push("procfs".to_owned());
        opts.format = "ndjson".to_owned();
        opts.enable(Switch::Pretty);
        let single = generate(&schema, &opts)?;
        assert_eq!(single.lines().count(), 1);
        assert!(serde_json::from_str::<Value>(&single).is_ok());

        opts.sections.clear();
        opts.enable(Switch::All);
        let lines = generate(&schema, &opts)?;
        let groups = schema
            .metrics
            .iter()
            .map(|metric| metric.group.as_str())
            .collect::<BTreeSet<_>>();
        assert_eq!(lines.lines().count(), groups.len());
        assert!(
            lines
                .lines()
                .all(|line| serde_json::from_str::<Value>(line).is_ok())
        );
        Ok(())
    }

    fn selects_field(expression: &str, field: &str) -> bool {
        let selector = Regex::new(r#"field(=~|!~)("(?:\\.|[^"\\])*")"#).unwrap();
        let captures = selector.captures(expression).unwrap();
        let matcher: String = serde_json::from_str(&captures[2]).unwrap();
        let selected = Regex::new(&matcher).unwrap().is_match(field);
        selected == (&captures[1] == "=~")
    }

    #[test]
    fn rates_are_explicit_and_unclassified_fields_remain_raw() -> io::Result<()> {
        let schema = schema::generate(&schema::repository_test_root()?.join("METRICS.md"), false)?;
        let opts = Options::default();
        for (name, gauge, counter, multiplier) in [
            ("diskstats", "in_progress", "sectors_read", Some(4096)),
            ("netdev", "future_field", "recv_bytes", Some(8)),
            (
                "softnet",
                "softnet_input_qlen",
                "softnet_processed_counter",
                None,
            ),
            ("snmp", "tcp_max_conn", "tcp_active_opens", None),
            (
                "netstat",
                "mp_tcp_ext_mp_curr_estab",
                "tcp_ext_syncookies_sent",
                None,
            ),
            ("vmstat", "nr_free_pages", "pgpgin", Some(8192)),
        ] {
            let metric = schema
                .metrics
                .iter()
                .find(|m| m.name == name)
                .ok_or_else(|| invalid(name))?;
            let result = panel(name, &[metric], &opts, "test");
            let expressions = result["targets"]
                .as_array()
                .ok_or_else(|| invalid("targets"))?
                .iter()
                .filter_map(|t| t["expr"].as_str())
                .collect::<Vec<_>>();
            assert!(
                expressions.iter().any(|expr| expr.starts_with("rate(")
                    && selects_field(expr, counter)
                    && multiplier.is_none_or(|value| expr.ends_with(&format!(" * {value}")))),
                "{name}: {expressions:?}"
            );
            assert!(
                expressions
                    .iter()
                    .any(|expr| !expr.starts_with("rate(") && selects_field(expr, gauge)),
                "{name}: {expressions:?}"
            );
            assert!(
                !expressions
                    .iter()
                    .any(|expr| expr.starts_with("rate(") && selects_field(expr, gauge)),
                "{name}: {expressions:?}"
            );
        }
        let rapl = schema
            .metrics
            .iter()
            .find(|m| m.name == "rapl_energy_joules")
            .ok_or_else(|| invalid("rapl"))?;
        let result = panel("rapl", &[rapl], &opts, "test");
        assert!(
            result["targets"][0]["expr"]
                .as_str()
                .is_some_and(|expr| !expr.starts_with("rate("))
        );
        let counter = schema
            .metrics
            .iter()
            .find(|m| m.name == "metrics_push_attempts_total")
            .ok_or_else(|| invalid("counter"))?;
        let result = panel("push attempts", &[counter], &opts, "test");
        assert!(
            result["targets"][0]["expr"]
                .as_str()
                .is_some_and(|expr| expr.starts_with("rate("))
        );
        Ok(())
    }
}
