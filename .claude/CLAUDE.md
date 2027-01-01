# rattop

Fast, clearly structured system monitor for the Linux terminal, built with Rust and
Ratatui. Inspired by btop, but an independent project and not a port.
Crate and binary: `rattop`, called rsTOP or `rstop` until 2026-12-28. The
older `../rstop` is a read-only reference; never edit it.

## Sources of truth
- `docs/spec.md`: the full brief, translated from German. It wins over this summary.
- `.claude/skills/ratatui/`: Ratatui 0.30.2 reference. Load it before any TUI work.
- `docs/ratatui-coverage.md`: which parts of the Ratatui docs have been read.
- `docs/btop-analysis.md` (phase 1), `docs/crates.md` (phase 2).
- Upstream clones for research: `~/.cache/rstop-research/`.

## Workflow
- Work through phases 0 to 6 in order. At the end of each phase (in phase 5 after 5a
  and 5b), summarize what is done and open, then stop and wait for the user's OK.
- Phase 7 was added by the user on 2026-12-28: TCP retransmissions, container names and
  plugins (`docs/plugins.md`). It replaces the exclusion of plugins in the spec.
- No application code before the user's OK to phase 2.
- Chat in German. Code, comments, README, program output, skill files, `docs/` and
  commit messages in English.
- Small, focused commits (Conventional Commits). Never push.
- Claude commits locally without a signature (`git commit --no-gpg-sign`), because the
  Nitrokey PIN prompt clashes with the Claude Code terminal. Leave the Git config alone.
  This replaces the signing rule in `docs/spec.md` (decided 2026-12-27).
- Never run `sudo`, `setcap` or package installs; give the user the command.
- Never guess APIs. If the skill does not cover it, read the source of the version used.

## Status (2027-01-02)
- 0.1.2 is released on GitHub and crates.io: logo, icons, `install.sh` with a start menu
  entry. The menu entry is tested on the laptop (KDE). No open work from that release.
- The Arch package of 0.1.2 is built and checked with a full `makepkg` run, not installed.

## Graphics and installer
- Edit only `assets/src/`, then run `uv run assets/render.py` (needs `resvg`). Never edit
  `assets/icons/` or `assets/logo/` by hand.
- `install.sh` must work in a clone and in the release archive. A new file that it needs
  also goes into the archive in `.github/workflows/ci.yml`, and usually into the PKGBUILD.
- Replacing the program drops `cap_perfmon`; `setcap` is needed again after every update.

## Releases
1. Claude: version in `Cargo.toml` and `Cargo.lock`, title `## x.y.z (date)` in
   `CHANGELOG.md` (the CI takes the release notes from there), all checks, commit.
2. User: sign the commits, push, wait for a green CI.
3. User: `git tag -s vx.y.z -m "rattop x.y.z"` and push the tag. The CI then publishes the
   GitHub release and the crate. A version on crates.io can never be replaced.

## Targets
Linux only: ThinkPad L570 on CachyOS (Intel HD 620, `i915`, battery, up to about 400
columns), Debian 13 VPS over SSH (often no sensors, GPU or battery), Proxmox VE host
with VMs and LXC containers.

## Architecture rules
- Collection, state and rendering are strictly separate: `collect/`, `app/`, `ui/`,
  with plain data in `model/`. `app/` does no I/O and no rendering.
- Collectors run off the UI thread and send snapshots over a bounded channel. A hung
  source must never block the UI.
- Panels always draw from a snapshot passed to them, never from live data (rewind).
- Every collector takes its root path (`/proc`, `/sys`) so tests can use fixtures.
- Compute rates from the time that really elapsed. Handle counter wraps, suspend and
  vanished devices.
- Identify processes by PID and start time, and check both before sending a signal.
- Missing data source: hide the panel or show `n/a`. Never crash, never invent a 0.
- No `unwrap()` or `expect()` outside tests. Encapsulate `unsafe` and add `// SAFETY:`.
- No async without a documented reason.
- Use crossterm only through Ratatui, so one version is in the tree.
- Logs go to a file, never to the TUI.

## UI rules
- One shared function maps percent to color: 0 green, 50 yellow, 75 orange, 90+ red.
- Color is never the only information; the number is always next to it.
- Support truecolor, 256 colors, 16 colors and `NO_COLOR`.
- Signals and priority changes need confirmation showing name and PID, and are blocked
  while rewinding.
- Restore the terminal on exit, error, panic, SIGTERM and Ctrl-Z/`fg`.

## Privacy and licenses
- Fixtures contain no hostnames, IPs, serial numbers or user names.
- Never export command lines (they can contain passwords).
- btop is Apache-2.0: reuse concepts, do not translate code line by line. Anything
  copied (such as themes) keeps its license and source.

## Checks
```bash
cargo fmt --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test
cargo deny check
```
