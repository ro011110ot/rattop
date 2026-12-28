#!/usr/bin/env python3
"""Shows how long a ping to one or more computers takes, with a graph for each.

For rattop, see docs/plugins.md. It keeps running, so it has no interval:

    [[plugins]]
    name = "latency"
    command = ["/path/to/latency.py", "192.0.2.1", "example.org"]

Needs the program ping. Every computer in the list gets one ping per second.
"""

import json
import re
import subprocess
import sys
import threading
import time

TIME = re.compile(r"time[=<]([\d.]+) ms")


class Host:
    """The newest answer of one computer."""

    def __init__(self, name: str) -> None:
        self.name = name
        self.latency: float | None = None
        self.answered = 0.0

    def watch(self) -> None:
        """Start ping again whenever it ends, for example without a network."""
        while True:
            command = ["ping", "-n", "-i", "1", "--", self.name]
            with subprocess.Popen(
                command,
                stdout=subprocess.PIPE,
                stderr=subprocess.DEVNULL,
                env={"PATH": "/usr/bin:/bin:/usr/sbin:/sbin", "LC_ALL": "C"},
                text=True,
            ) as ping:
                for line in ping.stdout or ():
                    if match := TIME.search(line):
                        self.latency = float(match[1])
                        self.answered = time.monotonic()
            time.sleep(5)

    def row(self) -> dict[str, object]:
        """Without an answer for three seconds, the value is unknown."""
        row: dict[str, object] = {"label": self.name, "unit": "ms", "graph": True}
        if time.monotonic() - self.answered < 3 and self.latency is not None:
            return row | {"value": self.latency}
        return row | {"value": None, "state": "bad"}


def main() -> None:
    """Print one line per second."""
    hosts = [Host(name) for name in sys.argv[1:]]
    if not hosts:
        sys.exit("usage: latency.py HOST...")
    for host in hosts:
        threading.Thread(target=host.watch, daemon=True).start()
    while True:
        time.sleep(1)
        rows = [host.row() for host in hosts]
        report = {"version": 1, "title": "Latency", "rows": rows}
        print(json.dumps(report), flush=True)


if __name__ == "__main__":
    main()
