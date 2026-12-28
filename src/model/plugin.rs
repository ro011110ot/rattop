use std::sync::Arc;
use std::time::Duration;

use super::Sample;

/// What one of the user's own programs shows.
#[derive(Clone, Debug)]
pub struct Plugin {
    /// Position in the config.
    pub index: usize,
    pub name: Arc<str>,
    pub report: Sample<PluginReport>,
    /// Why there is no report.
    pub error: Option<Arc<str>>,
    /// The report counts as old after this time. `None` if the program says when it has
    /// news.
    pub fresh: Option<Duration>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginReport {
    pub title: Option<String>,
    pub rows: Vec<PluginRow>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PluginRow {
    pub label: String,
    /// `Some(None)` is a value that the program does not know.
    pub value: Option<Option<f64>>,
    pub unit: Option<String>,
    /// Shown instead of the value.
    pub text: Option<String>,
    /// 0 to 100.
    pub percent: Option<f64>,
    pub state: Option<PluginState>,
    pub graph: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginState {
    Ok,
    Warn,
    Bad,
}

impl PluginState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Warn => "warn",
            Self::Bad => "bad",
        }
    }
}

impl PluginReport {
    pub fn row(&self, label: &str) -> Option<&PluginRow> {
        self.rows.iter().find(|row| row.label == label)
    }
}
