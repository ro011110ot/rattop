use std::path::Path;

use super::{Roots, list, read_number, read_text};
use crate::model::{Battery, BatteryState};

#[derive(Default)]
struct Sum {
    /// Watt hours, if every battery reports them.
    energy: Option<(f64, f64)>,
    percent: Vec<f64>,
    watts: Option<f64>,
    states: Vec<BatteryState>,
}

/// All batteries of the computer together. Some laptops have two.
pub fn read(roots: &Roots) -> Option<Battery> {
    let base = roots.sys.join("class/power_supply");
    let mut sum = Sum::default();
    for name in list(&base) {
        add(&base.join(name), &mut sum);
    }
    if sum.states.is_empty() {
        return None;
    }
    let has = |state| sum.states.contains(&state);
    let state = if has(BatteryState::Discharging) {
        BatteryState::Discharging
    } else if has(BatteryState::Charging) {
        BatteryState::Charging
    } else {
        BatteryState::Idle
    };
    let average = || {
        let count = sum.percent.len() as f64;
        (count > 0.0).then(|| sum.percent.iter().sum::<f64>() / count)
    };
    let percent = match (&sum.percent[..], sum.energy) {
        // The value of the kernel also considers a charge limit.
        ([single], _) => Some(*single),
        (_, Some((now, full))) if full > 0.0 => Some((now / full * 100.0).min(100.0)),
        _ => average(),
    };
    let watts = sum.watts.filter(|watts| *watts > 0.0);
    let hours = sum
        .energy
        .zip(watts)
        .and_then(|((now, full), watts)| match state {
            BatteryState::Discharging => Some(now / watts),
            BatteryState::Charging => Some((full - now).max(0.0) / watts),
            BatteryState::Idle => None,
        });
    Some(Battery {
        percent,
        state,
        watts,
        seconds: hours.map(|hours| hours * 3600.0),
    })
}

fn add(path: &Path, sum: &mut Sum) {
    let is = |file: &str, value: &str| read_text(path.join(file)).as_deref() == Some(value);
    // The scope `Device` belongs to a mouse or a headset.
    if !is("type", "Battery") || is("scope", "Device") || is("present", "0") {
        return;
    }
    // Micro units.
    let number = |file: &str| read_number::<f64>(path.join(file)).map(|value| value.abs() / 1e6);
    let volts = number("voltage_now");
    let energy = |what: &str| {
        number(&format!("energy_{what}"))
            .or_else(|| Some(number(&format!("charge_{what}"))? * volts?))
    };
    let own = energy("now").zip(energy("full"));
    sum.energy = match (sum.energy, own) {
        (Some((now, full)), Some(own)) => Some((now + own.0, full + own.1)),
        (None, own) if sum.states.is_empty() => own,
        _ => None,
    };
    let percent = read_number::<f64>(path.join("capacity"))
        .filter(|value| (0.0..=100.0).contains(value))
        .or_else(|| own.map(|(now, full)| (now / full * 100.0).min(100.0)));
    sum.percent
        .extend(percent.filter(|value| value.is_finite()));
    let watts = number("power_now").or_else(|| Some(number("current_now")? * volts?));
    if let Some(watts) = watts {
        *sum.watts.get_or_insert(0.0) += watts;
    }
    sum.states
        .push(match read_text(path.join("status")).as_deref() {
            Some("Discharging") => BatteryState::Discharging,
            Some("Charging") => BatteryState::Charging,
            _ => BatteryState::Idle,
        });
}

#[cfg(test)]
mod tests {
    use super::super::testing::Tree;
    use super::*;

    fn battery(tree: &Tree, name: &str, files: &[(&str, &str)]) {
        for (file, value) in files {
            tree.file(&format!("sys/class/power_supply/{name}/{file}"), value);
        }
    }

    #[test]
    fn remaining_time() {
        let tree = Tree::new();
        battery(
            &tree,
            "BAT0",
            &[
                ("type", "Battery\n"),
                ("status", "Discharging\n"),
                ("capacity", "80\n"),
                ("energy_now", "30000000\n"),
                ("energy_full", "37000000\n"),
                ("power_now", "15000000\n"),
            ],
        );
        battery(
            &tree,
            "mouse",
            &[("type", "Battery"), ("scope", "Device"), ("capacity", "5")],
        );
        battery(&tree, "AC", &[("type", "Mains")]);
        let result = read(&tree.roots()).unwrap();
        assert_eq!(result.percent, Some(80.0));
        assert_eq!((result.watts, result.seconds), (Some(15.0), Some(7200.0)));
    }

    #[test]
    fn two_batteries_with_charge_values() {
        let tree = Tree::new();
        for (name, status, now) in [("BAT0", "Charging", "1000000"), ("BAT1", "Full", "3000000")] {
            battery(
                &tree,
                name,
                &[
                    ("type", "Battery"),
                    ("status", status),
                    ("capacity", "50"),
                    ("charge_now", now),
                    ("charge_full", "4000000"),
                    ("voltage_now", "10000000"),
                    ("current_now", "1000000"),
                ],
            );
        }
        let result = read(&tree.roots()).unwrap();
        assert_eq!(result.state, BatteryState::Charging);
        assert_eq!((result.percent, result.watts), (Some(50.0), Some(20.0)));
        assert_eq!(result.seconds, Some(7200.0));
    }

    #[test]
    fn idle_battery_has_no_time() {
        let tree = Tree::new();
        battery(
            &tree,
            "BAT0",
            &[
                ("type", "Battery"),
                ("status", "Not charging"),
                ("power_now", "0"),
            ],
        );
        let result = read(&tree.roots()).unwrap();
        assert_eq!(
            (result.percent, result.watts, result.seconds),
            (None, None, None)
        );
        assert_eq!(read(&Tree::new().roots()), None);
    }
}
