//! Undo and redo of the whole note: each line has its own, which knows nothing of lines added or removed.

use std::time::{Duration, Instant};

/// Typing closer than this is undone together.
const TOGETHER: Duration = Duration::from_millis(700);
const MOST: usize = 200;

#[derive(Default)]
pub struct History {
    past: Vec<String>,
    future: Vec<String>,
    now: String,
    last: Option<Instant>,
}

impl History {
    pub fn new(text: String) -> History {
        History { now: text, ..Default::default() }
    }

    pub fn record(&mut self, text: &str, at: Instant) {
        if text == self.now {
            return;
        }
        // A line more or less is always its own step.
        let same_lines = text.matches('\n').count() == self.now.matches('\n').count();
        if !same_lines || self.last.is_none_or(|l| at.duration_since(l) > TOGETHER) {
            self.past.push(std::mem::take(&mut self.now));
            if self.past.len() > MOST {
                self.past.remove(0);
            }
        }
        self.now = text.to_string();
        self.last = Some(at);
        self.future.clear();
    }

    pub fn undo(&mut self) -> Option<&str> {
        let before = self.past.pop()?;
        self.future.push(std::mem::replace(&mut self.now, before));
        self.last = None;
        Some(&self.now)
    }

    pub fn redo(&mut self) -> Option<&str> {
        let after = self.future.pop()?;
        self.past.push(std::mem::replace(&mut self.now, after));
        self.last = None;
        Some(&self.now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn removed_lines_come_back() {
        let start = Instant::now();
        let mut h = History::new("a\nb\nc".into());
        h.record("a", start);
        h.record("ax", start + Duration::from_millis(100));
        h.record("axy", start + Duration::from_millis(200));
        assert_eq!(h.undo(), Some("a\nb\nc"));
        assert_eq!(h.redo(), Some("axy"));
        h.record("z", start + Duration::from_secs(5));
        assert_eq!(h.redo(), None);
        assert_eq!(h.undo(), Some("axy"));
    }
}
