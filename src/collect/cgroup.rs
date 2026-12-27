//! Finds out from the cgroup of a process which service, app, container or virtual
//! machine it belongs to. Needs no access to Docker or other daemons.

use super::process::clean;
use crate::model::{Group, GroupKind};

/// The path in the unified hierarchy, or else the first one that says anything.
pub fn path(text: &str) -> Option<&str> {
    let paths = || text.lines().filter_map(|line| line.splitn(3, ':').nth(2));
    let unified = text.lines().find_map(|line| line.strip_prefix("0::"));
    // With both versions mounted, the unified path can be empty.
    let useful = unified.filter(|path| *path != "/");
    useful
        .or_else(|| paths().find(|path| *path != "/"))
        .or(unified)
        .or_else(|| paths().next())
}

/// The outermost unit counts: Docker inside of an LXC container belongs to the container.
pub fn group(path: &str) -> Group {
    let parts: Vec<String> = path
        .split('/')
        .filter(|part| !part.is_empty())
        .map(|part| clean(&unescape(part)))
        .collect();
    for (index, part) in parts.iter().enumerate() {
        let next = parts.get(index + 1).map(String::as_str);
        if let Some(group) = container(part, next) {
            return group;
        }
    }
    // The units of a user are below `user@1000.service`.
    let manager = parts.iter().position(|part| part.starts_with("user@"));
    let below = manager.map_or(&parts[..], |index| &parts[index + 1..]);
    let is_unit = |part: &&String| part.ends_with(".service") || part.ends_with(".scope");
    if let Some(unit) = below.iter().find(is_unit) {
        return self::unit(unit);
    }
    let name = parts.last().map_or("(none)", String::as_str);
    new(GroupKind::Other, name)
}

fn new(kind: GroupKind, name: &str) -> Group {
    Group {
        kind,
        name: name.to_owned(),
    }
}

fn container(part: &str, next: Option<&str>) -> Option<Group> {
    let next = next.unwrap_or_default();
    // Proxmox: `/lxc/101/ns`, `/lxc.monitor/101` and `/qemu.slice/100.scope`.
    match part {
        "lxc" | "lxc.payload" | "lxc.monitor" if !next.is_empty() => {
            return Some(new(GroupKind::Lxc, next));
        }
        "qemu.slice" if !next.is_empty() => {
            return Some(new(GroupKind::Vm, next.trim_end_matches(".scope")));
        }
        "docker" if is_hash(next) => return Some(new(GroupKind::Docker, &next[..12])),
        _ => {}
    }
    for prefix in ["lxc.payload.", "lxc.monitor."] {
        if let Some(name) = part.strip_prefix(prefix) {
            return Some(new(GroupKind::Lxc, name));
        }
    }
    let scope = part.strip_suffix(".scope")?;
    // libvirt: `machine-qemu-7-name`.
    let machines = [
        ("machine-qemu-", GroupKind::Vm),
        ("machine-lxc-", GroupKind::Lxc),
    ];
    for (prefix, kind) in machines {
        if let Some((_, name)) = scope.strip_prefix(prefix).and_then(|r| r.split_once('-')) {
            return Some(new(kind, name));
        }
    }
    let containers = [
        ("docker-", GroupKind::Docker),
        ("libpod-conmon-", GroupKind::Podman),
        ("libpod-", GroupKind::Podman),
        ("cri-containerd-", GroupKind::Container),
        ("crio-", GroupKind::Container),
    ];
    containers.into_iter().find_map(|(prefix, kind)| {
        let id = scope.strip_prefix(prefix).filter(|id| is_hash(id))?;
        Some(new(kind, &id[..12]))
    })
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn unit(unit: &str) -> Group {
    let name = unit.trim_end_matches(".service").trim_end_matches(".scope");
    if let Some(number) = name.strip_prefix("session-") {
        return new(GroupKind::Session, number);
    }
    // `dbus-:1.2-org.telegram.desktop@0.service` was started through D-Bus.
    let through_bus = || name.strip_prefix("dbus-:")?.split_once('-');
    if let Some((_, app)) = through_bus() {
        return new(GroupKind::App, app.split('@').next().unwrap_or(app));
    }
    let Some(app) = name.strip_prefix("app-") else {
        return new(GroupKind::Service, name);
    };
    // `app-org.kde.konsole-92087.scope` or `app-org.kde.kontact@autostart.service`. All
    // windows of a program are one group.
    let app = app.split('@').next().unwrap_or(app);
    let app = match app.rsplit_once('-') {
        Some((name, number)) if number.bytes().all(|byte| byte.is_ascii_digit()) => name,
        _ => app,
    };
    let app = ["flatpak-", "gnome-"]
        .iter()
        .find_map(|prefix| app.strip_prefix(prefix))
        .unwrap_or(app);
    new(GroupKind::App, app)
}

/// systemd writes special characters as `\x2d`.
fn unescape(text: &str) -> String {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("\\x") {
        bytes.extend_from_slice(before.as_bytes());
        match after
            .get(..2)
            .and_then(|hex| u8::from_str_radix(hex, 16).ok())
        {
            Some(byte) => {
                bytes.push(byte);
                rest = &after[2..];
            }
            None => {
                bytes.extend_from_slice(b"\\x");
                rest = after;
            }
        }
    }
    bytes.extend_from_slice(rest.as_bytes());
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn units_and_containers() {
        let hash = "0123456789abcdef".repeat(4);
        let user = "/user.slice/user-1000.slice/user@1000.service";
        let cases = [
            (
                format!("{user}/app.slice/dbus-:1.2-org.x.App@0.service"),
                "app org.x.App",
            ),
            (
                "/system.slice/dbus-broker.service".into(),
                "service dbus-broker",
            ),
            ("/system.slice/nginx.service".into(), "service nginx"),
            (
                "/system.slice/system-getty.slice/getty@tty1.service".into(),
                "service getty@tty1",
            ),
            ("/init.scope".into(), "service init"),
            (
                "/user.slice/user-1000.slice/session-3.scope".into(),
                "session 3",
            ),
            (
                format!("{user}/app.slice/syncthing.service"),
                "service syncthing",
            ),
            (
                format!(
                    "{user}/app.slice/app-org.kde.konsole.slice/app-org.kde.konsole-92.scope/tab(9).scope"
                ),
                "app org.kde.konsole",
            ),
            (
                format!("{user}/app.slice/app-google\\x2dchrome@6fb8.service"),
                "app google-chrome",
            ),
            (
                format!("{user}/app.slice/app-flatpak-org.x.App-12.scope"),
                "app org.x.App",
            ),
            (
                format!("/system.slice/docker-{hash}.scope"),
                "docker 0123456789ab",
            ),
            (format!("/docker/{hash}/init"), "docker 0123456789ab"),
            (
                format!("/machine.slice/libpod-{hash}.scope/container"),
                "podman 0123456789ab",
            ),
            (
                format!("/kubepods.slice/x.slice/cri-containerd-{hash}.scope"),
                "container 0123456789ab",
            ),
            ("/lxc/101/ns/init.scope".into(), "lxc 101"),
            ("/lxc.monitor/101".into(), "lxc 101"),
            (
                format!("/lxc/101/ns/system.slice/docker-{hash}.scope"),
                "lxc 101",
            ),
            ("/lxc.payload.web/system.slice".into(), "lxc web"),
            ("/qemu.slice/100.scope".into(), "vm 100"),
            (
                "/machine.slice/machine-qemu\\x2d7\\x2dtest\\x2dbox.scope/libvirt/emulator".into(),
                "vm test-box",
            ),
            ("/".into(), "other (none)"),
            ("/system.slice".into(), "other system.slice"),
        ];
        for (path, expected) in cases {
            let group = group(&path);
            assert_eq!(
                format!("{} {}", group.kind.label(), group.name),
                expected,
                "{path}"
            );
        }
    }

    #[test]
    fn strange_names_are_harmless() {
        assert_eq!(unescape("a\\x2db\\xzz\\x"), "a-b\\xzz\\x");
        assert_eq!(group("/system.slice/a\\x1b[31m.service").name, "a [31m");
        assert_eq!(group("/lxc").name, "lxc");
        assert_eq!(group("/docker/short").kind, GroupKind::Other);
    }

    #[test]
    fn hierarchies() {
        assert_eq!(path("0::/a.service\n"), Some("/a.service"));
        assert_eq!(path("3:cpu:/\n2:pids:/lxc/101\n0::/\n"), Some("/lxc/101"));
        assert_eq!(path("0::/\n"), Some("/"));
        assert_eq!(path(""), None);
    }
}
