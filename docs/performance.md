# Performance

Measured on the ThinkPad L570 on 2026-12-27 after phase 3. Release build, 1 s interval,
about 465 processes, normal user, desktop in use. CPU time of all threads, taken from
`schedstat` after 12 s of warm-up. Single runs of 30 s (rsTOP) and 20 s (btop 1.4.8 with
`-u 1000`), so small differences mean nothing.

| Terminal | Program | CPU (one core) | RSS | Output |
|---|---|---|---|---|
| 200x50 | rsTOP | 1.5 % | 6.5 MiB | 8 KiB/s |
| 200x50 | btop | 0.8 % | 8.9 MiB | 29 KiB/s |
| 400x100 | rsTOP | 1.8 % | 9.4 MiB | 30 KiB/s |
| 400x100 | btop | 0.9 % | 9.3 MiB | 82 KiB/s |

The RSS of btop comes from a run with its default interval of 2 s.

- 1.5 % of one core is 0.4 % of the whole CPU. The goal is under 1 %.
- RSS with full graph history (1000 samples, 400x100, 0.1 s interval): 12.5 MiB. This is
  not yet the 10 minute rewind with process lists.
- rsTOP by thread at 200x50: processes 0.72 %, GPU 0.56 %, drawing 0.13 %, others 0.13 %.
- The comparison is not exact: the installed btop has `cap_perfmon` and reads the GPU
  through the PMU, while rsTOP goes through `fdinfo` of all own processes.

## After phase 4

Same day and method, 20 s, about 420 processes, without `cap_perfmon`: 1.4 % at 200x50 and
1.8 % at 400x100, RSS 6.9 and 9.6 MiB. The new features cost nothing measurable while they
are not in use. With `cap_perfmon`, phase 3 needed 1.0 % at 200x50.

Ideas for phase 6: keep `stat` files open between rounds, and search for GPU clients less
often.
