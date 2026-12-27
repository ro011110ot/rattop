# Architecture (phase 2)

## Modules

```text
src/
├── main.rs          # CLI, terminal setup, wiring only
├── app/
│   ├── mod.rs       # App state: latest snapshot, view (live or rewind), focus, dialogs
│   ├── action.rs    # Action enum
│   ├── update.rs    # update(&mut App, Action) -> Option<Effect>
│   └── processes.rs # sort, filter, tree, selection by ProcessId
├── collect/
│   ├── mod.rs       # Collector trait, scheduler, status
│   ├── rate.rs      # the only place that turns counters into rates
│   ├── cpu.rs  mem.rs  disk.rs  mounts.rs  net.rs  sensors.rs  battery.rs  process.rs
│   └── gpu/         # GpuBackend trait; intel.rs, amd.rs, nvidia.rs (feature)
├── model/           # plain snapshot types, history ring buffer, string table
├── ui/              # layout, one module per panel, graph and meter widgets
├── theme/           # percent -> color, color depth; btop theme parser (phase 4)
├── config/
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
| System | CPU, memory, disk counters, network, later PSI | set interval |
| Processes | `/proc/<pid>`, later I/O and `fdinfo` | set interval |
| Sensors | hwmon, battery; can be slow on some hardware | set interval, at least 1 s |
| GPU | Active backend | set interval |
| Mounts | One short thread per mount for `statvfs`, at most one call in flight | 5 s |

- All threads send to one bounded channel (64 messages). Collectors use `try_send` and
  drop a sample if the UI is behind. Input and signals use `send`.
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
    sensors: Sample<Sensors>,
    battery: Sample<Battery>,
    gpus: Sample<Gpus>,
    processes: Sample<Processes>,
}

enum Sample<T> {
    Ready { at: Instant, data: Arc<T> },
    Stale { at: Instant, data: Arc<T> },
    MissingPrivileges(Hint),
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
  it, so a panel can be drawn for any moment by passing a shorter history. Phase 5a adds
  the shortened process lists.

## Rates

- `delta / elapsed` with the monotonic clock of the actual reads.
- A counter that goes down gives no value for this interval, not 0 and not a huge number.
  Exception: RAPL, whose maximum is known.
- `CLOCK_BOOTTIME` against `CLOCK_MONOTONIC` shows whether the system was suspended. Then
  the first sample only sets a new base, and the graph shows a gap.
- A late sample on a busy system stays valid, because it is divided by the real time.

## Processes and signals

1. The dialog keeps the `ProcessId`, name and PID.
2. After confirmation: `pidfd_open`, then read the start time and compare it, then
   `pidfd_send_signal`.
3. If the process has ended in between, the kernel answers `ESRCH` (tested). A reused PID
   cannot be hit.

`setpriority` and `ioprio_set` have no `pidfd` variant. A very small gap between check and
call remains there.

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
- `rate.rs` and `update.rs` are pure functions and get unit tests without a terminal.
- `TestBackend` snapshots for 80x24, 120x40 and 400x60, plus tiny sizes.
- One end-to-end test in a pseudo-terminal: start, quit, SIGTERM, terminal restored.
