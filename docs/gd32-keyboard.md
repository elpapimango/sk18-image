# The GD32 key controller as a keyboard

Status labels: **Confirmed** (seen on hardware), **Inferred**, **Unknown**. Times are Central unless marked UTC.

## What it is

The SK-18 has a second microcontroller, a GD32 with QMK firmware according to Waveshare, that reads the 18 keys. It is a USB keyboard as far as the host is concerned, and it also reports the same key presses to the T113 over UART1 (see `uart1-key-protocol.md`).

## Path to the host (Confirmed 2026-12-30)

- Inside the SK-18 a USB hub (`05e3:0610`) has two downstream devices: the T113 (`1d6b:0104`, our open firmware) and the controller (`4250:426f`, "SYK syk_keyboards"), on port 2 of that hub.
- On the DietPi the controller is registered as a keyboard input device, `/dev/input/event0` (`by-id/usb-SYK_syk_keyboards-event-kbd`), plus a mouse, a system-control and a consumer-control device.
- A key press arrives as a standard 8-byte HID boot keyboard report on `/dev/hidraw2`, and then as an evdev key event. The key codes are the HID usages in the table in `uart1-key-protocol.md`.

Test result (Confirmed 2026-12-30): the user pressed one key about 14 times with the device in its factory state, and the host received 14 `KEY_L` press/release pairs. Nothing had been configured, so the controller's built-in keymap sends the letters and digits of the table in `uart1-key-protocol.md` with no setup. The key that gave `l` is row 5, column 1 of that table (HID `0x0f`). A quiet 20-second baseline with no presses gave no events.

## Key layout as seen on the device (Confirmed on Windows, 2026-12-30)

Pressed in order, top left to bottom right, on the device held as the screen shows it (3 rows by 6 columns). Each key sends the character shown; the Windows keyboard received all 18.

| row | left to right |
|---|---|
| 1 | k h d a 3 0 |
| 2 | l i e b 4 1 |
| 3 | m j f c 5 2 |

Top left is `k`, bottom right is `2`. These are the 18 characters of the factory keymap (the table in `uart1-key-protocol.md`), but in this view each row is the reverse of the firmware's own numbering, which runs the other way across the panel. The layout is what the user saw, not a read of the firmware's keymap.

## Keymap over Raw HID (Confirmed 2026-12-30)

- The `hidraw`/Raw HID interface answers VIA protocol version **12** (query `0x01`). Windows prepends a report-ID byte, so the reply is `00 01 00 0C`.
- A fresh read of the keymap (`0x04`) returned zeros until a dynamic keymap reset (`0x06`) was sent. After the reset, reads return the factory keymap in the table below.
- Matrix position to physical key: the firmware's row 0, column 0 is the **top-right** key as the device is held on the screen. A single test write (`0x05`, layer 0, row 0, column 0 = `0x2D`) made that key send `-` in Notepad. The reset then restored it.
- So, as the device is held: user (row, column) = firmware (row = 5 - column, column = row). Top left is firmware row 5, column 0 (`k`); bottom right is firmware row 0, column 2 (`2`).
- **Reboot finding (Confirmed 2026-12-30):** after the reset and a power cycle, the keymap reads all zeros again and the keys sent nothing to Notepad. Writing the factory keycodes back (`work/via-restore-factory.ps1`, 18 writes, all read back correctly) restored the keys: `khda30 / lieb41 / mjfc52` again. Whether the restored keymap survives a reboot has not been tested yet.
- Scripts (read-only except where stated): `work/via-version.ps1`, `work/via-read-keymap.ps1`. Write test and reset: `work/via-test-write.ps1`, `work/via-reset.ps1`.

## HID interfaces (Confirmed from the report descriptors)

| node | interface | what it is |
|---|---|---|
| `hidraw2` | 0 | standard boot keyboard, 8-byte input report, 5 LED output bits |
| `hidraw3` | 1 | vendor, usage page `FF60` usage `61`, 32-byte in and out: the usual QMK Raw HID (VIA) interface |
| `hidraw4` | 2 | mouse, system control and consumer keys |
| `hidraw5` | 3 | vendor, usage page `FF31` usage `74`: the usual QMK console |

The `FF60`/`61` interface is what VIA-style tools use to read and change the keymap without reflashing. **Inferred** that this firmware runs VIA; not tested.

## What we know about commands from the host

- **LED output report:** sent as a 2-byte HID output report (report ID 0, then `0x07` all LEDs on, then `0x00`) with the `HIDIOCSOUTPUT` ioctl. The kernel accepted it. The SK-18 shows no visible LEDs that we could see, so the effect is **Unknown**. A one-byte `write()` is refused by the kernel as too short.
- **Vendor interfaces:** no traffic seen from the host to `hidraw3` or `hidraw5` yet.
- **T113 to controller over UART1:** **Unknown**. The stock app on the T113 contains a command set that includes keyboard macro writes (`dynamic_keymap_macro_set_buffer`) and a command envelope with `CMD`/`CMD_ACK` packet types, so the stock design expects commands. A probe with 62 query frames (type bytes `0x01`–`0x3F`, skipping key state `0x16`, in the controller's own frame layout) got **no reply** from the controller. The command framing is probably the stock packet layer, which is not recovered yet.

## Incident: the controller re-enumerated as a bootloader (2026-12-30)

- At 19:31:25 UTC (13:31 Central), during the UART1 probe, the controller left the hub: `4250:426f` disconnected, and `1eaf:0003` "Maple 003 / LeafLabs" (a LeafLabs bootloader ID, **Inferred**) appeared on the same port.
- The cause is **Unknown**. The probe is the only action in that window that reached the controller, so it is a suspect, but nothing here proves it.
- It recovered after the card was swapped and the SK-18 replugged (22:01 UTC, 16:01 Central). The controller then enumerated again as `4250:426f`, and keys worked on the device.
- Until the cause is known: do not repeat the UART1 probe on a controller we care about.

## How to check the keystroke path on a host

1. Plug the SK-18 into the host.
2. Find the keyboard: `grep -A4 -i syk /proc/bus/input/devices`, or `ls -l /dev/input/by-id/ | grep -i syk`.
3. Read its events (read only, needs root): `sudo python3 -I tools/gd32/evdev-key.py 30`, then press keys on the device.
4. Or read the raw HID reports: `sudo python3 -I tools/gd32/sniff-hid.py 30` (reads `hidraw2` to `hidraw5`, never writes).

The `hidraw` numbers change when the device is replugged (on 2026-12-30 `hidraw5` was gone after a power cycle). Check `/sys/class/hidraw/*/device` before relying on a number.

Expected: a `press` and a `release` for each key, in the order pressed.

## Next steps

- Find the keymap for each key and change it with the Raw HID interface (`hidraw3`), if the firmware answers the VIA protocol. Read-only first: the VIA "get protocol version" query.
- Only after that: decide whether the T113 needs to send commands to the controller at all. Standalone key mapping, Home Assistant and OpenDeck need only the key events the T113 already reads over UART1.
