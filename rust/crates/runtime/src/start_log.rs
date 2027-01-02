//! What the program that carries the remote connection tells while it starts, for the user to follow.

use serde::Serialize;
use std::collections::VecDeque;

const MAX_LINES: usize = 60;
const MAX_LINE_CHARS: usize = 300;

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct StartLine {
    pub at_ms: u64,
    pub text: String,
    pub error: bool,
}

/// The latest lines of one run.
#[derive(Clone, Debug, Default)]
pub struct StartLog(VecDeque<StartLine>);

impl StartLog {
    pub fn add(&mut self, text: &str, error: bool) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        if self.0.len() == MAX_LINES {
            self.0.pop_front();
        }
        self.0.push_back(StartLine {
            at_ms: crate::oauth::now_ms(),
            text: text.chars().take(MAX_LINE_CHARS).collect(),
            error,
        });
    }

    pub fn lines(&self) -> Vec<StartLine> {
        self.0.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{MAX_LINE_CHARS, MAX_LINES, StartLog};

    #[test]
    fn the_latest_lines_are_kept_and_none_is_long() {
        let mut log = StartLog::default();
        log.add("  ", false);
        assert!(log.lines().is_empty());
        for number in 0..MAX_LINES + 2 {
            log.add(&format!("line {number}"), false);
        }
        log.add(&"长".repeat(MAX_LINE_CHARS + 1), true);
        let lines = log.lines();
        assert_eq!(lines.len(), MAX_LINES);
        assert_eq!(lines[0].text, "line 3");
        let last = lines.last().unwrap();
        assert!(last.error && last.text.chars().count() == MAX_LINE_CHARS);
    }
}
