<div align="center">

<h1>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/logo/rattop-logo-dark.png">
  <img alt="rattop" src="assets/logo/rattop-logo-light.png" width="560">
</picture>
</h1>

**See what your Linux system is doing, and what it was doing a minute ago.**

A fast, clearly structured system monitor for the terminal,
written in Rust with [Ratatui](https://ratatui.rs).

[![CI](https://github.com/ro011110ot/rattop/actions/workflows/ci.yml/badge.svg)](https://github.com/ro011110ot/rattop/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)
![Linux](https://img.shields.io/badge/platform-Linux-lightgrey.svg)

[Features](#features) · [Installation](#installation) · [Keys](#keys) ·
[Configuration](#configuration) · [Plugins](#plugins) · [Monitoring](#scripts-and-monitoring)

![rattop with graphs for CPU, memory, disks, network and graphics next to the process list](docs/images/main.png)

</div>

## Features

| | |
|---|---|
| ⏪ **Rewind** | Go back through the last 10 minutes and see which process caused a peak. |
| ⏳ **Waiting, not only load** | `stall` shows how long tasks had to wait for CPU, memory and disk (PSI). |
| 📦 **Groups** | Processes added up per service, app, container and virtual machine, or as a tree. |
| 🧩 **Plugins** | Your own script prints JSON and gets its own panel, with meters and graphs. |
| 🔔 **Alarms** | Your own limits, on the screen and, if you like, on the desktop. |
| 🎮 **Graphics** | Intel, AMD and NVIDIA, with the usage per process where the driver tells it. |
| 🌐 **Network** | Traffic per interface, and how much TCP data had to be sent again. |
| 📈 **Export** | One line of JSON for scripts, metrics for Prometheus. |
| 🎨 **Themes** | Reads the themes of btop. Works with 16 colors and with `NO_COLOR` too. |

And what you expect from a system monitor: clocks, temperatures, power, swap, zram, file
systems, battery, a filter, signals and priorities.

**Honest values:** what cannot be measured is hidden or shown as `n/a`, never as an invented
0. Color is never the only information.

### Rewind

Something was slow, and now it is over? Press `,` or `<` and look at that moment again: all
panels, the graphs and the processes with the highest usage. The line at the bottom shows
the CPU usage of the last 10 minutes.

![rattop 35 seconds in the past, with processes grouped by app and container](docs/images/rewind.png)

<sub>Both pictures show invented example data.</sub>

## Installation

rattop runs on Linux and needs Rust 1.88 or newer to build:

```bash
cargo install --locked rattop
```

For the newest state from this repository, use
`cargo install --locked --git https://github.com/ro011110ot/rattop`.
[CHANGELOG.md](CHANGELOG.md) lists what is new in each version.

### With an entry in the start menu

`install.sh` installs the program for your user in `~/.local`, with an icon and an entry in
the start menu that opens rattop in a terminal. In a clone it builds the program first; in
an unpacked [release](https://github.com/ro011110ot/rattop/releases) from 0.1.2 on, it uses
the finished one.

```bash
git clone https://github.com/ro011110ot/rattop
cd rattop
./install.sh
```

| Option | Effect |
|---|---|
| `--menu-only` | only the icon and the menu entry, for example after `cargo install` |
| `--system` | for all users, in `/usr/local`; needs root |
| `--prefix DIR` | install in another directory |
| `--uninstall` | remove what the script installed; your settings stay |

<details>
<summary><b>NVIDIA graphics</b></summary>

Add `--features nvidia`. The library of the driver is loaded when the program starts;
without it, the rest still works.

</details>

<details>
<summary><b>Arch Linux package</b></summary>

`packaging/arch` has a `PKGBUILD` with the menu entry, completions and the manual page:

```bash
git clone https://github.com/ro011110ot/rattop
cd rattop/packaging/arch
makepkg -si
```

</details>

<details>
<summary><b>Debian, Proxmox and other servers</b></summary>

Every [release](https://github.com/ro011110ot/rattop/releases) has a finished program for
x86-64. It is static, so it does not depend on the glibc version of the server. NVIDIA is
not supported in it.

```bash
url=https://github.com/ro011110ot/rattop/releases/latest/download/rattop-x86_64-linux.tar.gz
curl -fLO "$url" -fLO "$url.sha256"
sha256sum -c rattop-x86_64-linux.tar.gz.sha256 && tar xzf rattop-x86_64-linux.tar.gz
./rattop/rattop
```

Or build it yourself in a clone of this repository and copy this one file:

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --locked --release --target x86_64-unknown-linux-musl
scp target/x86_64-unknown-linux-musl/release/rattop server:
```

</details>

<details>
<summary><b>Completions and manual page</b></summary>

The directories must exist.

```bash
rattop --man > ~/.local/share/man/man1/rattop.1
rattop --completions bash > ~/.local/share/bash-completion/completions/rattop
rattop --completions fish > ~/.config/fish/completions/rattop.fish
rattop --completions zsh > _rattop    # move it to a directory in your $fpath
```

</details>

### More values with `cap_perfmon`

rattop runs as a normal user. Some values are then missing or incomplete:

| Value | Normal user | With `cap_perfmon` |
|---|---|---|
| Intel GPU usage | only your own processes | all processes |
| CPU power in watts | missing | shown |
| Disk usage per process | only your own processes | only your own processes |

```bash
sudo setcap cap_perfmon+ep "$(command -v rattop)"
```

<details>
<summary><b>What does this allow?</b></summary>

The program may observe the performance of the whole system, including processes of other
users. rattop uses it only to read the counters of the GPU and of the CPU power. It allows
no changes and gives no access to files, and it is much less than running the program as
root.

- Everybody who can start this file gets these values. On a computer with several users,
  decide whether you want that.
- The right belongs to the file. After an update or a new build, run the command again.
- Remove it with `sudo setcap -r "$(command -v rattop)"`.

As root, for example on a Proxmox host, everything is visible without this command.

</details>

## Keys

`?` shows all keys and explains the terms on the screen. `man rattop` has the same list.

| Key | Action |
|---|---|
| <kbd>↑</kbd> <kbd>↓</kbd> <kbd>j</kbd> <kbd>k</kbd> <kbd>PgUp</kbd> <kbd>PgDn</kbd> <kbd>g</kbd> <kbd>G</kbd> | move in the process list |
| <kbd>Enter</kbd> | details of the process, or open a group |
| <kbd>/</kbd> | filter by name, command, user or PID; `!text` is a regular expression |
| <kbd>s</kbd> <kbd>S</kbd> <kbd>r</kbd> | sort column, reverse the order |
| <kbd>e</kbd> <kbd>c</kbd> | tree, groups |
| <kbd>F</kbd> | follow the selected process |
| <kbd>x</kbd> <kbd>z</kbd> <kbd>n</kbd> | send a signal, freeze or continue, change the priority; all ask first |
| <kbd>Space</kbd> | pause, or back to live |
| <kbd>,</kbd> <kbd>.</kbd>   <kbd>;</kbd> <kbd>:</kbd>   <kbd>&lt;</kbd> <kbd>&gt;</kbd> | rewind and forward by 1 s, 10 s, 1 min |
| <kbd>1</kbd> to <kbd>7</kbd> | show or hide panels |
| <kbd>p</kbd> <kbd>P</kbd> | next, previous preset |
| <kbd>Tab</kbd> | next panel to scroll |
| <kbd>+</kbd> <kbd>-</kbd> | longer or shorter interval |
| <kbd>o</kbd> | options |
| <kbd>q</kbd> | quit |

The mouse works for the wheel, rows and column titles.

## Configuration

All settings are optional. Print a commented file with every default:

```bash
mkdir -p ~/.config/rattop
rattop --default-config > ~/.config/rattop/config.toml
```

The most common settings can also be changed with <kbd>o</kbd> and saved from there; your
comments stay. Options on the command line win over the file, see `rattop --help`.

- **Themes:** also from `~/.config/btop/themes`. `rattop --list-themes` shows what it finds.
- **Colors:** if they look wrong over SSH, try `--color truecolor` or `--color 256`.
- **Alarms:** see `[[alarms]]` in the file. Messages on the desktop are off by default and
  need `notify-send`.
- **Container names:** with `container_names = true`, rattop asks Docker and Podman for the
  names of containers, else it shows their IDs. This is off by default, because access to
  the Docker socket is as powerful as root. rattop sends only one request, which reads the
  list of containers.

## Plugins

A plugin is a program in any language that prints JSON. This is a complete one:

```bash
#!/bin/sh
count=$(find /var/spool/mail -type f | wc -l)
echo "{\"version\": 1, \"rows\": [{\"label\": \"mails\", \"value\": $count}]}"
```

Enter it in the config file, and it gets a panel:

```toml
[[plugins]]
name = "mail"
command = ["/home/me/bin/mails.sh"]
interval = 60
```

Only programs in your config file are started. They run with your rights and end together
with rattop. [docs/plugins.md](docs/plugins.md) explains the format, and
[plugins/](plugins) has two examples: failed systemd services and ping times with a graph.

## Scripts and monitoring

```bash
rattop --once --json | jq .memory
```

This measures for one interval and prints one line. Missing values are `null`.

`rattop --serve` offers metrics for Prometheus at `http://127.0.0.1:9469/metrics` without a
terminal. With `[prometheus]` in the config file, they are also there while the normal
program runs. There is no password, so think twice before you use another address than
127.0.0.1.

Command lines are in neither of them, because they can contain passwords.

## Known limits

- Without root, the disk usage of processes of other users is unknown.
- The disk priority only has an effect with some I/O schedulers, such as BFQ.
- Thermal throttling is only counted by Intel CPUs.
- AMD and NVIDIA graphics are not yet tested on real hardware. Reports are welcome.

## Development

[docs/architecture.md](docs/architecture.md) explains the structure, and
[docs/performance.md](docs/performance.md) has measurements against btop.

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo deny check
```

The logo and the icons are in [assets/](assets), with the SVG sources in `assets/src`. After
a change there, `uv run assets/render.py` renders the PNG and ICO files again; it needs
`resvg`.

## Thanks

To [btop](https://github.com/aristocratos/btop) for the inspiration, and to
[Ratatui](https://ratatui.rs) for the foundation. rattop is an independent project and not a
port, and the themes of btop are not part of it. The name in the logo is set in
[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono) (OFL-1.1).

## License

[MIT](LICENSE)
