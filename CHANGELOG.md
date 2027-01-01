# Changelog

The versions follow [Semantic Versioning](https://semver.org). Before 1.0, a new minor
version (0.x) may change the config file, the keys or the output.

## Unreleased

- `install.sh`: KDE notices at once when the menu entry gets another path. Before, a second
  installation could leave an entry that did not find the program

## 0.1.2 (2027-01-01)

- A logo, and icons from 16 to 512 pixels as PNG, SVG and ICO
- `install.sh` installs the program with an icon and an entry in the start menu; the release
  archive and the Arch package have them too

## 0.1.1 (2026-12-28)

The program itself is the same as in 0.1.0.

- The README explains how to install the finished, static program for x86-64 Linux that comes
  with every release
- New versions reach crates.io straight from the CI, without a stored token

## 0.1.0 (2026-12-28)

The first release.

- Panels for CPU, memory and swap, disks, network, graphics, processes and plugins, with
  graphs, presets and an options menu
- Processes as a list, a tree or in groups per service, app, container and virtual machine;
  filter, details, follow, signals, freeze and priorities
- Rewind through the last 10 minutes, with a timeline of CPU peaks and alarms
- Pressure (PSI), thermal throttling, CPU power, battery and TCP data that was sent again
- Graphics from Intel and AMD, and from NVIDIA with the feature `nvidia`
- Alarms with hysteresis, optionally as messages on the desktop
- Names of Docker and Podman containers, off by default
- Plugins: your own programs that print JSON
- One measurement as JSON (`--once --json`), and metrics for Prometheus (`--serve`)
- Themes of btop, 16 and 256 colors and `NO_COLOR`
- Completions, a manual page and a package for Arch Linux
