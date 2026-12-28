#!/bin/sh
# Shows systemd services that have failed. For rattop, see docs/plugins.md:
#
#   [[plugins]]
#   name = "services"
#   command = ["/path/to/failed-units.sh"]
#   interval = 30
#
# With "--user" as an argument, it shows those of the user.

units=$(systemctl "$@" list-units --state=failed --plain --no-legend) || exit 1

# In JSON, a backslash and a quotation mark need a backslash in front of them.
rows=$(printf '%s\n' "$units" | awk 'NF {
    gsub(/\\/, "\\\\", $1)
    gsub(/"/, "\\\"", $1)
    printf "%s{\"label\": \"%s\", \"state\": \"bad\"}", separator, $1
    separator = ", "
}')
if [ -z "$rows" ]; then
    rows='{"label": "failed", "value": 0, "state": "ok"}'
fi
printf '{"version": 1, "title": "Failed services", "rows": [%s]}\n' "$rows"
