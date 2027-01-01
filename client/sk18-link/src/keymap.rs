//! Key combinations bound to keys of the deck (`setKeyCombos`). The key controller sends them to the computer the
//! device is plugged into, as its USB keyboard. The controller forgets its keymap when it loses power, so the bindings are
//! stored here and written to it whenever the key port is opened.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use sk18_keys::combo::{self, Combo};
use sk18_keys::frame::{COLS, ROWS};
use sk18_keys::Orientation;

use crate::log::EventLog;

/// Between two commands: the controller handles one and answers it (about 2 ms on the line) before the next comes.
const GAP: Duration = Duration::from_millis(5);

/// One key and what it sends, in the firmware's numbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Binding {
    pub row: u8,
    pub col: u8,
    pub combo: Combo,
}

/// Reads `[{ "row": 1, "col": 1, "keys": "ctrl+shift+win+b" }]`; rows and columns as the viewer counts them, from 1.
pub fn from_json(value: &Value) -> Result<Vec<Binding>, String> {
    let list = value
        .as_array()
        .ok_or("combos must be a list of { row, col, keys }")?;
    let mut out: Vec<Binding> = Vec::new();
    for item in list {
        let number = |name: &str| item.get(name).and_then(Value::as_u64).unwrap_or(0);
        let (row, col) = (number("row"), number("col"));
        let (fw_row, fw_col) = firmware_key(row, col).ok_or_else(|| {
            format!("there is no key at row {row}, column {col} (rows 1 to 3, columns 1 to 6)")
        })?;
        if out.iter().any(|b| (b.row, b.col) == (fw_row, fw_col)) {
            return Err(format!("row {row}, column {col} is there twice"));
        }
        let keys = item.get("keys").and_then(Value::as_str).unwrap_or_default();
        out.push(Binding {
            row: fw_row,
            col: fw_col,
            combo: Combo::parse(keys)?,
        });
    }
    Ok(out)
}

/// The same form as [`from_json`] reads.
pub fn to_json(bindings: &[Binding]) -> Value {
    bindings
        .iter()
        .filter_map(|b| {
            let (row, col) = Orientation::Cw90.to_logical(b.row, b.col)?;
            Some(json!({ "row": row + 1, "col": col + 1, "keys": b.combo.to_string() }))
        })
        .collect()
}

/// The firmware's numbers of the key the viewer sees at `(row, col)`, counted from 1.
fn firmware_key(row: u64, col: u64) -> Option<(u8, u8)> {
    (0..ROWS)
        .flat_map(|r| (0..COLS).map(move |c| (r, c)))
        .find(|&(r, c)| {
            Orientation::Cw90
                .to_logical(r, c)
                .is_some_and(|(lr, lc)| (u64::from(lr) + 1, u64::from(lc) + 1) == (row, col))
        })
}

struct Inner {
    bindings: Vec<Binding>,
    port: Option<Box<dyn Write + Send>>,
}

/// The bindings and the way to the controller, shared by the key reader and the settings.
#[derive(Clone)]
pub struct Keymap {
    inner: Arc<Mutex<Inner>>,
    events: Arc<EventLog>,
}

impl Keymap {
    pub fn new(events: Arc<EventLog>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                bindings: Vec::new(),
                port: None,
            })),
            events,
        }
    }

    pub fn bindings(&self) -> Vec<Binding> {
        self.inner.lock().expect("keymap lock").bindings.clone()
    }

    /// The key port was opened: writes the bindings, if there are any.
    pub fn attach(&self, port: Box<dyn Write + Send>) {
        let mut inner = self.inner.lock().expect("keymap lock");
        inner.port = Some(port);
        if !inner.bindings.is_empty() {
            self.write(&mut inner);
        }
    }

    /// The key port is gone.
    pub fn detach(&self) {
        self.inner.lock().expect("keymap lock").port = None;
    }

    /// Replaces the bindings; keys without one go back to the factory keymap.
    pub fn set(&self, bindings: Vec<Binding>) {
        let mut inner = self.inner.lock().expect("keymap lock");
        if inner.bindings != bindings {
            inner.bindings = bindings;
            self.write(&mut inner);
        }
    }

    fn write(&self, inner: &mut Inner) {
        let Some(port) = inner.port.as_mut() else {
            return;
        };
        let keys = &inner.bindings;
        let commands = std::iter::once(combo::reset_keymap())
            .chain(keys.iter().map(|b| combo::set_key(b.row, b.col, b.combo)))
            .chain(keys.iter().map(|b| combo::get_key(b.row, b.col)));
        for command in commands {
            if let Err(e) = port.write_all(&command) {
                self.events.push(format!("key combinations not written: {e}"));
                return;
            }
            thread::sleep(GAP);
        }
        self.events
            .push(format!("key combinations sent to the controller: {}", keys.len()));
    }

    /// Looks at a frame that is not a key event: the controller's answer to what we asked after writing.
    pub fn answer(&self, payload: &[u8; 6]) {
        let Some((row, col, code)) = combo::key_reply(payload) else {
            return;
        };
        let wanted = self.bindings().into_iter().find(|b| (b.row, b.col) == (row, col));
        if let Some(b) = wanted {
            self.events.push(if b.combo.keycode() == code {
                format!("key ({row}, {col}) now sends {}", b.combo)
            } else {
                format!(
                    "key ({row}, {col}) should send {} but has keycode {code:#06x}",
                    b.combo
                )
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sk18_keys::frame::FRAME_LEN;

    #[derive(Clone, Default)]
    struct Wire(Arc<Mutex<Vec<u8>>>);

    impl Write for Wire {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl Wire {
        /// Type, row, column and keycode bytes of every command sent so far.
        fn take(&self) -> Vec<[u8; 6]> {
            let bytes = std::mem::take(&mut *self.0.lock().unwrap());
            bytes
                .chunks(FRAME_LEN)
                .map(|f| f[5..11].try_into().unwrap())
                .collect()
        }
    }

    fn one() -> Vec<Binding> {
        from_json(&json!([{ "row": 1, "col": 1, "keys": "shift+ctrl+win+b" }])).unwrap()
    }

    #[test]
    fn the_viewers_top_left_is_the_firmwares_row_five() {
        let b = one();
        assert_eq!((b[0].row, b[0].col), (5, 0));
        assert_eq!(
            to_json(&b),
            json!([{ "row": 1, "col": 1, "keys": "ctrl+shift+win+b" }])
        );
    }

    #[test]
    fn bad_bindings_are_refused() {
        for bad in [
            json!({}),
            json!([{ "row": 0, "col": 1, "keys": "a" }]),
            json!([{ "row": 4, "col": 1, "keys": "a" }]),
            json!([{ "row": 1, "col": 7, "keys": "a" }]),
            json!([{ "row": 1, "col": 1 }]),
            json!([{ "row": 1, "col": 1, "keys": "a" }, { "row": 1, "col": 1, "keys": "b" }]),
        ] {
            assert!(from_json(&bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn without_bindings_opening_the_port_sends_nothing() {
        let (wire, map) = (Wire::default(), Keymap::new(Arc::new(EventLog::new())));
        map.attach(Box::new(wire.clone()));
        assert!(wire.take().is_empty());
    }

    #[test]
    fn bindings_are_written_when_the_port_opens_and_when_they_change() {
        let (wire, map) = (Wire::default(), Keymap::new(Arc::new(EventLog::new())));
        map.set(one());
        map.attach(Box::new(wire.clone()));
        let written = [[6, 0, 0, 0, 0, 0], [5, 0, 5, 0, 0x0b, 0x05], [4, 0, 5, 0, 0, 0]];
        assert_eq!(wire.take(), written);
        map.set(one());
        assert!(wire.take().is_empty(), "nothing changed");
        map.detach();
        map.attach(Box::new(wire.clone()));
        assert_eq!(wire.take(), written, "a reopened port gets them again");
        map.set(Vec::new());
        assert_eq!(wire.take(), [[6, 0, 0, 0, 0, 0]], "back to the factory keymap");
    }

    #[test]
    fn the_controllers_answer_is_checked() {
        let events = Arc::new(EventLog::new());
        let map = Keymap::new(events.clone());
        map.set(one());
        map.answer(&[4, 0, 5, 0, 0x0b, 0x05]);
        map.answer(&[4, 0, 5, 0, 0, 0x0e]);
        map.answer(&[5, 0, 5, 0, 0, 0x0e]);
        let lines = events.snapshot();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with("key (5, 0) now sends ctrl+shift+win+b"));
        assert!(lines[1].contains("should send ctrl+shift+win+b but has keycode 0x000e"));
    }
}
