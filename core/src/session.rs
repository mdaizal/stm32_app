//! Everything received so far, as raw events and as lines in the current view, plus the log.

use std::collections::VecDeque;
use std::io;
use std::path::Path;

use chrono::{Local, TimeDelta};

use crate::capture_log::CaptureLog;
use crate::line_assembler::LineAssembler;
use crate::model::{EventKind, Line, LinkEvent, Time, ViewMode};

pub const MAX_LINES: usize = 50_000;
pub const MAX_HISTORY_BYTES: usize = 4 << 20;
pub const MAX_HISTORY_EVENTS: usize = 200_000;
const FLUSH_EVERY: TimeDelta = TimeDelta::seconds(1);

pub struct Session {
    mode: ViewMode,
    /// Whether sent data is among the lines. The log always has it.
    echo: bool,
    history: VecDeque<LinkEvent>,
    history_bytes: usize,
    lines: Lines,
    assembler: LineAssembler,
    log: Option<CaptureLog>,
    last_flush: Time,
    generation: u64,
    notice: Option<String>,
}

impl Session {
    pub fn new(mode: ViewMode) -> Self {
        Self {
            mode,
            echo: true,
            history: VecDeque::new(),
            history_bytes: 0,
            lines: Lines::default(),
            assembler: LineAssembler::new(mode),
            log: None,
            // Long ago, so that the first tick flushes.
            last_flush: Time::default(),
            generation: 0,
            notice: None,
        }
    }

    pub fn add(&mut self, event: LinkEvent) {
        if event.kind == EventKind::Info {
            self.notice = Some(String::from_utf8_lossy(&event.data).into_owned());
        }
        self.show(&event);
        let written = self.log.as_mut().map(|log| log.write(&event));

        self.history_bytes += event.data.len();
        self.history.push_back(event);
        while self.history_bytes > MAX_HISTORY_BYTES || self.history.len() > MAX_HISTORY_EVENTS {
            let Some(old) = self.history.pop_front() else {
                break;
            };
            self.history_bytes -= old.data.len();
        }

        // Last, because the notice about a failed log is itself added.
        if let Some(Err(error)) = written {
            self.log_failed(error);
        }
    }

    /// Call regularly so that data followed by silence gets finished and the log reaches disk.
    pub fn tick(&mut self, now: Time) {
        self.assembler.tick(now, &mut self.lines.finished);
        self.lines.take_finished();
        let Some(log) = &mut self.log else {
            return;
        };
        let mut written = log.tick(now);
        if written.is_ok() && now - self.last_flush >= FLUSH_EVERY {
            self.last_flush = now;
            written = log.flush();
        }
        if let Err(error) = written {
            self.log_failed(error);
        }
    }

    pub fn mode(&self) -> ViewMode {
        self.mode
    }

    /// Switches the view and re-renders the history with it.
    pub fn set_mode(&mut self, mode: ViewMode) {
        self.mode = mode;
        self.render_again();
    }

    pub fn echo(&self) -> bool {
        self.echo
    }

    /// Shows or hides sent data, also what was sent before.
    pub fn set_echo(&mut self, on: bool) {
        if self.echo != on {
            self.echo = on;
            self.render_again();
        }
    }

    fn render_again(&mut self) {
        self.generation += 1;
        self.lines = Lines::default();
        self.assembler = LineAssembler::new(self.mode);
        let history = std::mem::take(&mut self.history);
        for event in &history {
            self.show(event);
        }
        self.history = history;
    }

    fn show(&mut self, event: &LinkEvent) {
        // Not given to the assembler at all, or sending would cut a line being received in two.
        if event.kind == EventKind::Tx && !self.echo {
            return;
        }
        self.assembler.feed(event, &mut self.lines.finished);
        self.lines.take_finished();
    }

    /// Forgets what was received. The log carries on.
    pub fn clear(&mut self) {
        self.history.clear();
        self.history_bytes = 0;
        self.render_again();
    }

    /// A log already running is stopped first, so that how it ended is reported.
    /// Fails with the reason if no log is running afterwards.
    pub fn start_log(&mut self, dir: &Path, now: Time) -> Result<(), String> {
        self.stop_log();
        let message = match CaptureLog::new(dir, now) {
            Ok(log) => {
                let path = log.base_path().display();
                let message = format!("Logging to {path}.bin and .log");
                self.log = Some(log);
                message
            }
            Err(error) => format!("Cannot write a log in {}: {error}", dir.display()),
        };
        // Written to the log too, which may be what fails. Then the notice says so.
        self.add(LinkEvent::info(now, &message));
        match &self.log {
            Some(_) => Ok(()),
            None => Err(self.notice.clone().unwrap_or(message)),
        }
    }

    pub fn stop_log(&mut self) {
        let Some(log) = self.log.take() else {
            return;
        };
        let path = log.base_path().display();
        let saved = format!("Log saved: {path}.bin and .log");
        let message = match log.close() {
            Ok(()) => saved,
            Err(error) => format!("The log may be incomplete: {error}"),
        };
        self.add(LinkEvent::info(Local::now(), &message));
    }

    /// The path of the log files without the extension, while logging.
    pub fn log_path(&self) -> Option<&Path> {
        self.log.as_ref().map(CaptureLog::base_path)
    }

    /// The text of the latest info line, also if it has been cleared or dropped since.
    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    /// The lines numbered `first` to `first + count - 1`, as far as they exist.
    pub fn lines(&self, first: u64, count: usize) -> Vec<&Line> {
        let from = first.max(self.first_line());
        let to = first.saturating_add(count as u64).min(self.end_line());
        if from >= to {
            return Vec::new();
        }
        let index = |number| (number - self.first_line()) as usize;
        self.lines.kept.range(index(from)..index(to)).collect()
    }

    /// The number of the oldest line kept; grows as old lines are dropped.
    pub fn first_line(&self) -> u64 {
        self.lines.first
    }

    /// One past the number of the newest line.
    pub fn end_line(&self) -> u64 {
        self.lines.first + self.lines.kept.len() as u64
    }

    /// Changes whenever the lines are rendered anew, which makes line numbers start over.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// What has arrived but is not a finished line yet.
    pub fn preview(&self) -> Vec<Line> {
        self.assembler.preview()
    }

    fn log_failed(&mut self, error: io::Error) {
        // Dropping it saves what it can.
        self.log = None;
        let message = format!("Logging stopped: {error}");
        self.add(LinkEvent::info(Local::now(), &message));
    }
}

/// The display lines of the current view, at most `MAX_LINES` of them.
#[derive(Default)]
struct Lines {
    kept: VecDeque<Line>,
    /// The number of `kept[0]`.
    first: u64,
    /// Where the assembler puts lines before they are taken in; empty between calls.
    finished: Vec<Line>,
}

impl Lines {
    fn take_finished(&mut self) {
        for line in self.finished.drain(..) {
            self.kept.push_back(line);
            if self.kept.len() > MAX_LINES {
                // A tenth at a time, so the oldest line number does not move on every line.
                let drop = MAX_LINES / 10;
                self.kept.drain(..drop);
                self.first += drop as u64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    use chrono::{Local, TimeDelta, TimeZone};

    use super::*;
    use crate::model::LineKind;

    /// A fresh folder, removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path =
                std::env::temp_dir().join(format!("stm32-session-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn files(&self, extension: &str) -> Vec<PathBuf> {
            std::fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|e| e == extension))
                .collect()
        }

        fn only(&self, extension: &str) -> PathBuf {
            let mut files = self.files(extension);
            assert_eq!(files.len(), 1, "{extension} files: {files:?}");
            files.remove(0)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn at(ms: i64) -> Time {
        Local.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap() + TimeDelta::milliseconds(ms)
    }

    fn event(kind: EventKind, data: &[u8], ms: i64) -> LinkEvent {
        LinkEvent {
            time: at(ms),
            kind,
            data: data.to_vec(),
        }
    }

    fn rx(data: &[u8], ms: i64) -> LinkEvent {
        event(EventKind::Rx, data, ms)
    }

    fn all(s: &Session) -> Vec<&Line> {
        s.lines(s.first_line(), usize::MAX)
    }

    fn last(s: &Session) -> String {
        all(s).last().unwrap().content()
    }

    /// Small deterministic generator (xorshift), so a failure can be reproduced.
    fn noise(len: usize, state: &mut u64) -> Vec<u8> {
        (0..len)
            .map(|_| {
                *state ^= *state << 13;
                *state ^= *state >> 7;
                *state ^= *state << 17;
                (*state >> 24) as u8
            })
            .collect()
    }

    #[test]
    fn raw_log_is_byte_for_byte_and_readable_log_has_everything() {
        let dir = TempDir::new();
        let data = noise(5000, &mut 3);
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&dir.0, at(0)).unwrap();
        s.add(rx(&data, 0));
        s.add(rx(b"Temp=1\r\n", 500));
        s.add(event(EventKind::Tx, b"help\r\n", 1000));
        s.add(LinkEvent::info(at(1500), "Connected"));
        s.add(rx(b"no newline", 2000));
        s.stop_log();
        assert_eq!(
            std::fs::read(dir.only("bin")).unwrap(),
            [data.as_slice(), b"Temp=1\r\nno newline"].concat()
        );
        let log = std::fs::read_to_string(dir.only("log")).unwrap();
        assert!(
            log.contains("2026-01-01 12:00:00.500 RX   Temp=1\n"),
            "{log}"
        );
        assert!(log.contains("2026-01-01 12:00:01.000 SENT help"), "{log}");
        assert!(
            log.contains("2026-01-01 12:00:01.500 --   Connected"),
            "{log}"
        );
        assert!(
            log.contains("2026-01-01 12:00:02.000 RX   no newline"),
            "{log}"
        );
        assert!(log.contains("--   Logging to "), "{log}");
    }

    #[test]
    fn the_notice_is_the_latest_info_text_and_outlives_clear() {
        let mut s = Session::new(ViewMode::Auto);
        assert_eq!(s.notice(), None);
        s.add(LinkEvent::info(at(0), "Cannot open COM5"));
        s.add(rx(b"data\r\n", 10));
        assert_eq!(s.notice(), Some("Cannot open COM5"));
        s.clear();
        s.set_mode(ViewMode::Hex);
        assert_eq!(s.notice(), Some("Cannot open COM5"));
        s.add(LinkEvent::info(at(20), "Connected to COM5"));
        assert_eq!(s.notice(), Some("Connected to COM5"));
    }

    #[test]
    fn a_log_that_cannot_start_is_an_error_with_the_reason() {
        let dir = TempDir::new();
        let file = dir.0.join("file");
        std::fs::write(&file, "").unwrap();
        let mut s = Session::new(ViewMode::Auto);
        let reason = s.start_log(&file, at(0)).unwrap_err();
        assert!(reason.starts_with("Cannot write a log in "), "{reason}");
        assert_eq!(last(&s), reason);
        assert_eq!(s.start_log(&dir.0, at(0)), Ok(()));
    }

    #[test]
    fn start_and_stop_say_where_the_log_is() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        assert_eq!(s.log_path(), None);
        s.start_log(&dir.0, at(0)).unwrap();
        let base = s.log_path().unwrap().to_path_buf();
        assert_eq!(base.with_extension("bin"), dir.only("bin"));
        assert_eq!(base.with_extension("log"), dir.only("log"));
        let base = base.display().to_string();
        assert_eq!(last(&s), format!("Logging to {base}.bin and .log"));
        s.stop_log();
        assert_eq!(s.log_path(), None);
        assert_eq!(last(&s), format!("Log saved: {base}.bin and .log"));
        s.stop_log();
        assert_eq!(all(&s).len(), 2);
    }

    #[test]
    fn starting_a_second_log_reports_how_the_first_one_ended() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&dir.0, at(0)).unwrap();
        let first = s.log_path().unwrap().display().to_string();
        s.log.as_mut().unwrap().fail_writes();
        s.add(rx(b"abc\n", 0));
        s.start_log(&dir.0, at(0)).unwrap();
        let notices: Vec<String> = all(&s).iter().map(|line| line.content()).collect();
        assert!(
            notices[2].starts_with("The log may be incomplete: "),
            "{notices:?}"
        );
        let second = s.log_path().unwrap().display().to_string();
        assert_ne!(first, second);
        assert_eq!(last(&s), format!("Logging to {second}.bin and .log"));
    }

    #[test]
    fn two_logs_in_the_same_second_do_not_overwrite() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        for _ in 0..2 {
            s.start_log(&dir.0, at(0)).unwrap();
            s.stop_log();
        }
        assert_eq!(dir.files("bin").len(), 2);
        assert_eq!(dir.files("log").len(), 2);
    }

    #[test]
    fn unusable_log_folder_gives_a_notice_and_capture_continues() {
        let dir = TempDir::new();
        let file = dir.0.join("not-a-folder");
        std::fs::write(&file, "").unwrap();
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&file, at(0)).unwrap_err();
        assert_eq!(s.log_path(), None);
        assert!(
            last(&s).starts_with("Cannot write a log in "),
            "{}",
            last(&s)
        );
        s.add(rx(b"still here\n", 0));
        assert_eq!(last(&s), "still here");
    }

    #[test]
    fn a_failed_write_stops_the_log_and_capture_continues() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&dir.0, at(0)).unwrap();
        s.log.as_mut().unwrap().fail_writes();
        // Larger than the write buffer, so it goes to the file at once.
        s.add(rx(&[b'x'; 100_000], 0));
        assert_eq!(s.log_path(), None);
        assert!(last(&s).starts_with("Logging stopped: "), "{}", last(&s));
        s.add(rx(b"still here\n", 100));
        assert_eq!(last(&s), "still here");
    }

    #[test]
    fn a_failed_flush_stops_the_log() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&dir.0, at(0)).unwrap();
        s.log.as_mut().unwrap().fail_writes();
        s.add(rx(b"abc\n", 0));
        s.tick(at(2000));
        assert_eq!(s.log_path(), None);
        assert!(last(&s).starts_with("Logging stopped: "), "{}", last(&s));
    }

    #[test]
    fn stopping_a_log_that_cannot_be_completed_says_so() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&dir.0, at(0)).unwrap();
        s.log.as_mut().unwrap().fail_writes();
        s.add(rx(b"abc\n", 0));
        s.stop_log();
        assert_eq!(s.log_path(), None);
        assert!(
            last(&s).starts_with("The log may be incomplete: "),
            "{}",
            last(&s)
        );
    }

    #[test]
    fn log_keeps_everything_up_to_a_disconnect() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&dir.0, at(0)).unwrap();
        s.add(rx(b"abc", 0));
        s.add(LinkEvent::info(at(10), "Disconnected from the board"));
        s.tick(at(2010));
        assert_eq!(std::fs::read(dir.only("bin")).unwrap(), b"abc");
        let log = std::fs::read_to_string(dir.only("log")).unwrap();
        assert!(log.contains("RX   abc\n"), "{log}");
        assert!(log.contains("--   Disconnected from the board\n"), "{log}");
    }

    #[test]
    fn dropping_the_session_completes_the_log() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        s.start_log(&dir.0, at(0)).unwrap();
        s.add(rx(b"no newline", 0));
        drop(s);
        assert_eq!(std::fs::read(dir.only("bin")).unwrap(), b"no newline");
        let log = std::fs::read_to_string(dir.only("log")).unwrap();
        assert!(log.contains("RX   no newline\n"), "{log}");
    }

    #[test]
    fn changing_view_re_renders_what_was_received() {
        let mut s = Session::new(ViewMode::Text);
        s.add(rx(&[0xAA, 0x55, 0x00, 0xFF, 0x0A], 0));
        assert_eq!(all(&s)[0].kind, LineKind::Text);
        s.set_mode(ViewMode::Hex);
        assert_eq!(s.mode(), ViewMode::Hex);
        s.tick(at(1000));
        assert_eq!(all(&s).len(), 1);
        assert!(last(&s).starts_with("AA 55 00 FF 0A"), "{}", last(&s));
    }

    #[test]
    fn set_mode_and_clear_grow_the_generation() {
        let mut s = Session::new(ViewMode::Auto);
        s.add(rx(b"a\n", 0));
        let start = s.generation();
        s.set_mode(ViewMode::Auto);
        assert!(s.generation() > start);
        let switched = s.generation();
        s.clear();
        assert!(s.generation() > switched);
        assert_eq!((s.first_line(), s.end_line()), (0, 0));
        s.set_mode(ViewMode::Text);
        assert_eq!(all(&s).len(), 0);
    }

    #[test]
    fn unfinished_data_is_in_the_preview() {
        let mut s = Session::new(ViewMode::Auto);
        s.add(rx(b"cmd> ", 0));
        assert_eq!(all(&s).len(), 0);
        assert_eq!(s.preview()[0].content(), "cmd> ");
    }

    #[test]
    fn without_echo_sent_data_is_only_in_the_log() {
        let dir = TempDir::new();
        let mut s = Session::new(ViewMode::Auto);
        assert!(s.echo());
        s.set_echo(false);
        s.start_log(&dir.0, at(0)).unwrap();
        s.add(event(EventKind::Tx, b"help\r\n", 10));
        assert!(all(&s).iter().all(|l| l.kind != LineKind::Sent));
        s.stop_log();
        let log = std::fs::read_to_string(dir.only("log")).unwrap();
        assert!(log.contains("SENT help"), "{log}");
    }

    #[test]
    fn switching_echo_hides_and_shows_what_was_already_sent() {
        let mut s = Session::new(ViewMode::Auto);
        s.add(rx(b"one\n", 0));
        s.add(event(EventKind::Tx, b"help", 10));
        s.add(rx(b"two\n", 20));
        let texts = |s: &Session| -> Vec<String> { all(s).iter().map(|l| l.content()).collect() };
        assert_eq!(texts(&s), ["one", "help", "two"]);
        let generation = s.generation();
        s.set_echo(false);
        assert_eq!(texts(&s), ["one", "two"]);
        assert!(s.generation() > generation);
        s.set_mode(ViewMode::Text);
        assert_eq!(texts(&s), ["one", "two"]);
        s.set_echo(true);
        assert_eq!(texts(&s), ["one", "help", "two"]);
        // Setting what is already set must not make the screen start over.
        let generation = s.generation();
        s.set_echo(true);
        assert_eq!(s.generation(), generation);
    }

    #[test]
    fn without_echo_sending_does_not_break_a_line_being_received() {
        let mut s = Session::new(ViewMode::Auto);
        s.set_echo(false);
        s.add(rx(b"Temp=", 0));
        s.add(event(EventKind::Tx, b"x", 5));
        s.add(rx(b"24\n", 10));
        assert_eq!(last(&s), "Temp=24");
        assert_eq!(all(&s).len(), 1);
    }

    #[test]
    fn switching_view_with_a_full_history_is_quick() {
        let mut s = Session::new(ViewMode::Auto);
        let mut state = 5;
        for i in 0..MAX_HISTORY_BYTES / 400 {
            s.add(rx(&noise(400, &mut state), i as i64 * 4));
        }
        let time = std::time::Instant::now();
        s.set_mode(ViewMode::Hex);
        s.set_mode(ViewMode::Auto);
        let took = time.elapsed();
        println!("two view switches over 4 MB: {} ms", took.as_millis());
        // Generous: tests run unoptimised.
        assert!(took.as_secs() < 30, "{took:?}");
    }

    #[test]
    fn memory_is_bounded_and_line_numbers_stay_stable() {
        let mut s = Session::new(ViewMode::Auto);
        for i in 0..MAX_LINES + 10_000 {
            s.add(rx(format!("line {i}\n").as_bytes(), 0));
        }
        assert!(all(&s).len() <= MAX_LINES);
        assert!(s.first_line() > 0);
        assert_eq!(all(&s)[0].content(), format!("line {}", s.first_line()));
        assert_eq!(s.end_line(), (MAX_LINES + 10_000) as u64);
        for _ in 0..100 {
            s.add(rx(&[0; 100_000], 0));
        }
        assert!(s.history_bytes <= MAX_HISTORY_BYTES);
    }

    #[test]
    fn history_is_bounded_in_events() {
        let mut s = Session::new(ViewMode::Auto);
        for _ in 0..MAX_HISTORY_EVENTS + 10 {
            s.add(rx(b"", 0));
        }
        assert_eq!(s.history.len(), MAX_HISTORY_EVENTS);
    }

    #[test]
    fn lines_outside_the_range_are_skipped() {
        let mut s = Session::new(ViewMode::Auto);
        for i in 0..MAX_LINES + 1 {
            s.add(LinkEvent::info(at(0), &i.to_string()));
        }
        let (first, end) = (s.first_line(), s.end_line());
        assert_eq!((first, end), (5000, MAX_LINES as u64 + 1));
        let texts = |from, count| -> Vec<String> {
            s.lines(from, count).iter().map(|l| l.content()).collect()
        };
        assert_eq!(texts(first - 2, 4), ["5000", "5001"]);
        assert_eq!(texts(0, 10), [""; 0]);
        assert_eq!(texts(end - 1, 10), ["50000"]);
        assert_eq!(texts(end, 10), [""; 0]);
        assert_eq!(texts(u64::MAX, usize::MAX), [""; 0]);
        assert_eq!(texts(first, 0), [""; 0]);
    }
}
