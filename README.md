# rattop

A fast, clearly structured system monitor for the Linux terminal, written in Rust with
[Ratatui](https://ratatui.rs). Inspired by [btop](https://github.com/aristocratos/btop),
but an independent project and not a port.

```text
rattop  testhost  load 0.82 0.64 0.51  bat 87% -12.3W 2h 10m  procs 6  up 4d 15h  1.0s
╭ CPU  Test CPU 9000 ───────────────────────── 80%  2.4 GHz  54°C  stall 18%  6.4 W ╮
│                  ⡆  ⢰   ⡆  ⢰   ⡆  ⢰   ⡆  ⢰    C0  ■■■■■■■■■■···  80%  0.8G 51°C  │
│                 ⢠⡇  ⣼  ⢠⡇  ⣼  ⢠⡇  ⣼  ⢠⡇  ⣼  ⢠ C1  ■■■■■■■■■■■··  87%  1.3G 51°C  │
│                 ⣿⣿ ⢸⣿⡇ ⣿⣿ ⢸⣿⡇ ⣿⣿ ⢸⣿⡇ ⣿⣿ ⢸⣿⡇ ⣿ C2  ■■■■■■■■■■■■·  94%  1.8G 53°C  │
╰───────────────────────────────────────────────────────────────────────────────────╯
```

## What it shows

- CPU with clock, temperature and power, memory, swap, zram, disks and file systems,
  network, TCP data that was sent again, battery, and Intel, AMD or NVIDIA graphics
- how long tasks had to **wait** for CPU, memory and disk (`stall`, from the kernel's PSI),
  not only how busy these are
- processes as a list, as a tree, or added up per service, app, container and VM
- the last 10 minutes: pause and **rewind** to see what caused a peak
- values of **your own programs** in panels of their own, see [plugins](docs/plugins.md)
- alarms with your own limits, thermal throttling, JSON output and Prometheus metrics

What cannot be measured is hidden or shown as `n/a`, never as an invented 0. Color is never
the only information. It runs on Linux only.

## Installation

rattop is not on crates.io yet. Build it from a clone of this repository. It needs Rust
1.88 or newer:

```bash
cargo install --locked --path .
```

With NVIDIA graphics, add `--features nvidia`. The library of the driver is loaded when the
program starts; without it, the rest still works.

### Debian, Proxmox and other servers

A static program does not depend on the glibc version of the server. Build it once and copy
this one file. NVIDIA is not supported in it.

```bash
rustup target add x86_64-unknown-linux-musl
cargo build --locked --release --target x86_64-unknown-linux-musl
scp target/x86_64-unknown-linux-musl/release/rattop server:
```

### Completions and manual page

```bash
rattop --man > ~/.local/share/man/man1/rattop.1
rattop --completions bash > ~/.local/share/bash-completion/completions/rattop
rattop --completions fish > ~/.config/fish/completions/rattop.fish
rattop --completions zsh > _rattop    # move it to a directory in your $fpath
```

The directories must exist.

## More values with `cap_perfmon`

rattop runs as a normal user. Some values are then missing or incomplete:

| Value | Normal user | With `cap_perfmon` |
|---|---|---|
| Intel GPU usage | only your own processes | all processes |
| CPU power in watts | missing | shown |
| Disk usage per process | only your own processes | only your own processes |

```bash
sudo setcap cap_perfmon+ep "$(command -v rattop)"
```

What this allows: the program may observe the performance of the whole system, including
processes of other users. rattop uses it only to read the counters of the GPU and of the CPU
power. It allows no changes and gives no access to files, and it is much less than running
the program as root.

- Everybody who can start this file gets these values. On a computer with several users,
  decide whether you want that.
- The right belongs to the file. After an update or a new build, run the command again.
- Remove it with `sudo setcap -r "$(command -v rattop)"`.

As root, for example on a Proxmox host, everything is visible without this command.

## Keys

`?` shows all keys and explains the terms on the screen. `man rattop` has the same list.

| Key | Action |
|---|---|
| Up Down, `j` `k`, PgUp PgDn, `g` `G` | move in the process list |
| Tab | next panel to scroll |
| Enter | details of the process, or open a group |
| `/` | filter by name, command, user or PID; `!text` is a regular expression |
| `s` `S`, `r` | sort column, reverse the order |
| `e`, `c` | tree, groups |
| `F` | follow the selected process |
| `x`, `z`, `n` | send a signal, freeze or continue, change the priority; all ask first |
| Space | pause, or back to live |
| `,` `.`, `;` `:`, `<` `>` | rewind and forward by 1 s, 10 s, 1 min |
| `1` to `7`, `p` `P` | show or hide panels, change the preset |
| `+` `-` | longer or shorter interval |
| `o` | options |
| `q` | quit |

The mouse works for the wheel, rows and column titles.

## Configuration

All settings are optional. Print a commented file with every default:

```bash
mkdir -p ~/.config/rattop
rattop --default-config > ~/.config/rattop/config.toml
```

The most common settings can also be changed with `o` and saved from there; your comments
stay. Options on the command line win over the file, see `rattop --help`.

- **Themes:** rattop reads the themes of btop, also from `~/.config/btop/themes`.
  `rattop --list-themes` shows what it finds.
- **Colors:** if they look wrong over SSH, try `--color truecolor` or `--color 256`.
  `NO_COLOR` is respected.
- **Container names:** with `container_names = true`, rattop asks Docker and Podman for the
  names of containers. This is off by default, because access to the Docker socket is as
  powerful as root. rattop sends only one request, which reads the list of containers.
- **Plugins:** a program in any language prints a line of JSON, and rattop makes a panel from
  it. `plugins/` has two examples, [docs/plugins.md](docs/plugins.md) explains the format.
  Only programs in your config file are started, with your rights.
- **Alarms:** see `[[alarms]]` in the file. Messages on the desktop are off by default and
  need `notify-send`.

## For scripts and monitoring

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
- Docker and Podman containers are shown with their ID, unless you set `container_names`.

## Development

`docs/architecture.md` explains the structure, `docs/performance.md` has measurements
against btop.

```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo deny check
```

## License

[MIT](LICENSE). Themes of btop are not part of this project.
