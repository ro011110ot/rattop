# Crate selection (phase 2)

Checked on 2026-12-27 with data from crates.io and the source of the listed versions.
Toolchain: rustc 1.100.1. "Crates" is the number of crates in the normal dependency tree,
including the crate itself, for the features we use.

## Chosen

| Crate | Version | Released | License | MSRV | Crates | Used for |
|---|---|---|---|---|---|---|
| `ratatui` | 0.30.2 | 2026-06-19 | MIT | 1.88 | 69 | TUI; crossterm 0.29.0 only as `ratatui::crossterm` |
| `procfs` (no default features) | 0.18.0 | 2025-08-30 | MIT OR Apache-2.0 | 1.70 | 6 | Parsers for `/proc`, process access |
| `rustix` | 1.1.7 | 2026-12-22 | Apache-2.0 / MIT | 1.65 | 3 | `pidfd`, `statvfs`, priorities, clocks; already needed by `procfs` |
| `signal-hook` | 0.3.18 | | MIT OR Apache-2.0 | | 4 | SIGTERM, SIGHUP, SIGINT. 0.3 instead of 0.4, because crossterm already brings 0.3. |
| `clap` (derive) | 4.6.10 | 2026-11-24 | MIT OR Apache-2.0 | 1.85 | 17 | Command line |
| `serde`, `toml` | 1.0.230, 1.2.3 | 2026-12-08, 2026-11-25 | MIT OR Apache-2.0 | 1.71, 1.85 | 7 (`toml`) | Config; errors show line and column (tested) |
| `anyhow` | 1.0.105 | 2026-11-23 | MIT OR Apache-2.0 | 1.68 | 1 | Errors in `main` and at startup |
| `tracing`, `tracing-subscriber` | 0.1.45, 0.3.24 | 2026-12-14 | MIT | 1.71 | at most 17 | Log file |
| `regex-lite` | 0.1.9 | 2026-02-03 | MIT OR Apache-2.0 | 1.65 | 1 | `!regex` filter |
| `unicode-width` | 0.2.3 | 2026-10-28 | MIT OR Apache-2.0 | 1.66 | 1 | Cutting names; already used by Ratatui |

Optional or later:

| Crate | Version | Phase | Used for |
|---|---|---|---|
| `perf-event-open-sys` | 7.1.0 (2026-10-09, MIT OR Apache-2.0) | 3 | i915 PMU; later the `power` PMU for CPU watts |
| `nvml-wrapper` | 0.13.0 (2026-08-31, MIT OR Apache-2.0) | 3 | Cargo feature `nvidia`; loads the library at runtime |
| `toml_edit` | 0.25.22 | 4 | Save options without losing comments |
| `libc` | already in the tree | 4, 5b | `getifaddrs` and `ioprio_set`; `rustix` has neither |
| `serde_json` | 1.0.157 | 5b | `--once --json` |
| `clap_complete`, `clap_mangen` | 4.6.12, 0.3.4 | 6 | Completions, man page |
| `insta`, `criterion` | 1.49.0, 0.8.2 | from 3 | Development only |

Desktop notifications call `notify-send` (decided in phase 5b). `notify-rust` 4.19.1 would
bring a D-Bus client with an async runtime.

## `procfs` or `sysinfo`

Measured on the ThinkPad with 362 processes: release build, 60 runs, warm cache, normal
user. Each value is one complete pass over all processes.

| Method | Median | p95 |
|---|---|---|
| Hand-written: `stat` and owner | 4.2 ms | 8.2 ms |
| **`procfs`: `stat` and owner** | **4.8 ms** | **5.1 ms** |
| `sysinfo`: CPU, memory, user, without threads | 10.1 ms | 10.7 ms |
| `sysinfo`: default refresh, including threads | 38.8 ms | 51.7 ms |
| Hand-written: with `io` | 5.1 ms | 5.7 ms |
| `procfs`: with `io` | 6.3 ms | 7.3 ms |
| `sysinfo`: with disk usage | 11.6 ms | 25.4 ms |

**Decision: `procfs`.**

- About twice as fast as `sysinfo`, and close to hand-written code.
- `all_processes_with_root` and `from_read` accept any path or reader, so fixtures work.
  `sysinfo` has `/proc` and `/sys` built in.
- It covers PSI, `io`, cgroups, start time, `mountinfo` and disk statistics.
- `sysinfo` has fewer dependencies (3 crates), but hides details we need and works out
  rates itself.

Weak point: the last release is 16 months old. The formats are stable, and a single parser
can be replaced by our own if needed.

Later finding (phase 3): the process collector reads `/proc/<pid>/stat` itself and uses
`procfs` only as the parser. Opening every process directory as `procfs` does cost about
half as much again. `procfs` also returns mount points undecoded (`\040` for a space), so
we decode them.

## Other rejected candidates

| Candidate | Reason |
|---|---|
| `nix` 0.32.0 | Good, but `rustix` is in the tree anyway and has `pidfd_send_signal` |
| `lm-sensors` 0.7.0 | Needs the C library `libsensors`; hwmon in sysfs has the same values |
| `amdgpu-sysfs` 0.22.0 | LGPL-3.0-or-later, which is awkward for a static binary. We need about five sysfs files. |
| `libamdgpu_top` 0.11.5 | Needs `libdrm`; no target system has an AMD GPU |
| `starship-battery` 0.12.0 | 14 direct dependencies for a few files in `/sys/class/power_supply`, and no root path for tests |
| `perf-event2` 0.7.4 | Last release May 2024; we need one syscall and a few reads |
| `color-eyre` 0.6.5 | 15 crates. Ratatui already installs a panic hook, and a user needs a clear message rather than a colored backtrace. |
| `tracing-appender` | A log file with little traffic does not need its own thread |
| `regex` 1.13.2 | Faster, but much larger; the filter runs over a few hundred short strings |
| `crossbeam-channel` | `std::sync::mpsc::sync_channel` is enough |
| `tiny_http` 0.12.0 | Last release 2022. One read-only endpoint on `127.0.0.1` can use `std::net`. |
| `users`, `uzers` | User names come from `/etc/passwd`; unknown users show their number |
| Tokio or another runtime | No need: few threads, no network load |

## Intel GPU

Checked on the HD 620:

- Without privileges, both `i915` and `power` refuse `perf_event_open` with `EACCES`
  (`perf_event_paranoid` is 2). So `cap_perfmon` is needed for both.
- The event files differ: `i915` has `config=0x0`, `power` has `event=0x02`. The parser
  must handle both and should follow the `format` directory.
- `fdinfo` works without privileges for our own processes: engine times (`render`,
  `copy`, `video`, `video-enhance`) and memory per client.
- One process can hold the same client several times. Add up only distinct
  `drm-client-id` values.
- Cost: 15 ms when only links to `/dev/dri` are opened, 46 ms when every file is read.
  Therefore: a full search every 10 s, and in between only processes known to use the GPU.

Not tested: the PMU with `cap_perfmon`. That needs `setcap` on the finished binary.

## Licenses and advisories

- The licenses are permissive: mostly MIT and Apache-2.0, a few Zlib, Unicode and BSL-1.0
  options. No crate is GPL-only or LGPL-only. The lock file also lists `terminfo` (WTFPL)
  through an optional Ratatui backend; we do not build it.
- No entry in the OSV database for the 232 packages of the test lock file (this includes
  packages for other platforms).
- `cargo deny check` passes with all features (phase 3). `libloading`, used by
  `nvml-wrapper`, brings the ISC license.
- Test project with this set, `color-eyre` and `nvml-wrapper` declared, NVIDIA off:
  119 crates in the tree. Clean release build with thin LTO: under two minutes on the
  laptop. A binary size is only meaningful once there is a real program.
