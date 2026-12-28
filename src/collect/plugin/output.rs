//! The JSON format of plugins, version 1. `docs/plugins.md` describes it.

use serde::{Deserialize, Deserializer};

use super::super::process::clean;
use crate::model::{PluginReport, PluginRow, PluginState};

const VERSION: u64 = 1;
const MAX_ROWS: usize = 50;
/// Characters.
const MAX_TEXT: usize = 100;

/// Read first, because another version can look completely different.
#[derive(Deserialize)]
struct Version {
    version: Option<u64>,
}

#[derive(Deserialize)]
struct Report {
    title: Option<String>,
    rows: Vec<Row>,
}

#[derive(Deserialize)]
struct Row {
    label: String,
    #[serde(default, deserialize_with = "present")]
    value: Option<Option<f64>>,
    unit: Option<String>,
    text: Option<String>,
    percent: Option<f64>,
    state: Option<State>,
    #[serde(default)]
    graph: bool,
}

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum State {
    Ok,
    Warn,
    Bad,
}

/// Tells `null` from a field that is not there.
fn present<'de, D: Deserializer<'de>>(source: D) -> Result<Option<Option<f64>>, D::Error> {
    Option::deserialize(source).map(Some)
}

/// The error is for the panel.
pub fn parse(text: &[u8]) -> Result<PluginReport, String> {
    if text.trim_ascii().is_empty() {
        return Err("no output".into());
    }
    let invalid = |error: serde_json::Error| short(&format!("invalid output: {error}"));
    match serde_json::from_slice::<Version>(text)
        .map_err(invalid)?
        .version
    {
        Some(VERSION) => {}
        Some(other) => return Err(format!("format version {other} is unknown, only {VERSION}")),
        None => return Err("invalid output: \"version\" is missing".into()),
    }
    let report: Report = serde_json::from_slice(text).map_err(invalid)?;
    let rows = report.rows.into_iter().take(MAX_ROWS).map(row);
    Ok(PluginReport {
        title: text_or_none(report.title),
        rows: rows.collect::<Result<_, _>>()?,
    })
}

fn row(row: Row) -> Result<PluginRow, String> {
    let label = short(&row.label);
    let text = text_or_none(row.text);
    if row.value.is_none() && text.is_none() && row.state.is_none() {
        return Err(format!("row \"{label}\" needs a value, text or state"));
    }
    Ok(PluginRow {
        label,
        value: row.value,
        unit: text_or_none(row.unit),
        text,
        percent: row.percent.map(|percent| percent.clamp(0.0, 100.0)),
        state: row.state.map(|state| match state {
            State::Ok => PluginState::Ok,
            State::Warn => PluginState::Warn,
            State::Bad => PluginState::Bad,
        }),
        graph: row.graph,
    })
}

fn text_or_none(text: Option<String>) -> Option<String> {
    text.map(|text| short(&text))
        .filter(|text| !text.is_empty())
}

/// One line without escape codes that is not too long.
pub fn short(text: &str) -> String {
    let start: String = text.chars().take(MAX_TEXT).collect();
    clean(&start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(rows: &str) -> Result<PluginReport, String> {
        parse(format!("{{\"version\": 1, \"rows\": [{rows}]}}").as_bytes())
    }

    #[test]
    fn all_fields() {
        let text = r#"{"version": 1, "title": "Backup", "new": [1], "rows": [
            {"label": "last", "text": "2 h ago", "state": "ok"},
            {"label": "space", "value": 412.5, "unit": "GB", "percent": 182.5, "x": {}},
            {"label": "queue", "value": 17, "graph": true},
            {"label": "nas", "value": null}]}"#;
        let report = parse(text.as_bytes()).unwrap();
        assert_eq!(report.title.as_deref(), Some("Backup"));
        let [last, space, queue, nas] = &report.rows[..] else {
            panic!("{report:?}");
        };
        assert_eq!(last.text.as_deref(), Some("2 h ago"));
        assert_eq!((last.value, last.state), (None, Some(PluginState::Ok)));
        assert_eq!(
            (space.value, space.percent),
            (Some(Some(412.5)), Some(100.0))
        );
        assert_eq!(space.unit.as_deref(), Some("GB"));
        assert_eq!((queue.value, queue.graph), (Some(Some(17.0)), true));
        assert_eq!(nas.value, Some(None), "unknown is not missing");
    }

    #[test]
    fn errors_say_what_is_wrong() {
        let cases = [
            ("", "no output"),
            (" \n", "no output"),
            ("hello", "invalid output"),
            ("{\"rows\": []}", "\"version\" is missing"),
            ("{\"version\": 2, \"lines\": 7}", "version 2 is unknown"),
            ("{\"version\": 1}", "missing field `rows`"),
        ];
        for (text, part) in cases {
            let error = parse(text.as_bytes()).unwrap_err();
            assert!(error.contains(part), "{error}");
        }
        let cases = [
            ("{\"value\": 1}", "missing field `label`"),
            ("{\"label\": \"a\"}", "row \"a\" needs"),
            ("{\"label\": \"a\", \"state\": \"red\"}", "`red`"),
            ("{\"label\": \"a\", \"value\": 1e999}", "out of range"),
        ];
        for (row, part) in cases {
            let error = rows(row).unwrap_err();
            assert!(error.contains(part), "{error}");
        }
    }

    #[test]
    fn limits() {
        let text = "ä".repeat(500);
        let row = format!("{{\"label\": \"a\\u001b[31m\", \"text\": \"{text}\"}}");
        let report = rows(&vec![row; 80].join(",")).unwrap();
        assert_eq!(report.rows.len(), MAX_ROWS);
        assert_eq!(report.rows[0].label, "a [31m");
        let length = report.rows[0].text.as_ref().unwrap().chars().count();
        assert_eq!(length, MAX_TEXT);
    }
}
