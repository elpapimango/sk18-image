# Changelog

The version of a release is the version of the client workspace (`client/Cargo.toml`); the board reports it to the host as its
firmware version (`open-<version>`) and `/etc/sk18-release` on the card says which version and commit built the image.
A release is made by pushing the tag `v<version>`: the `Release` workflow builds the image and publishes it.

## [Unreleased]

### Added
- **Keys can send a key combination** such as `ctrl+shift+win+b` to the computer, as the SK-18's own USB keyboard. Set with the new
  deck protocol method `setKeyCombos`, over USB only. The bindings are stored on the card and written to the key controller at
  every start, because the controller forgets them when it loses power.
- **A guide to the SK-18 as a keyboard** (`docs/keyboard-guide.md`) and a tool that shows and changes what the keys send (`tools/gd32/keymap.py`).

## [0.2.0] - 2026-12-31

### Added
- **Wi-Fi setup without a computer.** A board with no saved network, or one that cannot join it within 45 s, starts its own open
  network `sk18-wifi`. The page at `http://192.168.4.1` scans, takes the network and its password, and the board joins. The setup
  network and the page have no password: anyone in range can use them while the board is in setup.
- A web page on the home network at `http://sk18.local` with the Wi-Fi state and an event log. It has no login.
- The build fails when a program the Wi-Fi code needs is missing from the image.

### Changed
- **Release images have no login:** no console on USB or the UART header, and root is locked. Development images
  (`build.sh --dev-console`) keep it.
- Buildroot 2026.11 and Linux 7.3.9.

### Fixed
- The image contained the sample `wpa_supplicant.conf` of the Buildroot package, which joins any open network. In 0.1.1 the board
  started Wi-Fi with it when no network had been set, so it could join an open network nearby. The file is no longer in the image.
- `wpa_cli` was missing from the image, so the state of the Wi-Fi link could not be read.

## [0.1.1] - 2026-11-12

### Fixed
- **0.1.0 does not work on the board: the screen stays black and there is no USB device.** The init scripts (`S00splash`,
  `S01usb-gadget`, `S90sk18-link`) and `sk18-wlan-up` had been committed from Windows without the executable bit, the image is
  built from a Git checkout on Linux, and init skips a script that is not executable: no boot animation, no USB gadget, no deck
  link. The kernel and root file system came up normally. Do not use 0.1.0; flash 0.1.1.
- The executable bit is set in git for those files (and the scripts under `tools/`), CI checks the modes in git, and the release
  build checks the modes inside the finished image and fails if an init script is not `0755`.

## [0.1.0] - 2026-11-12

First release.

### Image
- Mainline U-Boot 2026.10 (SPL with the DRAM parameters of the vendor boot0) and Linux 7.3.1 built with Buildroot (pinned in
  `tools/build/BUILDROOT_COMMIT`), Bootlin ARMv7 hard-float glibc toolchain, ext4 root file system; one 64 MB SD card image,
  flashable with balenaEtcher (`sk18-image-0.1.0.img.xz`), Raspberry Pi Imager or `dd`.
- Display: DSI panel initialised, TCON-top and pad-mux fixes, 720x1280 framebuffer; PWM backlight driver for the T113.
- Boot animation (`sk18-splash`) and a quiet boot.
- Key input: the key controller on UART1 decoded by `sk18-keys` (3 rows by 6 columns when the panel is used on its side).
- Wi-Fi (RTL8188-class USB adapter, firmware blobs fetched hash-pinned at build time), `wpa_supplicant`, regulatory database;
  mDNS: the board is `sk18.local`.
- USB gadget: `1d6b:0104` "SK-18 Deck" with a HID function (the deck protocol, 512-byte reports) and a serial console
  (`ttyGS0`, login on the UART as well).

### Deck protocol
- `sk18-link` speaks the stock firmware's deck protocol (`getInfo`, `setBacklight`, whole-screen JPEG, `keyStateChanged`, ...)
  to control-deck-rs and OpenDeck, carried over the HID function (see `docs/hid-transport.md`) so that the host drivers need not
  know which firmware they talk to. Wi-Fi, Home Assistant and picture offset can be set from the controldeck web UI over the
  link. Stock methods this firmware does not implement answer with an error.
- The answers were compared with a real SK-18 running the stock firmware (V2.31) and made to match: `setBacklight` and `setVolume`
  results and error texts, `stopAudio`, `playAudio`, `getFilesBySuffix`, the unknown-method list, the error frame for a picture that
  cannot be decoded, and the ids of events (counting down from `0xFFFFFFFF`). A recorded stock session is replayed in the tests
  (`client/sk18-link/tests/stock_conformance.rs`); `docs/stock-serial-protocol.md` has the details.

### Known limits
- No audio, typing or file-management methods of the stock protocol (they answer like a stock device without audio or files, or with an error).
- The USB transport differs from the stock firmware: this image is a HID function, the stock firmware a serial port, so tools that open a serial port (the vendor demo) do not talk to this image.
- Not bit-for-bit reproducible: every build gets a fresh root partition UUID.
