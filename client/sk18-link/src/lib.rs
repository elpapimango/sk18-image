//! The open-source firmware's link to controldeck: the device side of the SK-18 deck protocol over a USB serial port.
//!
//! [`protocol`] is the framing, [`device`] the protocol logic (pure, over a [`device::Hardware`]), [`display`] turns
//! the host's JPEG pictures into framebuffer pixels, and, on Unix, [`hw`] is the real hardware and [`serial`] the
//! serial port. See `docs/stock-serial-protocol.md` and decision D-034.

pub mod device;
pub mod display;
pub mod ha;
pub mod hid;
#[cfg(unix)]
pub mod hw;
pub mod keymap;
pub mod log;
pub mod protocol;
#[cfg(unix)]
pub mod serial;
pub mod settings;
pub mod supervisor;
pub mod web;
pub mod wifi;
