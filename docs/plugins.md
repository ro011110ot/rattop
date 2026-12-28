# Plugins

Your own values in a panel of rattop. `docs/spec.md` excluded a plugin system; the user
asked for one in phase 7, on 2026-12-28.

## Idea

A plugin is a separate program in any language. It prints JSON, and rattop draws a panel
from it. It never draws itself and never gets into our process.

| | Separate program (rattop) | Shared library, like RtopRS |
|---|---|---|
| Crash or endless loop | the panel shows `n/a` | takes the monitor down |
| Language | any, also a shell script | Rust, built with a matching compiler |
| Static musl build | works | cannot load libraries |
| Cost | one more process | none |

There is no plugin manager and no download. A plugin is a file that you put on your disk.

## Config

```toml
[[plugins]]
name = "backup"
command = ["/home/me/bin/backup-status", "--short"]
interval = 60
```

- `name` must be different for every plugin.
- `command` is a list and does not go through a shell. The program must have a full path. It
  starts in the directory `/`.
- With `interval`, in seconds from 1 to 86400, the program runs again and again and prints
  one object. This suits simple scripts.
- Without `interval`, it keeps running and prints one object per line whenever it has news.
  This suits values that change every second.
- Only programs in this file are started. No directory is searched.

## Output

One JSON object, on one line if the program keeps running:

```json
{
  "version": 1,
  "title": "Backup",
  "rows": [
    {"label": "last run", "text": "2 h ago", "state": "ok"},
    {"label": "space", "value": 412.5, "unit": "GB", "percent": 82.5},
    {"label": "queue", "value": 17, "graph": true},
    {"label": "nas", "value": null}
  ]
}
```

| Field | Meaning |
|---|---|
| `version` | always 1; another number is an error, so that the format can change later |
| `title` | optional, else the name from the config |
| `label` | required, identifies the row over time |
| `value` | a number; `null` is shown as `n/a` |
| `unit` | short text behind the value |
| `text` | shown instead of a value |
| `percent` | 0 to 100: draws a meter in the usual colors |
| `state` | `ok`, `warn` or `bad`: colors the row and adds the word, for `NO_COLOR` |
| `graph` | draws the past of `value`, if there is room |

Unknown fields are ignored. A row needs `value`, `text` or `state`.

A program that keeps running has to write every line at once. Many languages collect the
output first: in Python, use `print(text, flush=True)`. rattop reads at most ten times per
second and then takes the newest line.

## Examples

- `plugins/failed-units.sh`: a shell script with an interval, for failed systemd services
- `plugins/latency.py`: a Python program that keeps running, with graphs of ping times

A complete plugin:

```bash
#!/bin/sh
count=$(find /var/spool/mail -type f | wc -l)
echo "{\"version\": 1, \"rows\": [{\"label\": \"mails\", \"value\": $count}]}"
```

## On the screen

- Every plugin has a panel below the other small panels. Key `7` shows or hides them all,
  and `plugins` can be used in presets. If your config has its own `[[presets]]`, add it
  there.
- Plugins come last when there is little space, in the order of the config. `+3 rows` in
  the title means that not all rows fit.
- The values are part of the snapshot. So pausing, rewinding and graphs work as they do
  everywhere else.
- With an interval, old values show their age. A program that keeps running may be silent
  for as long as it wants.
- After an error the panel shows `n/a` and the reason. An exit code other than 0 is an
  error, and the last line of the error output is shown with it.

## Safety

- A plugin runs with the rights of the user who starts rattop. If rattop runs as root, so
  do its plugins. The capability `cap_perfmon` is not passed on.
- It has no terminal, so it cannot ask for a password.
- Every plugin has its own thread, so a slow one delays nobody else.
- With `interval`, a program that needs longer than 10 s or the interval, whichever is
  longer, is ended.
- One that ends although it should keep running is started again after 5 s, then after
  longer and longer breaks up to 5 minutes.
- Limits: 64 KiB per object, 50 rows, 100 characters per text. Control characters are
  removed, so a plugin cannot send escape codes to the terminal.
- Its error output goes to the log: at most 20 lines per run, and only what is different
  from the run before.
- When rattop ends, it ends its plugins and their children, at first with SIGTERM and after
  half a second with SIGKILL. What a script has left in the background ends with the script.
  Only a program that starts its own session with `setsid` can escape.

## Left out for now

- Keys, dialogs and actions in plugins
- Alarms for plugin values; `state` already allows a warning in the panel
- Prometheus. `rattop --serve` does not start plugins. `--once --json` contains the rows,
  under `plugins`, and waits up to 3 s longer than the interval for them.
