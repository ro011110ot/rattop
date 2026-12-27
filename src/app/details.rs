use std::collections::VecDeque;

use super::Target;
use crate::model::{Process, ProcessDetails};

/// Enough for a graph of 200 columns with two samples each.
const HISTORY: usize = 400;

/// The process in the details window.
#[derive(Clone, Debug)]
pub struct Details {
    pub target: Target,
    /// The last known state, which stays visible after the end.
    pub process: Process,
    /// Arrives a moment after opening.
    pub data: Option<ProcessDetails>,
    /// CPU usage since opening, newest first.
    pub cpu: VecDeque<Option<f64>>,
    pub ended: bool,
}

impl Details {
    pub fn new(target: Target, process: &Process) -> Self {
        Self {
            target,
            process: process.clone(),
            data: None,
            cpu: VecDeque::from([process.cpu]),
            ended: false,
        }
    }

    pub fn update(&mut self, processes: &[Process]) {
        let found = processes.iter().find(|p| p.id == self.target.id);
        self.ended = found.is_none();
        if let Some(process) = found {
            self.process = process.clone();
            self.cpu.push_front(process.cpu);
            self.cpu.truncate(HISTORY);
        }
    }
}
