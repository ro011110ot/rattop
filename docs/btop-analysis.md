# btop analysis (phase 1)

What btop does on Linux, how it does it, and what rattop should do differently.

- Source: <https://github.com/aristocratos/btop>, commit
  `d6bc536030fb0485a0cc944f47a18ee61c258aa3` (2026-12-16, `v1.4.8-26-gd6bc536`)
- License: Apache-2.0. `src/linux/intel_gpu_top/` comes from igt-gpu-tools (MIT-style).
- This document describes concepts in our own words. No code was copied.
- Paths are relative to btop's `src/`. `collect` means `linux/btop_collect.cpp`.
- Claims marked **[tested]** were reproduced with btop 1.4.8 in a pseudo-terminal or
  checked on the CachyOS laptop. Everything else comes from reading the source.

## 1. Metrics, sources, calculation, privileges

"None" means that a normal user can read the source with default kernel settings.

### CPU

| Metric | Source | Calculation in btop | Privileges |
|---|---|---|---|
| Total and per-core usage | `/proc/stat` | `100 * (Δtotal - Δidle) / Δtotal`. Total is the first 8 fields, because `guest` and `guest_nice` are already part of `user` and `nice`. Idle is `idle + iowait`. | None |
| Usage per state (user, system, iowait, steal, ...) | `/proc/stat`, first line | `100 * Δfield / Δtotal` | None |
| Clock | `/sys/devices/system/cpu/cpufreq/policy<N>/scaling_cur_freq` (kHz), fallback `cpu MHz` in `/proc/cpuinfo` | Mode `first`, `average`, `highest`, `lowest` or `range` | None |
| Load average | `getloadavg()` | As is | None |
| CPU name | `/proc/cpuinfo`, `model name` | Shortened by vendor-specific rules | None |
| Package temperature | hwmon `temp*_input`; label starts with `Package id`, `Tdie` or `SoC Temperature` | `value / 1000`. Fallback: thermal zones, then a sensor named `cpu` or `k10temp`, then any sensor | None |
| Core temperature | hwmon labels starting with `Core` or `Tccd` | Core ids from `/proc/cpuinfo` are spread evenly over the sensors; can be overridden with `cpu_core_map` | None |
| Critical temperature | hwmon `temp*_crit`, else 95 °C; thermal zones use the critical trip point | Upper end of the temperature scale | None |
| Package power | `/sys/class/powercap/intel-rapl:0/energy_uj` | `ΔµJ / Δµs` = W, monotonic clock | File is `0400 root` **[tested]**: needs root or `cap_dac_read_search` |
| Usable CPUs in a container | `/sys/fs/cgroup/cpuset.cpus.effective` | Other cores are greyed out | None |
| Container engine | `/run/.containerenv`, `/.dockerenv`, `/run/systemd/container` | Name in the CPU title | None |
| Uptime | `/proc/uptime` | As is | None |

### Memory and swap

| Metric | Source | Calculation in btop | Privileges |
|---|---|---|---|
| Total | `/proc/meminfo` `MemTotal` | KiB to bytes | None |
| Available | `MemAvailable` | Fallback: `MemFree + Cached` | None |
| Used | derived | `MemTotal - MemAvailable`; uses `MemFree` if available is larger than total | None |
| Cached, free | `Cached`, `MemFree` | Share of `MemTotal`. The four values overlap and do not add up to 100 %. | None |
| ZFS ARC | `/proc/spl/kstat/zfs/arcstats` (`size`, `c_min`) | ARC size is added to cached, `size - c_min` to available | None |
| Swap | `SwapTotal`, `SwapFree` | `used = total - free` | None |

### Disks

| Metric | Source | Calculation in btop | Privileges |
|---|---|---|---|
| Mount list | `/etc/mtab`, else `/proc/self/mounts`; filtered by `/etc/fstab` (default) or `/proc/filesystems` | Octal escapes in mount points are decoded | None |
| Size, used, free | `statvfs()` in one async task per mount | `free = f_bavail` (or `f_bfree`), `used = total - free` | Search permission on the path |
| Read and write | `/sys/block/<dev>/[<part>/]stat`, sectors | `Δsectors * 512` **per interval, not per second** (see 4.1) | None |
| Busy time | same file, `io_ticks` | `Δms / Δuptime`, clamped to 0..100 % | None |
| ZFS I/O | `/proc/spl/kstat/zfs/<pool>/objset-*` | Sums read and written bytes. Activity is a raw time difference, neither scaled nor clamped. | None |

### Network

| Metric | Source | Calculation in btop | Privileges |
|---|---|---|---|
| Interfaces, addresses, state | `getifaddrs()`, `IFF_RUNNING` | First IPv4 and first IPv6 address, else the MAC address | None |
| Down and up | `/sys/class/net/<if>/statistics/{rx,tx}_bytes` | `Δbytes / Δt`, with `Δt` from the **wall clock** | None |
| Total, top | derived | Counter resets are added up; the `z` key sets an offset | None |
| Graph scale | derived | After 5 samples above the maximum or below a tenth of it, rescales from the average of the last 5 samples; at least 10 KiB/s | None |

### Processes

| Metric | Source | Calculation in btop | Privileges |
|---|---|---|---|
| Name, command line, user | `comm`, `cmdline` (first 1000 bytes), `Uid` in `status`, `/etc/passwd`, `getpwuid()` | Read **once**, when the PID is first seen | None (`hidepid` hides other users) |
| State, parent, nice, threads, start time | `/proc/<pid>/stat` | Spaces in `comm` are counted to find the fields | None |
| CPU | `utime + stime` in `stat` | `Δt / Δtotal CPU time`, times the core count in per-core mode | None |
| CPU "lazy" | same | CPU time since start / lifetime. Processes with high current usage are moved up. | None |
| Memory | `rss` in `stat`, fallback `statm` | Pages * page size | None |
| Exact memory (details, optional) | `/proc/<pid>/smaps` | Sum of `Rss` | Own processes; otherwise ptrace access |
| I/O (details only) | `/proc/<pid>/io` | Totals since start, no rate | Own processes; otherwise ptrace access. `/proc/1/io` is denied to a user **[tested]**. |
| Send signal, renice | `kill()`, `setpriority()` | | Own processes; a lower nice value needs `cap_sys_nice` |

### Battery

| Metric | Source | Calculation in btop | Privileges |
|---|---|---|---|
| Charge | `/sys/class/power_supply/*/capacity` | Fallback: `energy_now / energy_full`, then `charge_now / charge_full` | None |
| Status | `status` | Fallback: `online` | None |
| Power | `power_now`, else `current_now * voltage_now` | µW to W | None |
| Time left or to full | derived | `energy / power` or `charge / current`; when discharging, fallback `time_to_empty` | None |

### GPU

| Vendor | Source | Values | Privileges |
|---|---|---|---|
| Intel, `i915` only | i915 PMU through `perf_event_open`: `<engine>-busy`, `actual-frequency` | Usage is the busiest engine; clock is the average over the interval | `cap_perfmon` or root when `perf_event_paranoid` is above 0 (laptop: 2 **[tested]**) |
| Intel power | perf PMU `power`, event `energy-gpu` | `Δcounter * scale / Δt` | as above |
| NVIDIA | `libnvidia-ml.so`, loaded at runtime | Usage, clocks, power, P-state, temperature, VRAM, PCIe, encoder, decoder | None |
| AMD | `librocm_smi64.so`, loaded at runtime | Usage, clocks, power, temperature, VRAM, PCIe | None |
| AMD fallback | `/sys/class/drm/card*/device`: `gpu_busy_percent`, `mem_info_vram_*`, hwmon | Usage, clock, power, temperature, VRAM | None |

btop has no value per GPU engine and none per process. The per-engine counters are read,
but only the maximum is shown.

### Capabilities

`make setcap` grants `cap_perfmon` and `cap_dac_read_search`. The CachyOS package ships
with both set **[tested]**. `cap_dac_read_search` lets the program read every file on the
system, which is a lot for one RAPL counter. `cap_perfmon` alone covers the i915 PMU, and
the `power` PMU also offers `energy-pkg`. rattop should therefore get CPU watts through
perf and need only one capability. To be proven in phase 4.

## 2. Architecture, threads and drawing

### Threads

1. **Main thread**: signals, keyboard, menus, timing, resizing. It waits in `pselect()`
   for at most 1 s; signal handlers wake it with `SIGUSR1`.
2. **Runner thread**: woken by a semaphore. It works through GPU, CPU, memory, network and
   processes in turn, collecting and then drawing each one. The result is one large
   string of escape codes, written once at the end.
3. **Short-lived tasks**: one `std::async` per mount for `statvfs()`, and two threads per
   NVIDIA card for PCIe throughput, because each call takes 20 ms or more.

Collection and drawing share global state. The main thread waits for the runner before it
changes anything that the runner reads. Config changes made during a run go to temporary
maps and are merged later.

If the runner does not answer for 30 s, btop exits with an error. A hung `statvfs()` only
keeps the old values of that mount, which is a good pattern. Any other blocked read stops
the whole display.

### Data model

- Histories are `deque<long long>` in hash maps with string keys, trimmed to about twice
  the panel width. A wider terminal therefore starts with an incomplete graph.
- A key such as "change sorting" reruns the panel with `no_update`: it uses the last data
  and only sorts and draws again.
- The process list is updated in place and searched linearly for each PID.

### Drawing

- No cell buffer and no diff. Each panel has a static part (borders, titles, buttons),
  drawn only when `redraw` is set, and a dynamic part that is written on every update.
- Graphs keep two prepared versions, shifted by half a cell. Each update cuts one
  character off the left and adds one on the right.
- A braille cell shows two samples with 5 levels each (0 to 4), using a 25-entry table.
  There are also `block` and `tty` symbol sets.
- Meters cache their output for all 101 percent values. Gradients are 101 prepared colors.
- Output is wrapped in synchronized updates (`CSI ? 2026 h/l`).
- Menus are drawn over the interface, whose colors are removed.

Ratatui already covers the diff and the static/dynamic split. What we keep: precomputed
gradients, two samples per braille cell, synchronized output, and sorting without new
data.

### Layout

| Panel | Share of terminal | Minimum size |
|---|---|---|
| CPU | 100 % x 32 % | 60x8 |
| Memory and disks | 45 % x 40 % | 36x10 |
| Network | 45 % x 28 % | 36x6 |
| Processes | 55 % x 68 % | 44x16 |
| GPU | full width | 41x8 |

The four standard panels need at least 80x24. Below the minimum, btop shows a warning
instead of a smaller layout. The proportions are fixed, so a 400-column terminal only gets
wider graphs.

### Baseline **[tested]**

btop 1.4.8 on the ThinkPad, 1 s interval, about 340 processes, default panels, 20 s
measurement:

| Terminal | CPU (one core) | RSS | Output |
|---|---|---|---|
| 200x50 | 0.6 % | 8 MiB | 28 KiB/s |
| 400x100 | 0.6 % | 9 MiB | 80 KiB/s |

This was a single short run, enough for orientation. Phase 6 needs longer runs under
identical conditions. RAM use of 8 to 9 MiB will be hard to match with 10 minutes of
history.

## 3. Features and keys

### Features

- **CPU**: two freely selectable graphs (state or GPU value), cores with mini graph and
  temperature, clock, watts, load, uptime, battery, clock with custom format
- **Memory**: used, available, cached, free as graph or meter; swap as a value or a disk
- **Disks**: usage, I/O, busy time, I/O mode with large graphs, filter, custom order,
  ZFS pools
- **Network**: one interface at a time, automatic or fixed scale, synced scales, top and
  total values
- **GPU**: up to 6 panels, or a short form inside the CPU panel
- **Processes**: 8 sort orders, tree with collapse, filter (text or `!regex`), details,
  follow, pause, signals, renice, mini graph per process, hide kernel threads, sum up
  children
- **Interface**: 49 themes plus `Default` and `TTY`, 9 presets, options menu with
  descriptions, mouse with scrollbar, vim keys, config reload while running

Sort orders: `pid`, `name`, `command`, `threads`, `user`, `memory`, `cpu direct`,
`cpu lazy`.

### Keys

| Key | Action |
|---|---|
| `Esc`, `m` | Main menu |
| `F1`, `?`, `h` | Help |
| `F2`, `o` | Options |
| `q`, `Ctrl-C` | Quit |
| `Ctrl-Z` | Suspend to the shell |
| `Ctrl-R` | Reload config (also `SIGUSR2`) |
| `1` `2` `3` `4` | Toggle CPU, memory, network, processes |
| `5` to `9`, `0` | Toggle GPU 0 to 5 |
| `p`, `P` | Next, previous preset |
| `+` / `=`, `-` | Interval ±100 ms; ±1 s when held. In the tree with a selection: expand, collapse. |
| `d`, `i` | Toggle disks, toggle I/O mode |
| `b`, `n` | Previous, next interface |
| `a`, `y`, `z` | Auto scale, synced scale, reset totals |
| `Up`, `Down`, `PgUp`, `PgDn`, `Home`, `End` | Move in the process list |
| `Left`, `Right` | Previous, next sort order |
| `Enter` | Open or close process details |
| `f`, `/` | Edit filter; `Enter` or `Down` accepts, `Esc` cancels |
| `Delete` | Clear filter |
| `e`, `E` | Toggle tree; collapse or expand everything |
| `Space`, `C` | Toggle selected node; toggle its children |
| `r`, `c`, `%` | Reverse order, per-core usage, memory in bytes or percent |
| `F`, `u` | Follow process, pause list |
| `t`, `k` | SIGTERM, SIGKILL (with confirmation) |
| `s` | Choose a signal; `Enter` sends it without another question |
| `N` | Set nice value |
| Mouse | Click buttons and rows, click a selected row for details, wheel, drag scrollbar |

With `vim_keys`, `h j k l g G` navigate. Help moves to `H` and kill to `K`.

### Command line

`-c/--config`, `-d/--debug`, `-f/--filter`, `--force-utf`, `-l/--low-color`,
`-p/--preset`, `-t/--tty`, `--no-tty`, `--themes-dir`, `-u/--update`,
`--default-config`, `-h/--help`, `-V/--version`

### Options

| Group | Options |
|---|---|
| General | `color_theme` `theme_background` `truecolor` `force_tty` `vim_keys` `disable_mouse` `disable_presets` `presets` `shown_boxes` `update_ms` (default 2000, minimum 100) `rounded_corners` `terminal_sync` `graph_symbol` `clock_format` `base_10_sizes` `background_update` `show_battery` `selected_battery` `show_battery_watts` `log_level` `save_config_on_exit` |
| CPU | `cpu_bottom` `graph_symbol_cpu` `cpu_graph_upper` `cpu_graph_lower` `cpu_invert_lower` `cpu_single_graph` `show_gpu_info` `check_temp` `cpu_sensor` `show_coretemp` `cpu_core_map` `temp_scale` `show_cpu_freq` `freq_mode` `custom_cpu_name` `show_uptime` `show_cpu_watts` |
| GPU | `nvml_measure_pcie_speeds` `rsmi_measure_pcie_speeds` `graph_symbol_gpu` `gpu_mirror_graph` `shown_gpus` `custom_gpu_name0` to `5` |
| Memory, disks | `mem_below_net` `graph_symbol_mem` `mem_graphs` `show_disks` `show_io_stat` `io_mode` `io_graph_combined` `io_graph_speeds` `show_swap` `swap_disk` `only_physical` `use_fstab` `zfs_hide_datasets` `disk_free_priv` `disks_filter` `disks_order` `zfs_arc_cached` |
| Network | `graph_symbol_net` `swap_upload_download` `net_download` `net_upload` `net_auto` `net_sync` `net_iface` `base_10_bitrate` |
| Processes | `proc_left` `graph_symbol_proc` `proc_sorting` `proc_reversed` `proc_tree` `proc_aggregate` `proc_tree_auto_collapse` `proc_colors` `proc_gradient` `proc_per_core` `proc_mem_bytes` `keep_dead_proc_usage` `proc_cpu_graphs` `proc_filter_kernel` `proc_follow_detailed` `proc_info_smaps` (file only) |

### Theme format

Needed for the parser in phase 4:

- One assignment per line: `theme[name]="value"`. Lines starting with `#` are comments.
- Values: `#RRGGBB`, `#GG` (grey) or `R G B` in decimal. Quotes are optional.
- Single colors: `main_bg` `main_fg` `title` `hi_fg` `selected_bg` `selected_fg`
  `inactive_fg` `graph_text` `meter_bg` `proc_misc` `cpu_box` `mem_box` `net_box`
  `proc_box` `div_line` `proc_pause_bg` `proc_follow_bg` `proc_banner_bg`
  `proc_banner_fg` `followed_bg` `followed_fg`
- Gradients with `_start`, `_mid`, `_end`: `temp` `cpu` `free` `cached` `available`
  `used` `download` `upload` `process`
- An empty `_mid` gives a two-color gradient, an empty `_end` a single color, and an empty
  `main_bg` the terminal background.
- Missing names use the default theme. Exceptions: `meter_bg` and `graph_text` follow
  `inactive_fg`, `process_*` follows `cpu_*`. Unknown names are ignored.

The theme files have no license header of their own. Many name an author in a comment,
and the repository is Apache-2.0. If rattop ships any of them, it must keep these comments
and include the license and the source.

**Open design question:** btop themes have three-color gradients per metric. Our spec has
one shared function with four stops (0, 50, 75, 90). Suggestion for phase 4: the theme
supplies start, middle and end colors, and the thresholds still come from our function.

## 4. What rattop can do better

### 4.1 Weaknesses in the code

| # | Finding | Consequence | rattop |
|---|---|---|---|
| 1 | Collection runs in one thread, one source after the other | One blocked source freezes everything; exit after 30 s | Collectors off the UI thread, bounded channel |
| 2 | Disk read and write are bytes per interval | At the default 2 s interval the number is twice the real rate, and the label does not say so | Divide by the time that really passed |
| 3 | Network rates use the wall clock | A clock change distorts the rate | Monotonic clock everywhere |
| 4 | RAPL counter wrap is not handled | One wrong sample, drawn as 0 W. The counter wraps at 262 kJ on the laptop **[tested]**, about 5 h at 15 W. | Use `max_energy_range_uj`, or perf |
| 5 | Only `intel-rapl:0` is read | Other CPU packages are missing | Read every zone named `package-*`. On the laptop `intel-rapl:1` is `psys`, not a second CPU **[tested]**. |
| 6 | Processes are identified by PID only | With a reused PID, old name and user can stay; a signal can hit the wrong process while a dialog is open | PID plus start time, checked before each signal |
| 7 | Name and command line are read once | After `exec()` the old name stays | Refresh when `comm` changes |
| 8 | SIGTERM and SIGHUP are not handled | Terminal stays in the alternate screen with a hidden cursor **[tested]** | Restore on SIGTERM and SIGHUP |
| 9 | Signal handlers do real work (locks, output) | Risk of deadlocks; several changelog entries are about this | Handlers only set a flag or write to a pipe |
| 10 | Failed renice shows nothing; the dialog starts at 0, not at the current value | The user believes it worked | Show the error and the current value |
| 11 | Without `cap_perfmon` the Intel GPU disappears; the reason is only in the log | Looks as if there were no GPU | sysfs clock plus `fdinfo`, with a hint about `setcap` |
| 12 | A mount whose `statvfs()` fails once is ignored until restart | Mounts that come back stay missing | Retry with growing delay |
| 13 | `use_fstab` is on by default | Mounts not in `fstab`, such as ZFS on Proxmox or USB drives, are missing | Decide by file system type and device |
| 14 | Missing values often become 0 | A failed read looks like a real 0 | `Option` in the model, `n/a` in the interface |
| 15 | No detection of `NO_COLOR` or `COLORTERM` | Wrong colors on simple terminals | Detection plus a `--color` option |
| 16 | Btrfs subvolumes are listed one by one | The laptop has 6 mounts of one partition **[tested]** | Group by device |

### 4.2 Most wanted features

Open issues by reactions, as of 2026-12-27 (60 of 509 open issues considered, 28
descriptions read, long ones only in part). "Extra" means that it is not in the spec yet.

| Issue | Reactions | Wish | rattop |
|---|---|---|---|
| #495 | 70 | Network usage per process | Not planned, see 4.3 |
| #414 | 41 | Read long command lines | **Extra**, small: scrollable text in the details (phase 4) |
| #104, #507 | 39, 13 | Show and change nice | Phase 5b; the column is an **extra** |
| #673, #520, #686 | 39, 21, 17 | Collapse the tree: all, by level, by name | "All" exists in btop since 1.4.7; tree in phase 3 |
| #1001 | 38 | Fan speed | Phase 4; the laptop has `fan1_input` **[tested]** |
| #190 | 34 | Clock per core | **Extra**, small: the data is read anyway (phase 3) |
| #375 | 33 | Btrfs subvolumes as one entry | **Extra** (phase 3), see finding 16 |
| #409, #364 | 25, 13 | Scrollable disk list | **Extra** (phase 3) |
| #979, #221 | 24, 9 | Group by process name | Phase 5a groups by cgroup; by name is an **extra** |
| #256 | 23 | Docker support | Phase 5a |
| #1407 | 15 | Intel `xe` driver | `fdinfo` may cover part of it; no target system has it |
| #108, #656 | 15, 6 | Disk I/O per device | Phase 3, follows from grouping by device |
| #878 | 15 | CPU time column | **Extra**, small: value is in `stat` |
| #519, #1209 | 15, 9 | Disk I/O per process, sortable | Phase 5a |
| #968 | 13 | GPU usage per process | Phase 5a through `fdinfo` |
| #422 | 13 | PSI | Phase 5a |
| #1038 | 11 | Rebindable keys | **Extra** (phase 4) |
| #350 | 11 | Temperature graph | **Extra**, small: history exists anyway |
| #1633, #785 | 10, 9 | zram and zswap | **Extra**: the laptop uses zram |
| #789 | 10 | Several interfaces at once | Phase 3 |
| #1397 | 9 | History before the program starts | Not planned: rewind is in memory only |
| #311 | 9 | P and E cores | No target system has them |
| #1236 | 7 | Save the layout as a preset | **Extra** (phase 4) |
| #408 | 7 | Wildcards in the disk filter | **Extra**, small |
| #192 | 6 | Freeze the display | Phase 4 (pause) |
| #509 | 6 | See what caused a spike | Phase 5a (rewind) |

Bugs worth learning from:

- **#1988**: `f` with only the process panel shows the "No boxes shown!" screen
  **[tested]**. A filter must never lead to an empty frame.
- **#634**: hangs after sleep (reported on macOS). Test suspend on the laptop.
- **#1270**: I/O missing for Btrfs after switching to `/sys/dev/block/MAJOR:MINOR`. Btrfs
  mounts report a virtual device number, so the device path must be used.
- **#291**: arguments about "used" memory. State the formula in the help.
- **#954**: GPU line missing on CPUs with many cores. Hidden content needs a hint.

### 4.3 Suggestions

**Worth adding, little effort:** clock per core, Btrfs grouping, scrollable disks, full
command line, CPU time and nice columns, zram.

**Leave out:** network usage per process. The kernel does not offer it in `/proc`. It
would need packet capture or eBPF, and with that more privileges, more load and a new
class of dependencies.

**Requirements this puts on phase 2:**

1. Every value that can be missing is an `Option`, down to the interface.
2. Rates are calculated in one place, with monotonic time and handling for counter resets.
3. Disks are modelled as device → mounts, not as a list of mounts.
4. A process is identified by `(pid, start time)`.
5. Each collector reports its state: active, not available, or missing privileges.
6. A wide layout needs its own arrangement, not just stretched panels.

## 5. Coverage

| Read | Extent |
|---|---|
| `btop.cpp`, `btop_shared.hpp`, `btop_shared.cpp`, `linux/btop_collect.cpp`, `btop_input.cpp`, `btop_config.cpp`, `btop_theme.cpp`, `btop_cli.cpp` | Complete, except for license headers and includes |
| `intel_gpu_top.c`, `igt_perf.c` | Complete; the DRM headers and PCI ID tables were not read |
| `btop_draw.cpp` | Nearly complete; very long lines were cut |
| `btop_menu.cpp` | Logic of the dialogs; option descriptions only in part |
| `btop_tools.cpp`, `intel_name_lookup_shim.c` | Selected functions |
| Themes | Format from the parser and one file, authors from all 49; colors not compared |
| `CHANGELOG.md` | 1.3.0 to 1.4.8 in full; older versions only the entries for added, fixed and changed |
| `README.md` | Requirements, privileges and news |
| Issues | 60 titles, 28 descriptions (long ones cut); comments not read |

Not tested: AMD and NVIDIA GPUs, ZFS, containers, Proxmox and the VPS.
