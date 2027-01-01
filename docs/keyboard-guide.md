# The SK-18 as a keyboard: a guide

For owners of a Waveshare SK-18 "ScreenKey" who wonder how its keys work and how to change what they send. The measurements and
the firmware analysis behind it are in [gd32-keyboard.md](gd32-keyboard.md) and [uart1-key-protocol.md](uart1-key-protocol.md).
Community notes, not from Waveshare. Tested on one SK-18 running the open firmware of this repository.

## Two devices in one case

| | What it does | USB ID |
|---|---|---|
| **The computer** (Allwinner T113-S3, Linux from the SD card) | draws the pictures, talks to the deck software | `1d6b:0104` |
| **The key controller** (a GD32 microcontroller with QMK-based firmware) | reads the 18 keys and is an ordinary USB keyboard | `4250:426f` |

Both sit behind a USB hub inside the case. For every key press the controller does two things: it types on the computer the SK-18 is
plugged into, and it tells the Linux side over an internal serial line, which is how the deck software learns about it.

- The keyboard needs no driver and no software. It is separate from the software on the SD card, so the stock card should behave the
  same way (we only tested ours).
- It types on **whatever the USB cable is plugged into**. Behind a KVM switch that should be the active computer; not tested yet.
- **A deck key also types.** With the factory keys, pressing the top-left key runs its deck action *and* types `k` in the window
  you are in. Set a key to `none` or to an unused key such as `f13` to avoid that.

## What the keys send from the factory

As you look at the device, 3 rows by 6 columns:

| | 1 | 2 | 3 | 4 | 5 | 6 |
|---|---|---|---|---|---|---|
| **1** | k | h | d | a | 3 | 0 |
| **2** | l | i | e | b | 4 | 1 |
| **3** | m | j | f | c | 5 | 2 |

## Change what a key sends

Any key can send a letter, a digit, a function key or a combination such as Ctrl+Shift+Win+B. On Linux, as root:

```sh
sudo python3 tools/gd32/keymap.py                            # show all 18 keys
sudo python3 tools/gd32/keymap.py set 1 1 ctrl+shift+win+b   # row 1, column 1: restart the graphics driver (Windows)
sudo python3 tools/gd32/keymap.py set 1 2 f13
sudo python3 tools/gd32/keymap.py set 1 3 none               # types nothing
sudo python3 tools/gd32/keymap.py reset                      # back to the factory keys
```

**Changes are lost when the SK-18 loses power.** The controller keeps its keys in memory and has no code to save them. Ways around it:

- Run the command again after plugging in.
- Let the SD card do it: the open firmware can store key combinations and set them again at every start (deck protocol method
  `setKeyCombos`, [stock-serial-protocol.md](stock-serial-protocol.md)). In the source now, not yet in a release (0.2.0 does not have it),
  and there is no screen for it yet.

### With VIA

The controller answers the protocol of the [VIA](https://usevia.app) keyboard configurator (version 12). VIA does not know this keyboard,
so it needs a definition file: [`tools/gd32/sk18-via-definition.json`](../tools/gd32/sk18-via-definition.json). **Loading it in VIA has not been
tested.** Changes made that way are lost without power too.

## Write your own tool

The controller has a Raw HID interface (usage page `0xFF60`, usage `0x61`) with 32-byte messages and no report ID. Most systems want an
extra `00` in front when you send. A reply starts with the bytes you sent.

| To do | Send | Reply |
|---|---|---|
| ask the protocol version | `01` | `01 00 0C` |
| read a key | `04 00 row col` | the same, then the keycode, high byte first |
| set a key | `05 00 row col high low` | the same |
| factory keys | `06` | `06` |

- **Rows and columns** are those of the device held upright: `row = 6 - column`, `col = row - 1`, with the row and column of the table above on
  the right-hand side. Top left is `5, 0`; bottom right is `0, 2`.
- **Keycodes** are QMK's: the low byte is the USB keyboard code, the high byte adds the left-hand modifiers: Ctrl `01`, Shift `02`, Alt `04`, Win `08`.
  Ctrl+Shift+Win+B is `0B05`; `0000` is nothing.
- **Ask again when there is no answer.** In our test about 1 in 1000 requests went unanswered with the device kept open, and about 1 in 50
  when it was opened anew for each request. Wait a quarter of a second and repeat.

The Linux side can send the same commands over the internal serial line, in a different frame; see [gd32-keyboard.md](gd32-keyboard.md).

## Things to avoid

- **Do not send unknown commands to see what happens.** On the internal serial line, `19` restarts the controller into its bootloader and the
  keys are dead until the next power cycle.
- **Do not hold the top-right key while plugging in**, unless you want the bootloader (`1eaf:0003`). Nothing is damaged: unplug and plug in again.
- **Do not write other firmware to the controller** unless you accept that it may not come back. Restoring a backup has never been tried.

## Back up the controller's firmware

Hold the top-right key while plugging in, then on Linux: `sudo python3 tools/gd32/dfu-read.py DIRECTORY`. It only reads. The bootloader
itself (the first 8 KB) cannot be read this way. The result is the manufacturer's firmware, so please do not publish it.

## Can it run my own QMK?

Not tried. The pins, the clock and the serial protocol a port would need are in [gd32-keyboard.md](gd32-keyboard.md). We have not found the source code of
the controller's firmware. Most wishes do not need it: keys and combinations can be changed as described above.
