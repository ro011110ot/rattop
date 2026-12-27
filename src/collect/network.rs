use std::collections::HashMap;

use super::rate::per_second;
use super::{Roots, list, read_number, read_text};
use crate::model::Interface;

pub struct NetworkCollector {
    roots: Roots,
    /// Received and sent bytes.
    previous: HashMap<String, (u64, u64)>,
}

impl NetworkCollector {
    pub fn new(roots: &Roots) -> Self {
        Self {
            roots: roots.clone(),
            previous: HashMap::new(),
        }
    }

    pub fn sample(&mut self, seconds: Option<f64>) -> Option<Vec<Interface>> {
        let net = self.roots.sys.join("class/net");
        if !net.is_dir() {
            return None;
        }
        let mut counters = HashMap::new();
        let mut interfaces = Vec::new();
        for name in list(&net).into_iter().filter(|name| name != "lo") {
            let path = net.join(&name);
            let bytes = |file: &str| read_number::<u64>(path.join("statistics").join(file));
            let (Some(received), Some(sent)) = (bytes("rx_bytes"), bytes("tx_bytes")) else {
                continue;
            };
            let old = self.previous.get(&name);
            let state = read_text(path.join("operstate"));
            interfaces.push(Interface {
                name: name.as_str().into(),
                physical: path.join("device").exists(),
                // Tunnels report "unknown" while they work.
                up: matches!(state.as_deref(), Some("up" | "unknown")),
                link_speed: link_speed(read_number(path.join("speed"))),
                down: per_second(old.map(|old| old.0), received, seconds),
                up_rate: per_second(old.map(|old| old.1), sent, seconds),
            });
            counters.insert(name, (received, sent));
        }
        self.previous = counters;
        // Real hardware first; a host with many containers has a long list.
        interfaces.sort_by_key(|interface| (!interface.up, !interface.physical));
        Some(interfaces)
    }
}

/// Mbit/s to bytes per second. The kernel reports -1 without a link.
fn link_speed(mbit: Option<i64>) -> Option<f64> {
    mbit.filter(|mbit| *mbit > 0)
        .map(|mbit| mbit as f64 * 1_000_000.0 / 8.0)
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    fn interface(tree: &Tree, name: &str, received: u64, sent: u64, state: &str) {
        let base = format!("sys/class/net/{name}");
        tree.file(
            &format!("{base}/statistics/rx_bytes"),
            &received.to_string(),
        )
        .file(&format!("{base}/statistics/tx_bytes"), &sent.to_string())
        .file(&format!("{base}/operstate"), state);
    }

    #[test]
    fn rates_order_and_speed() {
        let tree = Tree::new();
        interface(&tree, "docker0", 0, 0, "down\n");
        interface(&tree, "eth0", 1000, 500, "up\n");
        interface(&tree, "lo", 5, 5, "unknown\n");
        interface(&tree, "br0", 0, 0, "up\n");
        tree.file("sys/class/net/eth0/device/vendor", "")
            .file("sys/class/net/eth0/speed", "1000\n")
            .file("sys/class/net/br0/speed", "-1\n");
        let mut network = NetworkCollector::new(&tree.roots());
        network.sample(None);
        interface(&tree, "eth0", 3000, 400, "up\n");
        let sample = network.sample(Some(2.0)).unwrap();
        let names: Vec<_> = sample.iter().map(|i| &*i.name).collect();
        assert_eq!(names, ["eth0", "br0", "docker0"]);
        assert_eq!(sample[0].down, Some(1000.0));
        assert_eq!(sample[0].up_rate, None, "the counter was reset");
        assert_eq!(sample[0].link_speed, Some(125_000_000.0));
        assert_eq!(sample[1].link_speed, None);
    }

    #[test]
    fn missing_directory() {
        assert_eq!(
            NetworkCollector::new(&Tree::new().roots()).sample(None),
            None
        );
    }
}
