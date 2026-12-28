//! How much TCP data had to be sent again, for all connections over IPv4 and IPv6.

use std::collections::VecDeque;
use std::path::PathBuf;

use super::rate::delta;
use super::{Roots, read_text};
use crate::model::Tcp;

/// Single lost segments would make a value for one second jump up and down.
const WINDOW: f64 = 10.0;
/// With fewer segments in the window, a percentage says nothing.
const ENOUGH: u64 = 100;

#[derive(Clone, Copy)]
struct Count {
    /// Seconds since the first sample.
    at: f64,
    /// New data only.
    sent: u64,
    again: u64,
}

pub struct TcpCollector {
    path: PathBuf,
    /// Oldest first.
    counts: VecDeque<Count>,
}

impl TcpCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            path: roots.proc.join("net/snmp"),
            counts: VecDeque::new(),
        }
    }

    pub fn sample(&mut self, seconds: Option<f64>) -> Option<Tcp> {
        let text = read_text(&self.path)?;
        let (sent, again) = (value(&text, "OutSegs")?, value(&text, "RetransSegs")?);
        let last = self.counts.back().copied();
        let at = match (last, seconds) {
            (Some(last), Some(seconds)) if last.sent <= sent && last.again <= again => {
                last.at + seconds
            }
            // The first sample, a suspend or a reset counter.
            _ => {
                self.counts.clear();
                0.0
            }
        };
        self.counts.push_back(Count { at, sent, again });
        while self
            .counts
            .get(1)
            .is_some_and(|next| at - next.at >= WINDOW)
        {
            self.counts.pop_front();
        }
        let retransmitted = self.counts.front().and_then(|first| {
            let again = delta(first.again, again)?;
            let all = delta(first.sent, sent)?.checked_add(again)?;
            (all >= ENOUGH).then_some(again as f64 / all as f64 * 100.0)
        });
        Some(Tcp {
            retransmitted,
            connections: value(&text, "CurrEstab"),
        })
    }
}

/// The file has a line with names, then one with values.
fn value(text: &str, name: &str) -> Option<u64> {
    let mut lines = text.lines().filter_map(|line| line.strip_prefix("Tcp:"));
    let (names, values) = (lines.next()?, lines.next()?);
    let mut pairs = names.split_whitespace().zip(values.split_whitespace());
    pairs.find(|pair| pair.0 == name)?.1.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    fn write(tree: &Tree, sent: u64, again: u64) {
        let text = format!(
            "Ip: Forwarding DefaultTTL\nIp: 1 64\n\
             Tcp: MaxConn CurrEstab OutSegs RetransSegs\nTcp: -1 7 {sent} {again}\n"
        );
        tree.file("proc/net/snmp", &text);
    }

    #[test]
    fn share_of_the_last_seconds() {
        let tree = Tree::new();
        write(&tree, 5000, 900);
        let mut tcp = TcpCollector::new(&tree.roots());
        let first = tcp.sample(None).unwrap();
        assert_eq!((first.retransmitted, first.connections), (None, Some(7)));
        write(&tree, 5050, 910);
        let second = tcp.sample(Some(1.0)).unwrap();
        assert_eq!(second.retransmitted, None, "too few segments");
        write(&tree, 5180, 920);
        assert_eq!(tcp.sample(Some(1.0)).unwrap().retransmitted, Some(10.0));
        for _ in 0..10 {
            tcp.sample(Some(1.0));
        }
        write(&tree, 5380, 920);
        let later = tcp.sample(Some(1.0)).unwrap();
        assert_eq!(later.retransmitted, Some(0.0), "old losses are forgotten");
    }

    #[test]
    fn reset_and_suspend_start_over() {
        let tree = Tree::new();
        write(&tree, 1000, 0);
        let mut tcp = TcpCollector::new(&tree.roots());
        tcp.sample(None);
        write(&tree, 500, 0);
        assert_eq!(tcp.sample(Some(1.0)).unwrap().retransmitted, None);
        write(&tree, 1500, 0);
        assert_eq!(tcp.sample(None).unwrap().retransmitted, None);
    }

    #[test]
    fn long_intervals_still_have_a_base() {
        let tree = Tree::new();
        write(&tree, 0, 0);
        let mut tcp = TcpCollector::new(&tree.roots());
        tcp.sample(None);
        write(&tree, 90, 10);
        assert_eq!(tcp.sample(Some(60.0)).unwrap().retransmitted, Some(10.0));
    }
}
