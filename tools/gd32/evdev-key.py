#!/usr/bin/env python3
# Read-only: print the key events the host receives from the SYK keyboard (/dev/input/event0).
# Usage: sudo python3 -I evdev-key.py SECONDS
import select
import struct
import sys
import time

DEV = "/dev/input/event0"
seconds = float(sys.argv[1]) if len(sys.argv) > 1 else 20.0
EV_KEY = 0x01
# struct input_event on 64-bit: timeval (2 x long), u16 type, u16 code, s32 value
FMT = "llHHi"
SIZE = struct.calcsize(FMT)
NAMES = {2: "1", 3: "2", 4: "3", 5: "4", 6: "5", 7: "6", 8: "7", 9: "8", 10: "9", 11: "0",
         16: "q", 17: "w", 18: "e", 19: "r", 20: "t", 21: "y", 22: "u", 23: "i", 24: "o", 25: "p",
         30: "a", 31: "s", 32: "d", 33: "f", 34: "g", 35: "h", 36: "j", 37: "k", 38: "l",
         44: "z", 45: "x", 46: "c", 47: "v", 48: "b", 49: "n", 50: "m", 57: "SPACE", 28: "ENTER",
         29: "LCTRL", 42: "LSHIFT", 56: "LALT", 125: "LMETA", 1: "ESC", 14: "BACKSPACE", 15: "TAB"}

fd = open(DEV, "rb", buffering=0)
print(f"# reading {DEV} for {seconds}s", flush=True)
end = time.monotonic() + seconds
count = 0
while time.monotonic() < end:
    ready, _, _ = select.select([fd], [], [], 0.5)
    if not ready:
        continue
    data = fd.read(SIZE)
    if len(data) < SIZE:
        continue
    _, _, etype, code, value = struct.unpack(FMT, data)
    if etype != EV_KEY:
        continue
    state = {0: "release", 1: "press", 2: "repeat"}.get(value, str(value))
    print(f"key code={code:3d} {NAMES.get(code, '?'):>9} {state}", flush=True)
    count += 1
print(f"# done, {count} key events", flush=True)
