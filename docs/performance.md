# Performance

Measured on the ThinkPad L570 on 2026-12-27 after phase 3. Release build, 1 s interval,
about 465 processes, normal user, desktop in use. CPU time of all threads, taken from
`schedstat` after 12 s of warm-up. Single runs of 30 s (rattop) and 20 s (btop 1.4.8 with
`-u 1000`), so small differences mean nothing.

| Terminal | Program | CPU (one core) | RSS | Output |
|---|---|---|---|---|
| 200x50 | rattop | 1.5 % | 6.5 MiB | 8 KiB/s |
| 200x50 | btop | 0.8 % | 8.9 MiB | 29 KiB/s |
| 400x100 | rattop | 1.8 % | 9.4 MiB | 30 KiB/s |
| 400x100 | btop | 0.9 % | 9.3 MiB | 82 KiB/s |

The RSS of btop comes from a run with its default interval of 2 s.

- 1.5 % of one core is 0.4 % of the whole CPU. The goal is under 1 %.
- RSS with full graph history (1000 samples, 400x100, 0.1 s interval): 12.5 MiB. This is
  not yet the 10 minute rewind with process lists.
- rattop by thread at 200x50: processes 0.72 %, GPU 0.56 %, drawing 0.13 %, others 0.13 %.
- The comparison is not exact: the installed btop has `cap_perfmon` and reads the GPU
  through the PMU, while rattop goes through `fdinfo` of all own processes.

## After phase 4

Same day and method, 20 s, about 420 processes, without `cap_perfmon`: 1.4 % at 200x50 and
1.8 % at 400x100, RSS 6.9 and 9.6 MiB. The new features cost nothing measurable while they
are not in use. With `cap_perfmon`, phase 3 needed 1.0 % at 200x50.

## After phase 5a

Same day, 20 s at 200x50, about 460 processes, without `cap_perfmon`, single runs while the
memory test below was running too: 1.9 % normally and 1.6 % with groups. The difference
between the two is noise. By thread in the first run: processes 0.97 %, GPU 0.51 %, drawing
0.18 %. The process thread now also reads `io`, and `cgroup` now and then.

Memory over a real run of more than ten minutes at 200x50 and a 1 s interval:

| Recorded | RSS | Anonymous |
|---|---|---|
| start | 5.8 MiB | 1.3 MiB |
| 2 min | 8.8 MiB | 4.1 MiB |
| 6 min | 11.3 MiB | 6.6 MiB |
| 10 min (full) | 14.1 MiB | 9.4 MiB |
| rewound by 3 min | 14.3 MiB | 9.6 MiB |

The goals are 30 MB without and 50 MB with the full history.

## After phase 5b

2026-12-28, 200x50, about 400 processes, without `cap_perfmon`, single runs: 1.6 % of one
core over 20 s with 7.6 MiB RSS. `--serve` without a terminal and without requests needed
1.2 % over 15 s with 5.9 MiB. The memory with a full history was not measured again; a
snapshot has only grown by the list of alarms, the governor and two counters.

## Phase 6: side by side with btop

2026-12-28. Both programs run at the same moment in terminals of the same size, with a 1 s
interval (`btop -u 1000`) and the default settings. 12 s of warm-up, then three rounds of
15 s; the table has the median. "Without rights" uses a copy of the installed btop, because
the original has `cap_perfmon` and `cap_dac_read_search`. About 380 processes, desktop in
use. The earlier tables on this page compared programs with different rights.

| Terminal | Rights | rattop CPU | btop CPU | rattop RSS | btop RSS | rattop output | btop output |
|---|---|---|---|---|---|---|---|
| 200x50 | none | 1.22 % | 0.61 % | 8.2 MiB | 8.5 MiB | 9 KiB/s | 30 KiB/s |
| 200x50 | `cap_perfmon` | 1.36 % | 0.63 % | 7.9 MiB | 8.8 MiB | 9 KiB/s | 29 KiB/s |
| 400x100 | none | 1.42 % | 0.62 % | 10.7 MiB | 8.7 MiB | 19 KiB/s | 82 KiB/s |

CPU is the share of one core; single rounds of rattop differ by up to 0.3 points.

| Goal | Result | |
|---|---|---|
| under 1 % of the whole CPU | 0.3 to 0.4 % (4 threads) | met |
| under 30 MB RSS | 8 to 11 MiB | met |
| under 50 MB with 10 minutes of history | 13.8 MiB after 10 min 40 s, 13.9 MiB rewound | met |
| start in under 200 ms | 5 ms to the first screen, 46 ms to the first values (median of 10) | met |

btop needs about half the CPU time. By thread at 200x50, rattop spends 0.70 % on processes,
0.22 % on the GPU, 0.14 % on drawing and 0.17 % on the rest. It reads more than btop: disk
usage and cgroup of the processes and the GPU time of each one. How much of the difference
comes from that was not measured.

Reading `stat` and `io` with one `read` instead of `read_to_end` lowered the process thread
from 0.78 % to 0.70 % in a run of both versions side by side, which is hardly more than the
noise. Not tried: keeping the `stat` files open between rounds, and searching for GPU
clients less often. Both goals are met with a wide margin without them.
