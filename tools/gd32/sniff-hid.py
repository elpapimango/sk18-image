#!/usr/bin/env python3
# Read-only capture of the SYK key controller's HID interfaces (hidraw2..5).
# Opens each node O_RDONLY and only reads input reports. Never writes.
# Usage: sudo python3 sniff-syk.py SECONDS
import os
import select
import sys
import time

NODES = ["/dev/hidraw2", "/dev/hidraw3", "/dev/hidraw4", "/dev/hidraw5"]
seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 30.0

fds = {}
for path in NODES:
    try:
        fds[os.open(path, os.O_RDONLY | os.O_NONBLOCK)] = path
    except OSError as e:
        print(f"# cannot open {path}: {e}", flush=True)

print(f"# start {time.strftime('%H:%M:%S')} for {seconds}s, nodes {sorted(fds.values())}", flush=True)
start = time.monotonic()
counts = {p: 0 for p in fds.values()}
while True:
    left = seconds - (time.monotonic() - start)
    if left <= 0:
        break
    ready, _, _ = select.select(list(fds), [], [], min(left, 0.5))
    for fd in ready:
        try:
            data = os.read(fd, 4096)
        except BlockingIOError:
            continue
        except OSError as e:
            print(f"# {fds[fd]} read error: {e}", flush=True)
            continue
        t = time.monotonic() - start
        counts[fds[fd]] += 1
        print(f"{t:9.4f} {fds[fd]} {len(data):3d} {data.hex(' ')}", flush=True)

print(f"# end, reports per node: {counts}", flush=True)
for fd in fds:
    os.close(fd)
