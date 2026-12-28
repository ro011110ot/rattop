//! GPU backends. Every card is handled by the backend of its kernel driver.

mod amd;
mod clients;
mod intel;
#[cfg(feature = "nvidia")]
mod nvidia;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use super::rate::{Now, RateClock};
use super::{Collector, Roots, Update, list, read_text};
use crate::model::{Gpu, Sample};

trait GpuBackend {
    /// `seconds` is `None` if the last sample is no valid base for a rate.
    fn sample(&mut self, seconds: Option<f64>) -> Vec<Gpu>;
}

/// A graphics card in `/sys/class/drm`.
struct Card {
    /// `/sys/class/drm/card1`
    path: PathBuf,
    /// PCI address, such as `0000:00:02.0`.
    address: String,
    name: Arc<str>,
}

pub struct GpuCollector {
    backends: Vec<Box<dyn GpuBackend>>,
    clock: RateClock,
    finished: bool,
}

impl GpuCollector {
    pub fn new(roots: &Roots) -> Self {
        let mut backends: Vec<Box<dyn GpuBackend>> = Vec::new();
        for (driver, card) in cards(roots) {
            match driver.as_str() {
                "i915" | "xe" => backends.push(Box::new(intel::Intel::new(roots, card))),
                "amdgpu" => backends.push(Box::new(amd::Amd::new(roots, card))),
                _ => tracing::info!(driver, "no GPU backend for this driver"),
            }
        }
        #[cfg(feature = "nvidia")]
        if let Some(backend) = nvidia::Nvidia::new(roots) {
            backends.push(Box::new(backend));
        }
        Self {
            backends,
            clock: RateClock::default(),
            finished: false,
        }
    }
}

impl Collector for GpuCollector {
    fn collect(&mut self, now: Now) -> Option<Update> {
        if self.finished {
            return None;
        }
        self.finished = self.backends.is_empty();
        let seconds = self.clock.tick(now);
        let gpus: Vec<Gpu> = self
            .backends
            .iter_mut()
            .flat_map(|backend| backend.sample(seconds))
            .collect();
        let gpus = (!gpus.is_empty()).then_some(gpus);
        Some(Update::Gpus(Sample::new(Instant::now(), gpus)))
    }
}

fn cards(roots: &Roots) -> Vec<(String, Card)> {
    let base = roots.sys.join("class/drm");
    let is_card = |name: &String| {
        // `card1-DP-1` is a connector, not a card.
        name.strip_prefix("card")
            .is_some_and(|number| number.parse::<u32>().is_ok())
    };
    let names = list(&base).into_iter().filter(is_card);
    names
        .filter_map(|name| {
            let path = base.join(name);
            let driver = link_name(&path.join("device/driver"))?;
            let card = Card {
                address: link_name(&path.join("device")).unwrap_or_default(),
                name: card_name(&path, &roots.share).into(),
                path,
            };
            Some((driver, card))
        })
        .collect()
}

fn link_name(path: &Path) -> Option<String> {
    let target = fs::canonicalize(path).ok()?;
    Some(target.file_name()?.to_str()?.to_owned())
}

fn card_name(path: &Path, share: &Path) -> String {
    let id = |file: &str| {
        let text = read_text(path.join("device").join(file)).unwrap_or_default();
        text.trim_start_matches("0x").to_lowercase()
    };
    let (vendor, device) = (id("vendor"), id("device"));
    let database = ["hwdata/pci.ids", "misc/pci.ids"]
        .iter()
        .find_map(|path| fs::read(share.join(path)).ok())
        .unwrap_or_default();
    let maker = match vendor.as_str() {
        "8086" => "Intel",
        "1002" => "AMD",
        _ => "GPU",
    };
    match find_device(&String::from_utf8_lossy(&database), &vendor, &device) {
        Some(name) => format!("{maker} {name}"),
        None => format!("{maker} {device}"),
    }
}

/// Looks up `pci.ids`. The marketing name is in brackets, if there is one.
fn find_device(database: &str, vendor: &str, device: &str) -> Option<String> {
    let mut lines = database
        .lines()
        .skip_while(|line| !line.starts_with(vendor));
    lines.next().filter(|_| !vendor.is_empty())?;
    let name = lines
        .take_while(|line| line.starts_with('\t') || line.starts_with('#'))
        .find_map(|line| line.strip_prefix('\t')?.strip_prefix(device))?
        .trim();
    let short = name
        .split_once('[')
        .and_then(|(_, rest)| rest.split_once(']'))
        .map_or(name, |(short, _)| short);
    Some(short.to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    #[test]
    fn finds_cards_but_not_connectors() {
        let tree = Tree::new();
        tree.file("sys/devices/0000:00:02.0/vendor", "0x8086\n")
            .file("sys/devices/0000:00:02.0/device", "0xffff\n")
            .file("sys/drivers/i915/bind", "")
            .link("sys/devices/0000:00:02.0/driver", "sys/drivers/i915")
            .link("sys/class/drm/card1/device", "sys/devices/0000:00:02.0")
            .file("sys/class/drm/card1-DP-1/status", "")
            .file("sys/class/drm/version", "");
        let cards = cards(&tree.roots());
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].0, "i915");
        assert_eq!(cards[0].1.address, "0000:00:02.0");
        assert_eq!(&*cards[0].1.name, "Intel ffff");
    }

    #[test]
    fn device_names() {
        let ids = "1002  AMD\n\t5916  Wrong\n8086  Intel Corporation\n\
                   \t5916  Kaby Lake GT2 [HD Graphics 620]\n\t\t17aa 1  Sub\n\t5917  Plain\n";
        assert_eq!(
            find_device(ids, "8086", "5916").as_deref(),
            Some("HD Graphics 620")
        );
        assert_eq!(find_device(ids, "8086", "5917").as_deref(), Some("Plain"));
        assert_eq!(find_device(ids, "8086", "0000"), None);
        assert_eq!(find_device("", "", ""), None);
    }

    #[test]
    fn server_without_gpu_reports_once_and_stops() {
        let mut collector = GpuCollector {
            backends: Vec::new(),
            clock: RateClock::default(),
            finished: false,
        };
        let update = collector.collect(Now::read());
        assert!(matches!(update, Some(Update::Gpus(Sample::Unavailable))));
        assert!(collector.collect(Now::read()).is_none());
    }
}
