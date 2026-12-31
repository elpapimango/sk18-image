//! The events the web page shows: key presses, Wi-Fi changes, errors. Kept in memory, the newest last.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Instant;

/// How many events are kept.
const KEEP: usize = 200;

pub struct EventLog {
    started: Instant,
    lines: Mutex<VecDeque<String>>,
}

impl Default for EventLog {
    fn default() -> Self {
        Self::new()
    }
}

impl EventLog {
    pub fn new() -> Self {
        Self {
            started: Instant::now(),
            lines: Mutex::new(VecDeque::with_capacity(KEEP)),
        }
    }

    /// Adds an event, stamped with the seconds since this daemon started.
    pub fn push(&self, text: impl AsRef<str>) {
        let mut lines = self.lines.lock().expect("event log lock");
        if lines.len() == KEEP {
            lines.pop_front();
        }
        lines.push_back(format!(
            "+{}s {}",
            self.started.elapsed().as_secs(),
            text.as_ref()
        ));
    }

    /// The events, oldest first.
    pub fn snapshot(&self) -> Vec<String> {
        self.lines
            .lock()
            .expect("event log lock")
            .iter()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_newest_events_are_kept() {
        let log = EventLog::new();
        for i in 0..KEEP + 5 {
            log.push(format!("event {i}"));
        }
        let lines = log.snapshot();
        assert_eq!(lines.len(), KEEP);
        assert!(lines[0].ends_with("event 5"));
        assert!(lines[KEEP - 1].ends_with(&format!("event {}", KEEP + 4)));
    }
}
