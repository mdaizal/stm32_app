//! Groups a byte stream into display lines. The result depends only on the events and their
//! timestamps, so feeding the same history again with another mode re-renders it.
//!
//! Auto mode collects bytes up to a line ending and then decides: readable lines become text,
//! anything else joins the current hex block. A pause on the wire ends a hex block, because
//! firmware normally sends a binary frame in one go.

use chrono::TimeDelta;

use crate::byte_text::{self, HEX_ROW};
use crate::model::{EventKind, Line, LineKind, LinkEvent, Time, ViewMode};

pub const BURST_GAP: TimeDelta = TimeDelta::milliseconds(50);
const MAX_PENDING: usize = 256;
const MIN_TEXT_AFTER_BINARY: usize = 4;

pub struct LineAssembler {
    mode: ViewMode,
    /// Not yet decided.
    pending: Vec<u8>,
    /// Decided: the hex row being filled.
    hex: Vec<u8>,
    pending_time: Time,
    hex_time: Time,
    after_pause_time: Time,
    last_rx: Option<Time>,
    /// How much of `pending` arrived before the last pause.
    before_pause: usize,
    /// The current burst already contained binary data.
    in_binary: bool,
}

impl LineAssembler {
    pub fn new(mode: ViewMode) -> Self {
        Self {
            mode,
            pending: Vec::new(),
            hex: Vec::new(),
            // Each time is set before it is first read.
            pending_time: Time::default(),
            hex_time: Time::default(),
            after_pause_time: Time::default(),
            last_rx: None,
            before_pause: 0,
            in_binary: false,
        }
    }

    pub fn feed(&mut self, e: &LinkEvent, out: &mut Vec<Line>) {
        let kind = match e.kind {
            EventKind::Rx => None,
            EventKind::Tx => Some(LineKind::Sent),
            EventKind::Info | EventKind::StreamStart => Some(LineKind::Info),
        };
        if let Some(kind) = kind {
            self.finish(out);
            out.push(Line {
                time: e.time,
                kind,
                raw: e.data.clone(),
            });
            return;
        }

        self.tick(e.time, out);
        self.last_rx = Some(e.time);
        for &b in &e.data {
            if self.mode == ViewMode::Hex {
                self.add_hex(b, e.time, out);
            } else {
                self.add_pending(b, e.time, out);
            }
        }
    }

    /// Call regularly so that data followed by silence gets finished.
    pub fn tick(&mut self, now: Time, out: &mut Vec<Line>) {
        if self.last_rx.is_none_or(|last| now - last > BURST_GAP) {
            self.pause(out);
        }
    }

    /// Emits everything still being collected.
    pub fn finish(&mut self, out: &mut Vec<Line>) {
        self.pause(out);
        if !self.pending.is_empty() {
            self.decide(false, out);
        }
        self.flush_hex(out);
        self.in_binary = false;
    }

    /// What has arrived but is not a finished line yet.
    pub fn preview(&self) -> Vec<Line> {
        let line = |time, kind, raw: &[u8]| Line {
            time,
            kind,
            raw: raw.to_vec(),
        };
        let mut lines = Vec::new();
        if self.mode == ViewMode::Text || (!self.in_binary && is_mostly_text(&self.pending)) {
            if !self.hex.is_empty() {
                lines.push(line(self.hex_time, LineKind::Hex, &self.hex));
            }
            if !self.pending.is_empty() {
                lines.push(line(self.pending_time, LineKind::Text, &self.pending));
            }
        } else {
            let time = if self.hex.is_empty() {
                self.pending_time
            } else {
                self.hex_time
            };
            let all = [self.hex.as_slice(), &self.pending].concat();
            lines.extend(
                all.chunks(HEX_ROW)
                    .map(|row| line(time, LineKind::Hex, row)),
            );
        }
        lines
    }

    fn add_pending(&mut self, b: u8, time: Time, out: &mut Vec<Line>) {
        // A carriage return on its own also ends a line, but only the next byte tells.
        if self.pending.last() == Some(&b'\r') && b != b'\n' {
            self.decide(true, out);
        }

        if self.pending.is_empty() {
            self.pending_time = time;
        }
        if self.pending.len() == self.before_pause {
            self.after_pause_time = time;
        }
        self.pending.push(b);

        if b == b'\n' {
            self.decide(true, out);
        } else if self.pending.len() >= MAX_PENDING + 4
            || (self.pending.len() >= MAX_PENDING && !byte_text::has_incomplete_tail(&self.pending))
        {
            self.decide(false, out);
        }
    }

    fn pause(&mut self, out: &mut Vec<Line>) {
        if let Some(&last) = self.pending.last() {
            if last == b'\r' {
                self.decide(true, out);
            } else if self.mode == ViewMode::Auto
                && (self.in_binary || !is_mostly_text(&self.pending))
            {
                self.decide(false, out);
            }
        }
        self.flush_hex(out);
        self.in_binary = false;
        self.before_pause = self.pending.len();
    }

    fn decide(&mut self, end_of_line: bool, out: &mut Vec<Line>) {
        let seg = std::mem::take(&mut self.pending);
        let before_pause = std::mem::take(&mut self.before_pause);
        self.classify(&seg, self.pending_time, before_pause, end_of_line, out);
    }

    fn classify(
        &mut self,
        seg: &[u8],
        time: Time,
        before_pause: usize,
        end_of_line: bool,
        out: &mut Vec<Line>,
    ) {
        if self.mode == ViewMode::Text {
            self.emit_text(seg, time, out);
            return;
        }

        let unreadable_end = byte_text::end_of_unreadable(seg);
        if self.in_binary {
            // Inside a binary frame a few readable bytes are most likely coincidence.
            if end_of_line && unreadable_end == 0 && text_length(seg) >= MIN_TEXT_AFTER_BINARY {
                self.emit_text(seg, time, out);
            } else {
                self.split_binary(seg, time, unreadable_end, end_of_line, out);
            }
        } else if is_mostly_text(seg) {
            self.emit_text(seg, time, out);
        } else if before_pause > 0 && before_pause < seg.len() {
            // Text without a line ending (a prompt), then a pause, then binary: keep them apart.
            self.emit_text(&seg[..before_pause], time, out);
            self.classify(
                &seg[before_pause..],
                self.after_pause_time,
                0,
                end_of_line,
                out,
            );
        } else {
            self.split_binary(seg, time, unreadable_end, end_of_line, out);
        }
    }

    fn split_binary(
        &mut self,
        seg: &[u8],
        time: Time,
        unreadable_end: usize,
        end_of_line: bool,
        out: &mut Vec<Line>,
    ) {
        let (head, tail) = seg.split_at(unreadable_end);
        let text_tail =
            end_of_line && unreadable_end > 0 && text_length(tail) >= MIN_TEXT_AFTER_BINARY;
        self.in_binary = true;
        for &b in if text_tail { head } else { seg } {
            self.add_hex(b, time, out);
        }
        if text_tail {
            self.emit_text(tail, time, out);
        }
    }

    fn emit_text(&mut self, seg: &[u8], time: Time, out: &mut Vec<Line>) {
        self.flush_hex(out);
        self.in_binary = false;
        out.push(Line {
            time,
            kind: LineKind::Text,
            raw: seg.to_vec(),
        });
    }

    fn add_hex(&mut self, b: u8, time: Time, out: &mut Vec<Line>) {
        if self.hex.is_empty() {
            self.hex_time = time;
        }
        self.hex.push(b);
        if self.hex.len() == HEX_ROW {
            self.flush_hex(out);
        }
    }

    fn flush_hex(&mut self, out: &mut Vec<Line>) {
        if !self.hex.is_empty() {
            out.push(Line {
                time: self.hex_time,
                kind: LineKind::Hex,
                raw: std::mem::take(&mut self.hex),
            });
        }
    }
}

/// Length without the line ending characters at the end.
fn text_length(seg: &[u8]) -> usize {
    seg.iter()
        .rposition(|&b| b != b'\r' && b != b'\n')
        .map_or(0, |i| i + 1)
}

fn is_mostly_text(seg: &[u8]) -> bool {
    byte_text::count_unreadable(seg) * 8 <= seg.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::byte_text;
    use crate::model::Time;
    use chrono::{Local, TimeDelta, TimeZone};

    fn t0() -> Time {
        Local.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn at(ms: i64) -> Time {
        t0() + TimeDelta::milliseconds(ms)
    }

    fn rx(data: &[u8], ms: i64) -> LinkEvent {
        LinkEvent {
            time: at(ms),
            kind: EventKind::Rx,
            data: data.to_vec(),
        }
    }

    fn run(mode: ViewMode, chunks: &[(i64, &[u8])]) -> Vec<Line> {
        let mut a = LineAssembler::new(mode);
        let mut lines = Vec::new();
        for &(ms, data) in chunks {
            a.feed(&rx(data, ms), &mut lines);
        }
        a.tick(at(chunks.last().unwrap().0 + 1000), &mut lines);
        lines
    }

    fn texts(lines: &[Line]) -> Vec<String> {
        lines.iter().map(|l| byte_text::text(l.body())).collect()
    }

    fn kinds(lines: &[Line]) -> Vec<LineKind> {
        lines.iter().map(|l| l.kind).collect()
    }

    #[test]
    fn text_lines_split_on_newline() {
        let l = run(ViewMode::Auto, &[(0, b"one\r\ntwo\n\nthree\r\n")]);
        assert_eq!(texts(&l), ["one", "two", "", "three"]);
        assert!(l.iter().all(|x| x.kind == LineKind::Text));
    }

    #[test]
    fn binary_frame_becomes_one_hex_line() {
        let frame = [0xAA, 0x55, 0x01, 0x0C, 0xFF, 0x3E];
        let l = run(ViewMode::Auto, &[(0, &frame)]);
        assert_eq!(kinds(&l), [LineKind::Hex]);
        assert_eq!(l[0].body(), frame);
    }

    #[test]
    fn binary_frame_containing_newline_byte_stays_together() {
        let frame = [0xAA, 0x55, 0x0A, 0x01, 0x0A, 0xFE];
        let l = run(ViewMode::Auto, &[(0, &frame)]);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].body(), frame);
    }

    #[test]
    fn text_binary_text_are_separated() {
        let l = run(
            ViewMode::Auto,
            &[
                (0, b"Temp=24.6\r\n"),
                (100, &[0xAA, 0x55, 1, 0xFF]),
                (300, b"ADC ready\r\n"),
            ],
        );
        assert_eq!(kinds(&l), [LineKind::Text, LineKind::Hex, LineKind::Text]);
        assert_eq!(l[2].time, at(300));
    }

    #[test]
    fn text_right_after_binary_without_a_gap_is_still_readable() {
        let l = run(ViewMode::Auto, &[(0, b"\xAA\x55\x01\xFFADC ready\r\n")]);
        let last = l.last().unwrap();
        assert_eq!(byte_text::text(last.body()), "ADC ready");
        assert_eq!(last.kind, LineKind::Text);
    }

    #[test]
    fn prompt_without_newline_is_visible_and_not_swallowed_by_later_binary() {
        let mut a = LineAssembler::new(ViewMode::Auto);
        let mut lines = Vec::new();
        a.feed(&rx(b"cmd> ", 0), &mut lines);
        a.tick(at(5000), &mut lines);
        assert!(lines.is_empty());
        assert_eq!(texts(&a.preview()), ["cmd> "]);
        a.feed(&rx(&[0xAA, 0x55, 0, 0xFF], 6000), &mut lines);
        a.tick(at(8000), &mut lines);
        assert_eq!(kinds(&lines), [LineKind::Text, LineKind::Hex]);
    }

    #[test]
    fn slow_text_is_one_line() {
        let l = run(ViewMode::Auto, &[(0, b"Temp="), (500, b"24\r\n")]);
        assert_eq!(texts(&l), ["Temp=24"]);
    }

    #[test]
    fn any_split_across_reads_gives_the_same_lines() {
        let data = "café 24°C\r\nnext\r\n".as_bytes();
        for cut in 1..data.len() {
            let l = run(ViewMode::Auto, &[(0, &data[..cut]), (1, &data[cut..])]);
            assert_eq!(texts(&l), ["café 24°C", "next"], "cut at {cut}");
        }
    }

    #[test]
    fn one_bad_byte_keeps_the_line_as_text() {
        let l = run(ViewMode::Auto, &[(0, b"Temp=24.6\xB0C\r\n")]);
        assert_eq!(kinds(&l), [LineKind::Text]);
        assert_eq!(texts(&l), ["Temp=24.6<B0>C"]);
    }

    #[test]
    fn bare_carriage_return_ends_a_line() {
        assert_eq!(
            texts(&run(ViewMode::Auto, &[(0, b"10%\r20%\r")])),
            ["10%", "20%"]
        );
    }

    #[test]
    fn text_without_newline_is_cut_without_splitting_a_character() {
        let long = "°".repeat(300);
        let l = run(ViewMode::Auto, &[(0, format!("{long}\n").as_bytes())]);
        assert!(l.len() > 1);
        assert_eq!(texts(&l).concat(), long);
    }

    #[test]
    fn hex_mode_rows_are_16_bytes_and_a_gap_starts_a_new_row() {
        let l = run(ViewMode::Hex, &[(0, &[0; 20]), (200, b"hi\n")]);
        assert_eq!(
            l.iter().map(|x| x.body().len()).collect::<Vec<_>>(),
            [16, 4, 3]
        );
    }

    #[test]
    fn text_mode_never_uses_hex_rows() {
        let l = run(ViewMode::Text, &[(0, &[0xAA, 0x55, 0, 0x0A, 0xFF, 0x0A])]);
        assert!(!l.is_empty());
        assert!(l.iter().all(|x| x.kind == LineKind::Text));
    }

    /// Small deterministic generator (xorshift), so a failure can be reproduced.
    struct Rnd(u64);

    impl Rnd {
        fn next(&mut self, below: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % below
        }
    }

    #[test]
    fn no_byte_is_lost_or_reordered() {
        for mode in [ViewMode::Auto, ViewMode::Text, ViewMode::Hex] {
            let mut rnd = Rnd(42);
            for _ in 0..200 {
                let mut a = LineAssembler::new(mode);
                let mut lines = Vec::new();
                let mut sent = Vec::new();
                let mut ms = 0;
                for _ in 0..40 {
                    let chunk = match rnd.next(3) {
                        0 => {
                            let end = if rnd.next(2) == 0 { "\r\n" } else { "" };
                            format!("value={}{end}", rnd.next(1000)).into_bytes()
                        }
                        1 => b"\r".to_vec(),
                        _ => (0..1 + rnd.next(39)).map(|_| rnd.next(256) as u8).collect(),
                    };
                    sent.extend_from_slice(&chunk);
                    ms += rnd.next(120) as i64;
                    a.feed(&rx(&chunk, ms), &mut lines);
                }
                a.finish(&mut lines);
                let got: Vec<u8> = lines.iter().flat_map(|l| l.raw.iter().copied()).collect();
                assert_eq!(got, sent, "{mode:?}");
            }
        }
    }

    #[test]
    fn sent_data_and_notices_appear_in_order() {
        let mut a = LineAssembler::new(ViewMode::Auto);
        let mut lines = Vec::new();
        a.feed(&rx(b"> ", 0), &mut lines);
        a.feed(
            &LinkEvent {
                time: t0(),
                kind: EventKind::Tx,
                data: b"help\r\n".to_vec(),
            },
            &mut lines,
        );
        a.feed(&LinkEvent::info(t0(), "Disconnected"), &mut lines);
        assert_eq!(
            kinds(&lines),
            [LineKind::Text, LineKind::Sent, LineKind::Info]
        );
    }

    #[test]
    fn a_stream_start_is_shown_like_a_notice_and_ends_the_partial_line() {
        let mut a = LineAssembler::new(ViewMode::Auto);
        let mut lines = Vec::new();
        a.feed(&rx(b"BUTTON_PR", 0), &mut lines);
        a.feed(&LinkEvent::stream_start(t0(), "Connected"), &mut lines);
        assert_eq!(kinds(&lines), [LineKind::Text, LineKind::Info]);
        assert_eq!(texts(&lines), ["BUTTON_PR", "Connected"]);
    }
}
