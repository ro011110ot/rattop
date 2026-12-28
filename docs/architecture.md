# Architecture

## Modules

```text
src/
├── main.rs          # wiring, main loop, everything with side effects
├── cli.rs  tui.rs  logging.rs  control.rs   # control.rs: signals, priorities
├── notify.rs        # desktop notifications
├── manual.rs        # manual page, from the options and the help window
├── export/          # --once --json, metrics for Prometheus
├── app/
│   ├── mod.rs       # App state, Action, Effect, dialogs, pause, visible panels
│   ├── processes.rs # sort, filter, tree, selection and following by ProcessId
│   ├── recorder.rs  # the last minutes for rewinding
│   ├── alarms.rs    # rules, hysteresis
│   ├── details.rs   # the process in the details window
│   └── options.rs   # settings of the options menu
├── collect/
│   ├── mod.rs       # Collector trait, threads
│   ├── pace.rs      # the interval, which can change while collectors wait
│   ├── rate.rs      # the only place that turns counters into rates
│   ├── perf.rs      # performance events, for i915 and RAPL
│   ├── cpu.rs  memory.rs  disk.rs  mounts.rs  network.rs  tcp.rs  process.rs  details.rs
│   ├── power.rs  sensors.rs  battery.rs  pressure.rs  throttle.rs
│   ├── cgroup.rs    # path -> service, app, container, VM
│   ├── plugin/      # programs of the user: threads, processes, JSON format
│   ├── containers.rs # names of containers, if wanted
│   └── gpu/         # GpuBackend trait; intel.rs, amd.rs, nvidia.rs (feature),
│                    # clients.rs (usage per process through fdinfo)
├── model/           # plain snapshot types, history ring buffer
├── ui/              # layout, one module per panel, windows, graph and meter widgets
├── theme/           # percent -> color, color depth, btop theme files
├── config/          # default.toml (template), reading with line numbers, saving
└── input/           # keys and mouse -> Action
```

Dependencies point one way: `model` knows nobody; `collect`, `app` and `ui` know `model`;
`ui` reads `app`; only `main` knows them all. `app` returns an `Effect` (send a signal,
save the config) instead of doing I/O. `main` hands effects to a small executor.

## Threads

| Thread | Work | Interval |
|---|---|---|
| UI (main) | Receive messages, `update`, draw | on demand |
| Input | `crossterm::event::read` | blocks |
| Signals | SIGTERM, SIGHUP, SIGINT through `signal-hook` | blocks |
| System | CPU, memory, disk counters, network, TCP, PSI, RAPL | set interval |
| Processes | `/proc/<pid>`: `stat`, `io`, `cgroup` | set interval |
| Sensors | hwmon, battery; can be slow on some hardware | set interval, at least 1 s |
| GPU | Active backend, `fdinfo` of all readable processes | set interval |
| Details | One process in the details window; its memory map can block | set interval |
| Containers | Asks Docker and Podman for names; only if enabled | 10 s |
| One per plugin | Starts the program, reads its output | own interval, or blocks |
| Notify | Runs `notify-send`, one at a time | on demand |
| Prometheus | Answers one request at a time, at most 2 s each; only if enabled | blocks |
| Mounts | One short thread per mount for `statvfs`, at most one call in flight | 5 s |

- All threads send to one bounded channel (64 messages). Collectors use `try_send` and
  drop a sample if the UI is behind. Input, signals and plugins use `send`.
- A hung mount blocks only its own worker. The panel shows the last value and its age.
- On exit, collector threads are not joined, because one of them may hang. `main` restores
  the terminal and returns.
- A worker that panics is caught at the thread boundary and reported as failed. The panel
  shows `n/a`. Ratatui's panic hook would restore the terminal in the middle of the
  program, so our hook only does that for the UI thread.
- Updates that arrive within 40 ms are drawn together. A key is answered at once.
- GPU clients: a full search every 10 samples; in between, one `fdinfo` file per client.
- No async: a handful of blocking threads is simpler.

## Data model

```rust
struct Snapshot {
    taken_at: Timestamps,             // monotonic and wall clock
    cpu: Sample<Cpu>,
    memory: Sample<Memory>,
    disks: Sample<Disks>,             // device -> partitions -> mounts
    network: Sample<Network>,
    tcp: Sample<Tcp>,
    sensors: Sample<Sensors>,
    battery: Sample<Battery>,
    gpus: Sample<Gpus>,
    processes: Sample<Processes>,
}

enum Sample<T> {
    Pending,
    Ready { at: Instant, data: Arc<T> },
    Unavailable,
}

struct ProcessId { pid: u32, start_time: u64 }
```

- Every value that can be missing is an `Option`, down to the interface.
- Parts arrive separately. The app combines the newest parts into one `Snapshot`. Thanks
  to `Arc` this copies nothing.
- Panels get `&Snapshot` and the history up to that moment. Live and rewind use the same
  drawing code.
- Names and command lines are `Arc<str>`. The collector keeps them per process, so all
  snapshots share one copy.
- The history is a ring of snapshots without their process lists. Graphs are derived from
  it, so a panel can be drawn for any moment by passing a shorter history.
- `Process::gpu` comes from the GPU collector. The app adds it when a process list arrives,
  so it can be one interval older than the rest.

## Rates

- `delta / elapsed` with the monotonic clock of the actual reads.
- A counter that goes down gives no value for this interval, not 0 and not a huge number.
  Exception: RAPL, whose maximum is known.
- `CLOCK_BOOTTIME` against `CLOCK_MONOTONIC` shows whether the system was suspended. Then
  the first sample only sets a new base, and the graph shows a gap.
- A late sample on a busy system stays valid, because it is divided by the real time.

## TCP

`resent` is `RetransSegs / (OutSegs + RetransSegs)` over the last 10 s, because `OutSegs`
does not contain segments that are sent again. With fewer than 100 segments there is no
value: one lost segment out of ten would look like a broken connection. It covers all
connections of the network namespace, not one interface.

## Settings

- Order: defaults, `config.toml`, command line, changes in the program.
- `App::settings()` is what is in use. `main` compares it with what it used last and then
  changes the interval, theme or color depth.
- The template is the only list of defaults for users. Tests check that it parses to the
  same values as `Config::default()`, and that its commented examples are valid.
- Saving writes only the settings that differ from the file, through `toml_edit`, so
  comments stay. The result is parsed before it replaces the file. Links are kept.
- An unknown theme in the file leads to a message and the default theme, because the same
  file may be used on a server without btop. With `--theme` it is an error.

## Themes

btop has three colors per gradient, for 0, 50 and 100 %. We place them at 0, 50 and 90 %
with a mixed color at 75 %, so that a theme warns as early as our own colors do.
`colors` and `metric_colors` in the config win over the theme. The dimmed text is derived
from the text color, so that its contrast is similar in all themes.

## Pressure

`stall` is the growth of `total` in `/proc/pressure/*` divided by the elapsed time, not
`avg10`: it reacts at once, and the kernel brings `total` up to date with every read.

## Groups

The group of a process comes from its cgroup path alone. The outermost container counts, so
Docker inside of an LXC container belongs to the container. All instances of an app are one
group. Memory is the sum of the resident sizes and counts shared pages several times.

The cgroup of a container only has its ID. With `container_names`, a thread asks the
daemons of Docker and Podman every 10 s (`GET /containers/json` over the Unix socket, with
HTTP/1.0, so that the answer has no chunks). The process collector never waits for it: it
takes the newest list and reads the groups of containers again when that has changed. A
new container can therefore have its ID for up to 10 s. Without the option, no socket is
opened.

## Plugins

`docs/plugins.md` has the format and the promises. How they are kept:

- A program is started with `setsid`, so it has no terminal and leads its own process group.
  Signals go to the group and reach its children too.
- The thread waits with `poll` for the output, the error output and a `pidfd`, which tells
  that the program has ended even if somebody else still holds the pipe.
- A program is only reaped under the lock of `Children`, which also has the list of groups.
  So a signal cannot hit a group whose number was given to somebody else.
- `collect::start` returns a guard. Dropping it ends all plugins. `PR_SET_PDEATHSIG` covers
  the case that rattop is killed. It belongs to the thread that starts the program, which
  therefore lives as long as the program.
- Reports are part of the snapshot, so rewinding and graphs need no extra code. A row is
  found again by its label.

## Rewind

- `Recorder` keeps one snapshot per second for `history_minutes`, on a fixed grid, so that
  a short interval does not make it larger.
- The process list is the union of the top 20 by CPU, memory, disk and GPU. The panel says
  that it is shortened. Group sums of the past are therefore too small.
- Rewinding is a pause with a position. The app replaces its snapshot by the recorded one,
  and `App::past()` gives the graphs the recorded time up to there. Panels do not know the
  difference.
- Signals are refused at three places: opening the dialog, from the details, and when the
  question is answered.
- A process that is not in a shortened list is not treated as ended.

## Pause

The collectors go on. The app keeps the newest data aside, and the panels show the old
snapshot and history. Continuing swaps them, so the graphs have no gap.

## Processes and signals

1. The dialog keeps the `ProcessId`, name and PID.
2. After confirmation: `pidfd_open`, then read the start time and compare it, then
   `pidfd_send_signal`.
3. If the process has ended in between, the kernel answers `ESRCH` (tested). A reused PID
   cannot be hit.

`setpriority` and `ioprio_set` have no `pidfd` variant. A very small gap between check and
call remains there. Both work per thread in Linux, so all threads with the priority of the
main thread are changed. Those that differ were set by the program itself and stay.

rattop refuses to freeze itself, because nobody could restore the terminal.

## Alarms

- `Alarms::update` runs with every system sample and is a pure function of the snapshot and
  its time. Alarms that are on are part of the snapshot, so rewinding shows the right ones.
- An alarm needs the limit to be reached without a break for the whole time. It ends when
  the value has been beyond `clear` for 5 s, or is gone for as long.
- Every file system and every graphics card has its own state.
- On the timeline, `!` marks the beginning. An alarm that is on all the time would hide the
  CPU peaks otherwise.
- `notify-send` instead of `notify-rust`: that crate brings a D-Bus client with an async
  runtime, for one short message.

## Export

- The JSON types are separate from the model. `schema_version` grows when a field
  disappears or changes its meaning, not for new fields.
- `--once` waits until every source has answered, for at most the interval and 3 s.
- Metrics are made from the newest snapshot when somebody asks, so they cost nothing else.
  They stay live while the display is paused or rewound.
- Metrics per group instead of per process: every PID would be a new time series.
- A tiny HTTP server of our own: `GET` only, no keep-alive, 8 KiB per request. On a loopback
  address it refuses foreign host names, so that a website cannot read it through the
  browser of the user (DNS rebinding).
- Missing values are `null` in JSON and left out for Prometheus. Command lines are in
  neither, and tests check that.

## Memory for 10 minutes of rewind

Measured with a throwaway program that allocates realistic structures: 600 snapshots, one
per second, 88 bytes per process, 8 disks, 8 interfaces, 60 groups.

| Case | Memory |
|---|---|
| 4 cores, 80 processes (top 20 of CPU, RAM, I/O and GPU, no overlap) | 7.4 MiB |
| 64 cores, 80 processes | 8.1 MiB |
| 4 cores, 400 processes (complete list) | 23.5 MiB |

Names and command lines are extra; at 200 bytes each, 5000 different processes need about
1 MiB. So the 50 MB goal is realistic with the shortened list. The complete list would use
up about half of it, so we stay with the top 20.

The finished program needs 14.1 MiB with ten recorded minutes, see `docs/performance.md`.

## Expected load

Estimate before phase 3: about 0.7 % of one core, before drawing. Measured results are in
`docs/performance.md`. The goal of
"under 1 % total CPU load" is read as 1 % of all four cores, which is 4 % of one core. btop
needed 0.6 % of one core in our short measurement, so matching btop is the harder goal.

## Extras from phase 1

| Extra | Where | Phase |
|---|---|---|
| Clock per core | `collect/cpu`, CPU panel | 3 |
| Btrfs subvolumes as one entry | `Disks` is device -> mounts | 3 |
| Scrollable disk list | shared scroll state for lists | 3 |
| CPU time and nice columns | `collect/process` | 3 |
| zram | `/sys/block/zram*/mm_stat`, memory panel | 3 |
| Full command line, scrollable | process details | 4 |

## Tests

- Collectors get their root path; tests build small trees in
  a temporary directory (`collect/testing.rs`).
- `collect/robustness.rs` builds a complete laptop from `collect/fixtures/laptop.txt`. Then
  every file goes missing, is empty, cut in half or full of nonsense, one after the other.
  No collector may crash, and no percentage may leave its range.
- `rate.rs` and `app/` do no I/O and get unit tests without a terminal.
- `TestBackend` snapshots for 80x24, 120x40 and 400x60, plus tiny sizes.
- End-to-end tests in a pseudo-terminal: start, quit, signals, terminal restored, options
  saved.

## Pictures for the README

They come from `src/ui/screenshot.rs`, with invented data and the real drawing code. Needs
the font JetBrains Mono and `rsvg-convert`:

```bash
RATTOP_PICTURES=/tmp cargo test --bin rattop pictures -- --ignored
rsvg-convert /tmp/main.svg -o docs/images/main.png
rsvg-convert /tmp/rewind.svg -o docs/images/rewind.png
```
