# Brief: a system monitor in Rust with Ratatui (alternative to btop)

> The original brief from December 2026, translated from German. Later decisions, such as the
> name, unsigned local commits and phase 7 with plugins, are in `.claude/CLAUDE.md`.

Build a fast, clearly structured system monitor for the terminal. The model is btop, but the
result is an independent project and not a port. The project name is the name of the current
directory.

## Way of working

- Work through phases 0 to 6 in order. At the end of each phase (in phase 5 after 5a and
  5b): briefly summarize what is done and what is open, then **stop and wait for my OK**.
- Before my OK to phase 2, you write no application code.
- Answer in German in the chat. Code, comments, README, program output, skill files, `docs/`
  and commit messages are completely in English.
- Small commits, one topic each (Conventional Commits). Do not push. My commits are signed
  with a Nitrokey: if signing fails, tell me and do not work around it.
- You do not run `sudo`, `setcap` or package installations yourself, but give me the command.
- Do not guess APIs. If something is not in the skill, look it up in the source code of the
  version used.

## Target systems

| System | Special features |
|---|---|
| ThinkPad L570, CachyOS, 32 GB RAM (main system) | Intel HD Graphics 620 (Kaby Lake, `i915` driver), battery, 3440x1440 monitor, so very wide terminals too |
| VPS, Debian 13 | over SSH, usually no sensors, no GPU, no battery |
| Mini PC, Proxmox VE, i3-7100, 8 GB RAM | host with VMs and LXC containers |

Linux only. If a data source is missing, its area disappears or shows `n/a`. The program never
crashes because of that and never shows an invented 0.

## Phase 0: read the Ratatui docs and save them as a skill

1. Find out the current stable version (as of December 2026: 0.30.2, MSRV 1.88) and check
   `rustc --version`.
2. Read the documentation completely, starting at
   https://docs.rs/ratatui/latest/ratatui/
   The start page alone is not enough. Clone the repository with the matching tag
   (`ratatui-v0.30.2`) to `~/.cache/<project>-research/` and read the doc comments in the
   source code, because docs.rs is generated from them. This includes:
   - all modules of `ratatui`, `ratatui-core`, `ratatui-widgets`, `ratatui-crossterm`,
     `ratatui-macros`
   - all examples, `BREAKING-CHANGES.md` and `CHANGELOG.md` from 0.28 on
   - concepts and recipes from https://ratatui.rs (repository `ratatui/ratatui-website`)
3. Keep `docs/ratatui-coverage.md` as a checklist of all modules and widgets, and only tick
   off what you have really read.
4. Create the skill:

   ```text
   .claude/skills/ratatui/
   ├── SKILL.md            # < 300 lines: when to use, core rules, index of references
   └── references/
       ├── app-lifecycle.md    # run/init/restore, panic hook, event loop
       ├── layout.md
       ├── styling-text.md
       ├── widgets.md          # every built-in widget with a minimal example
       ├── custom-widgets.md   # Widget, StatefulWidget, writing to Buffer
       ├── canvas-charts.md
       ├── testing.md          # TestBackend, snapshots
       └── breaking-changes.md # outdated patterns to avoid
   ```

   - `SKILL.md` needs frontmatter with `name` and a `description` that clearly says when the
     skill applies.
   - Note the documented version. Summarize in your own words instead of copying the docs.
   - Compile all examples of the skill once in a throwaway crate outside of the project.

**Done when** the checklist is complete and all examples compile.

## Phase 1: analyze btop

Clone https://github.com/aristocratos/btop into the same cache directory and note the commit.
Read above all:

- `src/btop.cpp` (main loop, runner thread), `src/btop_shared.hpp` (data models)
- `src/linux/btop_collect.cpp` (all data sources)
- `src/linux/intel_gpu_top/` (Intel GPU through the i915 PMU)
- `src/btop_draw.cpp`, `src/btop_theme.cpp`, `src/btop_input.cpp`, `src/btop_menu.cpp`,
  `src/btop_config.cpp`
- `themes/*.theme`, `CHANGELOG.md` and the open issues with the most reactions

Write `docs/btop-analysis.md` with:

- a table: metric → file or API → calculation → required rights
- architecture, threads and drawing strategy
- a complete list of features and keys
- weaknesses and frequent wishes from the issues that we can solve better

btop is licensed under Apache-2.0. Take over concepts, but do not translate code line by line.
If parts are taken over (such as theme files), their license and source belong with them.

## Phase 2: choose the crates and define the architecture

### Crates

Check every candidate for its current version, last release, license, MSRV, dependencies and
cost per measurement. Give the reasons for the choice in `docs/crates.md`, including the
rejections.

| Area | Candidates | Note |
|---|---|---|
| TUI | `ratatui`, `crossterm` | get crossterm through Ratatui, so that only one version is in the tree |
| CPU, RAM, processes, network, disk, PSI | `procfs` versus `sysinfo` | leaning towards `procfs` (Linux only, more details); measure both, do not build in both |
| Sensors | hwmon directly from `/sys/class/hwmon` | `lm-sensors` only with a real benefit |
| NVIDIA GPU | `nvml-wrapper` | loads the library at run time, Cargo feature |
| AMD GPU | `amdgpu-sysfs`, `libamdgpu_top` or sysfs directly | mind the licenses: `amdgpu-sysfs` is LGPL-3.0 |
| Intel GPU | sysfs, DRM `fdinfo`, i915 PMU through `perf_event_open` | see below |
| Battery | sysfs directly or `starship-battery` | |
| System calls, signals | `rustix` or `nix` | only one of them |
| CLI, config, errors, logs | `clap`, `serde` + `toml`, `color-eyre`, `tracing` | logs go to a file, never to the TUI |
| Tests, benchmarks | `insta`, `criterion` | |

### Intel GPU (the most important case on my laptop)

- Without rights: clock from sysfs, usage by my own processes through
  `/proc/<pid>/fdinfo` (`drm-engine-*`).
- With `cap_perfmon`: total usage per engine (render, video, blitter) through the i915 PMU.
- An integrated GPU has no VRAM of its own and usually no temperature sensor of its own. Show
  that honestly instead of inventing values.
- The interface shows which source is active and gives a hint if `setcap` would make more
  possible.

### Architecture

Data collection, state and display are strictly separate:

```text
src/
├── main.rs        # CLI, terminal setup, wiring only
├── app/           # state, actions, update logic (no I/O, no rendering)
├── collect/       # one module per source: cpu, mem, disk, net, sensors, battery, process
│   └── gpu/       # trait GpuBackend + intel, amd, nvidia
├── model/         # plain snapshot types, ring-buffer history
├── ui/            # layout, one module per panel, custom widgets (graph, meter)
├── theme/         # gradients, thresholds, btop theme parser
├── config/
└── input/         # key and mouse mapping -> actions
```

- Collectors run outside of the UI thread and send snapshots over a bounded channel. A hung
  source (such as a dead NFS mount) must not block the interface.
- Every collector is given its root path (`/proc`, `/sys`), so that tests run with fixtures.
- Rates are calculated from the time that has really passed, not from the configured interval.
  Handle counter overflows, suspend and vanished devices.
- Identify processes by PID **and** start time, so that a reused PID never gets a signal.
- No `unwrap()` or `expect()` outside of tests. `unsafe` only encapsulated and with a
  `// SAFETY:` comment.
- The history for rewinding (10 minutes, phase 5) is planned for now already: panels always
  draw from a snapshot passed to them and never from live data. Estimate the memory it needs
  in phase 2.
- No async as long as no clear reason for it is documented.

At the end of this phase, present to me: the crate table, the module plan and an ASCII layout
for 80x24, 120x40 and an ultrawide terminal with about 400 columns.

## Phase 3: MVP

- Panels: CPU (total and per core, clock, load, temperature), RAM and swap, disks (space,
  read/write, usage), network (down/up per interface), GPU, processes
- History graphs with braille characters, with block characters as a fallback
- Process list: sort, filter, scroll, tree view, send a signal (always with a confirmation
  that shows name and PID)
- Vim keys, arrow keys, mouse, help with `?`
- The terminal is restored cleanly on exit, error, panic, SIGTERM and Ctrl-Z/`fg`

### Colors by usage

CPU, RAM, swap, GPU, temperature, disk I/O and network change their color continuously. They
all use **one** shared function: percentage → color.

| Percent | Color |
|---|---|
| 0 | green |
| 50 | yellow |
| 75 | orange |
| 90 and more | red |

Not every value is a percentage by itself. This is how they are converted:

- **RAM**: `(MemTotal - MemAvailable) / MemTotal`, so that cache does not count as used.
- **Temperature**: between 30 °C and the critical value of the sensor (`temp*_crit`, else
  `temp*_max`, else 95 °C, configurable).
- **Disk I/O**: share of the time in which the device was busy (`io_ticks`), not MB/s. The
  help says that 100 % does not mean fully loaded with NVMe.
- **Network**: share of the link speed from `/sys/class/net/*/speed`. If that is missing
  (Wi-Fi, VPN), a value from the config applies, else the moving peak value.

Thresholds and colors can be configured per metric. Truecolor, 256 colors, 16 colors and
`NO_COLOR` are supported. Color is never the only information: the number is always next to
it.

## Phase 4: features on the level of btop

- Config at `$XDG_CONFIG_HOME/<project>/config.toml`, commented template with
  `--default-config`, understandable error messages with a line number
- Load btop themes (`.theme`) directly, plus a default theme of our own
- Layout presets and panels that can be shown and hidden, options menu in the program
- CPU power in watts (RAPL), battery, fans, uptime
- Process details, follow a process, pause the display
- Adjustable interval

## Phase 5: more than btop

All points are firmly planned. Implement them in this order, each as its own commit with
tests. Stop after 5a and after 5b and wait for my OK.

### 5a: analysis

1. **PSI** (`/proc/pressure`): shows whether CPU, RAM or I/O is really slowing things down
2. **Per process**: disk I/O and GPU usage as sortable columns
3. **Grouping** by cgroup: systemd unit, LXC, Docker, Proxmox VM, with sums per group. The
   assignment comes from `/proc/<pid>/cgroup` and also works without access to the Docker
   socket.
4. **Rewinding over 10 minutes**:
   - All panels show the state at the chosen moment, including the process list.
   - Keys for 1 s, 10 s and 1 min back and forward, and back to live. In addition, a timeline
     that marks CPU peaks and alarms.
   - Collection goes on during rewinding. A clear note shows that the view is not live and
     how old it is.
   - At most one state per second is stored, even with a shorter interval. So the 10 minutes
     always hold. The duration is configurable, default `history_minutes = 10`.
   - Per state: all totals plus the union of the top 20 processes by CPU, RAM, disk I/O and
     GPU. The interface says that the process list is shortened in the past.
   - Only in RAM, nothing on disk. Store names and command lines only once and refer to them.
   - Signals and priority changes are blocked in the past.

### 5b: control and export

5. **Alarms**: threshold exceeded for longer than X seconds → mark in the UI and on the
   timeline, optionally a desktop notification. With hysteresis, so that nothing flickers.
6. **Process control**: freeze and continue, change `nice` and `ionice`, with confirmation
7. **CPU throttling**: show throttling events and the governor
8. **Headless mode**: `--once --json` for scripts, with a version number in the schema
9. **Prometheus endpoint** for Grafana: off by default, only on `127.0.0.1`, address
   configurable. Command lines are never exported, because they can contain passwords.

Not part of the project: Windows, macOS, a plugin system, remote access to other hosts.

## Phase 6: quality and delivery

- `cargo fmt --check`, `cargo clippy --all-targets --all-features -- -D warnings` and
  `cargo test` run without errors, and so does `cargo deny check`
- Unit tests with fixtures from `/proc` and `/sys`, also for missing, empty and broken files.
  Fixtures contain no host names, IPs, serial numbers or user names.
- Snapshot tests with `TestBackend` for all three layout sizes
- Goals on the ThinkPad at a 1 s interval: under 1 % total CPU load, under 30 MB RSS (under
  50 MB with the full 10 minute history), start in under 200 ms. Measure against btop under
  the same conditions and report the real numbers, even if a goal is missed.
- Static musl build without NVIDIA for Debian and Proxmox, so that the glibc version does not
  matter
- README with installation, keys, config and the `setcap` command, including an explanation of
  what the rights allow
- Shell completions, man page, CI for GitHub and a PKGBUILD

## Start

First create a `CLAUDE.md` with the permanent rules from this brief (under 80 lines, with a
reference to the skill and `docs/`) and save this brief as `docs/spec.md`. Then begin with
phase 0.
