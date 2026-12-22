//! Counts USER button presses in the bytes the board sends.

use std::collections::VecDeque;

use crate::model::{EventKind, LinkEvent, Time};

const PRESS_LINE: &[u8] = b"BUTTON_PRESSED";
const MAX_LINE: usize = 256;
const MAX_HISTORY: usize = 1000;

/// Reads the received bytes on its own, so how lines are displayed does not affect the count.
#[derive(Default)]
pub struct Presses {
    /// The unfinished line, never longer than `MAX_LINE`.
    pending: Vec<u8>,
    /// The current line is overlong and is ignored up to its newline.
    skipping: bool,
    count: u64,
    /// Newest first.
    history: VecDeque<Time>,
}

impl Presses {
    pub fn new() -> Self {
        Self {
            pending: Vec::with_capacity(MAX_LINE),
            ..Self::default()
        }
    }

    pub fn feed(&mut self, event: &LinkEvent) {
        match event.kind {
            EventKind::Rx => {
                for &byte in &event.data {
                    self.byte(byte, event.time);
                }
            }
            // Whatever was unfinished belongs to the previous connection.
            EventKind::Connected => {
                self.pending.clear();
                self.skipping = false;
            }
            EventKind::Tx | EventKind::Info => {}
        }
    }

    pub fn reset(&mut self) {
        self.count = 0;
        self.history.clear();
    }

    pub fn count(&self) -> u64 {
        self.count
    }

    /// When each press arrived, newest first.
    pub fn history(&self) -> impl Iterator<Item = &Time> {
        self.history.iter()
    }

    fn byte(&mut self, byte: u8, time: Time) {
        if byte == b'\n' {
            if !self.skipping && is_press(&self.pending) {
                self.count += 1;
                self.history.push_front(time);
                self.history.truncate(MAX_HISTORY);
            }
            self.pending.clear();
            self.skipping = false;
        } else if self.pending.len() == MAX_LINE {
            self.pending.clear();
            self.skipping = true;
        } else if !self.skipping {
            self.pending.push(byte);
        }
    }
}

/// `line` is a complete line without its `\n`.
fn is_press(line: &[u8]) -> bool {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    // A board that resets can emit a stray byte ahead of the line.
    let start = line.iter().position(|b| matches!(b, b' '..=b'~'));
    start.is_some_and(|start| &line[start..] == PRESS_LINE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EventKind, LinkEvent, Time};
    use chrono::{Local, TimeDelta};

    const PRESS: &[u8] = b"BUTTON_PRESSED\r\n";

    fn event(kind: EventKind, time: Time, data: &[u8]) -> LinkEvent {
        LinkEvent {
            time,
            kind,
            data: data.to_vec(),
        }
    }

    fn rx(data: &[u8]) -> LinkEvent {
        event(EventKind::Rx, Local::now(), data)
    }

    fn count_of(chunks: &[&[u8]]) -> u64 {
        let mut presses = Presses::new();
        for chunk in chunks {
            presses.feed(&rx(chunk));
        }
        presses.count()
    }

    #[test]
    fn a_press_split_at_any_position_counts_once() {
        for cut in 0..=PRESS.len() {
            let (head, tail) = PRESS.split_at(cut);
            assert_eq!(count_of(&[head, tail]), 1, "cut at {cut}");
        }
    }

    #[test]
    fn two_presses_in_one_event_count_twice() {
        assert_eq!(count_of(&[b"BUTTON_PRESSED\r\nBUTTON_PRESSED\r\n"]), 2);
    }

    #[test]
    fn unprintable_bytes_before_a_press_are_ignored() {
        assert_eq!(count_of(&[b"\xFFBUTTON_PRESSED\r\n"]), 1);
        assert_eq!(count_of(&[b"\0BUTTON_PRESSED\r\n"]), 1);
    }

    #[test]
    fn only_a_complete_exact_line_counts() {
        assert_eq!(count_of(&[b"NOT_BUTTON_PRESSED\r\n"]), 0);
        assert_eq!(count_of(&[b"BUTTON_PRESSED2\r\n"]), 0);
        assert_eq!(count_of(&[b" BUTTON_PRESSED\r\n"]), 0);
        assert_eq!(count_of(&[b"BUTTON_PRESSED"]), 0);
    }

    #[test]
    fn a_new_connection_discards_the_unfinished_line() {
        let mut presses = Presses::new();
        presses.feed(&rx(b"BUTTON_PR"));
        presses.feed(&LinkEvent::connected(Local::now(), "Connected"));
        presses.feed(&rx(PRESS));
        assert_eq!(presses.count(), 1);
    }

    #[test]
    fn a_new_connection_stops_skipping_an_overlong_line() {
        let mut presses = Presses::new();
        presses.feed(&rx(&[b'x'; 300]));
        presses.feed(&LinkEvent::connected(Local::now(), "Connected"));
        presses.feed(&rx(PRESS));
        assert_eq!(presses.count(), 1);
    }

    #[test]
    fn sent_bytes_and_notices_change_nothing() {
        let mut presses = Presses::new();
        presses.feed(&rx(b"BUTTON_"));
        presses.feed(&event(EventKind::Tx, Local::now(), PRESS));
        presses.feed(&event(EventKind::Info, Local::now(), PRESS));
        assert_eq!(presses.count(), 0);
        presses.feed(&rx(b"PRESSED\r\n"));
        assert_eq!(presses.count(), 1);
    }

    #[test]
    fn an_overlong_line_is_skipped_without_growing_the_buffer() {
        let junk = vec![b'x'; 1 << 20];
        let mut presses = Presses::new();
        presses.feed(&rx(&junk));
        assert!(presses.pending.capacity() <= 256);
        for chunk in junk.chunks(100) {
            presses.feed(&rx(chunk));
            assert!(presses.pending.len() <= 256);
        }
        // The tail of the long line must not count, the next line must.
        presses.feed(&rx(PRESS));
        assert_eq!(presses.count(), 0);
        presses.feed(&rx(PRESS));
        assert_eq!(presses.count(), 1);
    }

    #[test]
    fn history_is_newest_first_and_limited_while_count_is_not() {
        let start = Local::now();
        let at = |i| start + TimeDelta::seconds(i);
        let mut presses = Presses::new();
        for i in 0..1001 {
            presses.feed(&event(EventKind::Rx, at(i), PRESS));
        }
        assert_eq!(presses.count(), 1001);
        assert_eq!(presses.history().count(), 1000);
        assert_eq!(presses.history().next(), Some(&at(1000)));
        assert_eq!(presses.history().last(), Some(&at(1)));

        presses.reset();
        assert_eq!(presses.count(), 0);
        assert_eq!(presses.history().count(), 0);
    }
}
