#!/usr/bin/env python3
"""Shows or changes what the 18 keys of a Waveshare SK-18 send as a USB keyboard. Linux, standard library only, needs root.

  keymap.py                       show what every key sends
  keymap.py set ROW COL KEYS      e.g. set 1 1 ctrl+shift+win+b    (row 1-3, column 1-6, as you look at the device)
  keymap.py set ROW COL none      the key types nothing
  keymap.py reset                 back to the factory letters and digits

The key controller keeps the keymap in RAM: a change is gone when the SK-18 loses power. See docs/keyboard-guide.md.
"""
import glob
import os
import select
import sys

MODS = {"ctrl": 0x0100, "shift": 0x0200, "alt": 0x0400, "win": 0x0800}
KEYS = {c: 0x04 + i for i, c in enumerate("abcdefghijklmnopqrstuvwxyz")}
KEYS.update({c: 0x1E + i for i, c in enumerate("1234567890")})
KEYS.update({f"f{n}": (0x3A + n - 1 if n <= 12 else 0x68 + n - 13) for n in range(1, 25)})
KEYS.update(
    enter=0x28, esc=0x29, backspace=0x2A, tab=0x2B, space=0x2C, printscreen=0x46, insert=0x49, home=0x4A,
    pageup=0x4B, delete=0x4C, end=0x4D, pagedown=0x4E, right=0x4F, left=0x50, down=0x51, up=0x52,
)
NAMES = {code: name for name, code in KEYS.items()}


def parse(text):
    if text.lower() == "none":
        return 0
    *mods, key = text.lower().split("+")
    if key not in KEYS or any(m not in MODS for m in mods):
        sys.exit(f"cannot read {text!r}; modifiers: {', '.join(MODS)}; keys: {', '.join(KEYS)}; or none")
    return sum(MODS[m] for m in set(mods)) | KEYS[key]


def show(code):
    if code == 0:
        return "none"
    if code >> 12 or (code & 0xFF) not in NAMES:
        return f"{code:#06x}"
    return "+".join([m for m, bit in MODS.items() if code & bit] + [NAMES[code & 0xFF]])


def matrix(row, col):
    """The controller counts the keys with the device held upright: 6 rows by 3 columns."""
    return 6 - col, row - 1


def open_device():
    for node in glob.glob("/sys/class/hidraw/hidraw*"):
        with open(node + "/device/uevent") as f:
            if "00004250:0000426F" not in f.read():
                continue
        with open(node + "/device/report_descriptor", "rb") as f:
            if f.read(3) == b"\x06\x60\xff":  # usage page FF60: the Raw HID interface that VIA uses
                return os.open("/dev/" + os.path.basename(node), os.O_RDWR)
    sys.exit("no SK-18 key controller (USB 4250:426f) found")


def via(fd, *message):
    """Sends one request. The controller now and then leaves one unanswered, mostly just after opening it, so ask again:
    reading, writing and resetting a key twice does no harm."""
    for _ in range(5):
        os.write(fd, bytes([0, *message]).ljust(33, b"\0"))
        while select.select([fd], [], [], 0.25)[0]:
            reply = os.read(fd, 64)
            if len(reply) >= 6 and reply.startswith(bytes(message[:4])):
                return reply
            if reply[:1] == b"\xff":
                sys.exit("the key controller does not support this")
    sys.exit("the key controller does not answer")


def read_key(fd, row, col):
    reply = via(fd, 0x04, 0, *matrix(row, col))
    return reply[4] << 8 | reply[5]


def main(args):
    change = None
    if len(args) == 4 and args[0] == "set":
        if args[1] not in ("1", "2", "3") or args[2] not in ("1", "2", "3", "4", "5", "6"):
            sys.exit("rows are 1 to 3, columns 1 to 6")
        change = int(args[1]), int(args[2]), parse(args[3])
    elif args not in ([], ["reset"]):
        sys.exit(__doc__)
    fd = open_device()
    if change:
        row, col, code = change
        via(fd, 0x05, 0, *matrix(row, col), code >> 8, code & 0xFF)
        if read_key(fd, row, col) != code:
            sys.exit("the key controller did not take the change")
    elif args:
        via(fd, 0x06)
    for row in (1, 2, 3):
        print("".join(f"{show(read_key(fd, row, col)):<18}" for col in range(1, 7)).rstrip())


main(sys.argv[1:])
