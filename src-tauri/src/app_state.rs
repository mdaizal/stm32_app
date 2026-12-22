//! The session and the connection behind the window. Needs no window, so it is tested without one.

use std::path::Path;
use std::time::{Duration, Instant};

use chrono::Local;
use serde::Serialize;
use stm32_core::baud_probe::ProbeOutcome;
use stm32_core::demo_link::{DEMO_PORT, DemoButton, DemoLink};
use stm32_core::hex_input;
use stm32_core::link::{Link, LinkSettings, SerialFormat};
use stm32_core::link_worker::{LinkWorker, Timing};
use stm32_core::model::{Line, LineKind, Time, ViewMode};
use stm32_core::port_finder::{self, PortInfo};
use stm32_core::serial_link::SerialLink;
use stm32_core::session::Session;

/// Snapshots reach the screen no closer together than this.
const SNAPSHOT_EVERY: Duration = Duration::from_millis(50);
/// Bounded, so that a flood of data cannot hold the lock for long.
const EVENTS_PER_PUMP: usize = 2000;
const NO_PORT: &str = "Choose a port first";

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LineView {
    pub time: String,
    pub kind: LineKind,
    pub content: String,
}

#[derive(Debug, Serialize)]
pub struct LinesReply {
    pub generation: u64,
    /// The number of `lines[0]`.
    pub first: u64,
    pub lines: Vec<LineView>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct BestSpeed {
    pub baud: u32,
    /// How much of what arrived was readable.
    pub percent: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeView {
    pub best: Option<BestSpeed>,
    pub bytes_seen: usize,
    /// The speed in use.
    pub current: u32,
}

/// Everything the screen shows apart from the lines themselves.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub port: Option<String>,
    pub baud: u32,
    pub format: String,
    pub connected: bool,
    pub received: u64,
    pub view: ViewMode,
    pub log_path: Option<String>,
    pub generation: u64,
    pub first_line: u64,
    pub end_line: u64,
    pub preview: Vec<LineView>,
    pub presses: u64,
    /// Newest first. `None` in an emitted snapshot when unchanged.
    pub press_times: Option<Vec<String>>,
    pub probe_status: Option<String>,
    pub probe_outcome: Option<ProbeView>,
    /// The text of the latest info line.
    pub notice: Option<String>,
}

/// Differs whenever the press history does.
type PressKey = (u64, Option<Time>);

struct Emitted {
    at: Instant,
    /// The snapshot without the press times. `None` once forgotten, so that the next is full.
    state: Option<(Snapshot, PressKey)>,
}

pub struct AppState {
    session: Session,
    worker: Option<LinkWorker>,
    /// Speed and format to connect with; once there is a worker, its settings count.
    baud: u32,
    format: SerialFormat,
    button: DemoButton,
    /// The result of a speed check that the screen has not cleared yet.
    probe: Option<ProbeOutcome>,
    emitted: Option<Emitted>,
    /// Set by `shutdown`; nothing connects afterwards.
    closed: bool,
}

/// The serial ports, and the pretend board last.
pub fn list_ports() -> Vec<PortInfo> {
    let mut ports = port_finder::find();
    ports.push(PortInfo {
        name: DEMO_PORT.into(),
        description: "simulated board".into(),
        id: None,
        is_st_link: false,
    });
    ports
}

impl AppState {
    pub fn new() -> Self {
        Self {
            session: Session::new(ViewMode::Auto),
            worker: None,
            baud: 115_200,
            format: SerialFormat::default(),
            button: DemoButton::default(),
            probe: None,
            emitted: None,
            closed: false,
        }
    }

    /// Connects to the obvious port, if there is one and none has been chosen.
    pub fn auto_connect(&mut self, ports: &[PortInfo]) {
        if self.worker.is_none()
            && let Some(port) = port_finder::auto_choice(ports)
        {
            self.connect(&port.name);
        }
    }

    pub fn connect(&mut self, port: &str) {
        if self.closed {
            return;
        }
        // A speed check says nothing about another port. The worker drops its own.
        self.probe = None;
        if let Some(worker) = &self.worker {
            worker.set_port(port.into());
            return;
        }
        let button = self.button.clone();
        let settings = LinkSettings {
            port: port.into(),
            baud: self.baud,
            format: self.format,
        };
        self.worker = Some(LinkWorker::start(
            settings,
            move |settings| {
                Ok(if settings.port == DEMO_PORT {
                    Box::new(DemoLink::new(settings.baud, button.clone())) as Box<dyn Link>
                } else {
                    Box::new(SerialLink::open(settings)?)
                })
            },
            port_finder::find,
            Timing::default(),
        ));
    }

    pub fn set_baud(&mut self, baud: u32) -> Result<(), String> {
        if baud == 0 {
            return Err(format!("'{baud}' is not a valid speed"));
        }
        match &self.worker {
            Some(worker) => worker.set_baud(baud),
            None => self.baud = baud,
        }
        Ok(())
    }

    pub fn set_format(&mut self, format: &str) -> Result<(), String> {
        let parsed = SerialFormat::parse(format)
            .ok_or_else(|| format!("'{format}' is not a valid format, use one like 8N1 or 8E1"))?;
        match &self.worker {
            Some(worker) => worker.set_format(parsed),
            None => self.format = parsed,
        }
        Ok(())
    }

    pub fn start_probe(&mut self) -> Result<(), String> {
        self.connected_worker("Not connected, so the speed cannot be checked")?
            .start_probe();
        self.probe = None;
        Ok(())
    }

    pub fn clear_probe_outcome(&mut self) {
        self.probe = None;
    }

    pub fn send_text(&self, text: &str, ending: &str) -> Result<(), String> {
        let ending = match ending {
            "crlf" => "\r\n",
            "lf" => "\n",
            "cr" => "\r",
            "none" => "",
            _ => {
                return Err(format!(
                    "'{ending}' is not a line ending, use crlf, lf, cr or none"
                ));
            }
        };
        self.send([text, ending].concat().into_bytes())
    }

    pub fn send_hex(&self, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Ok(());
        }
        let bytes = hex_input::parse(text).ok_or("Not valid hex. Write bytes like: AA 55 0D")?;
        self.send(bytes)
    }

    fn send(&self, data: Vec<u8>) -> Result<(), String> {
        if data.is_empty() {
            return Ok(());
        }
        self.connected_worker("Not connected, so this was not sent")?
            .send(data);
        Ok(())
    }

    /// The connection may still be lost before the worker acts. It then says so itself.
    fn connected_worker(&self, otherwise: &str) -> Result<&LinkWorker, String> {
        let worker = self.worker.as_ref().ok_or(NO_PORT)?;
        if worker.is_connected() {
            Ok(worker)
        } else {
            Err(otherwise.into())
        }
    }

    pub fn set_view(&mut self, mode: &str) -> Result<(), String> {
        let mode = match mode {
            "auto" => ViewMode::Auto,
            "text" => ViewMode::Text,
            "hex" => ViewMode::Hex,
            _ => return Err(format!("'{mode}' is not a view, use auto, text or hex")),
        };
        self.session.set_mode(mode);
        Ok(())
    }

    pub fn clear(&mut self) {
        self.session.clear();
    }

    pub fn start_log(&mut self, folder: &Path) -> Result<(), String> {
        // Nothing would complete it.
        if self.closed {
            return Err("The app is closing".into());
        }
        self.session.start_log(folder, Local::now())
    }

    pub fn stop_log(&mut self) {
        self.session.stop_log();
    }

    pub fn reset_presses(&mut self) {
        self.session.presses_mut().reset();
    }

    pub fn demo_press(&self) {
        self.button.press();
    }

    /// The lines from `first` to `first + count - 1`, as far as they exist.
    pub fn get_lines(&self, first: u64, count: usize) -> LinesReply {
        LinesReply {
            generation: self.session.generation(),
            first: first
                .max(self.session.first_line())
                .min(self.session.end_line()),
            lines: self
                .session
                .lines(first, count)
                .into_iter()
                .map(view)
                .collect(),
        }
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            press_times: Some(self.press_times()),
            ..self.snapshot_without_times()
        }
    }

    /// A full snapshot for the screen to start from. The pump forgets what it last emitted, so
    /// a full one follows as an event, and a reply that was out of date does not stay.
    pub fn get_snapshot(&mut self) -> Snapshot {
        if let Some(emitted) = &mut self.emitted {
            emitted.state = None;
        }
        self.snapshot()
    }

    /// Takes in what the connection has received. Returns a snapshot if something changed and
    /// the last one was long enough ago.
    pub fn pump(&mut self, now: Instant) -> Option<Snapshot> {
        self.drain(EVENTS_PER_PUMP);
        self.session.tick(Local::now());
        if let Some(outcome) = self
            .worker
            .as_ref()
            .and_then(LinkWorker::take_probe_outcome)
        {
            self.probe = Some(outcome);
        }

        if let Some(last) = &self.emitted
            && now.saturating_duration_since(last.at) < SNAPSHOT_EVERY
        {
            return None;
        }
        let mut snapshot = self.snapshot_without_times();
        let presses = self.press_key();
        let last = self.emitted.as_ref().and_then(|e| e.state.as_ref());
        let presses_changed = last.is_none_or(|(_, last)| *last != presses);
        if !presses_changed && last.is_some_and(|(last, _)| *last == snapshot) {
            return None;
        }
        self.emitted = Some(Emitted {
            at: now,
            state: Some((snapshot.clone(), presses)),
        });
        snapshot.press_times = presses_changed.then(|| self.press_times());
        Some(snapshot)
    }

    /// Closes the port and completes the log. The process may end without running destructors,
    /// so this has to be called first. Calling it again does nothing.
    pub fn shutdown(&mut self) {
        self.closed = true;
        if let Some(worker) = &mut self.worker {
            worker.stop();
        }
        // What had been received still belongs in the log.
        self.drain(usize::MAX);
        self.session.stop_log();
    }

    fn drain(&mut self, limit: usize) {
        let Some(worker) = &self.worker else {
            return;
        };
        for event in std::iter::from_fn(|| worker.try_read()).take(limit) {
            self.session.add(event);
        }
    }

    fn snapshot_without_times(&self) -> Snapshot {
        let settings = self.worker.as_ref().map(LinkWorker::settings);
        let (baud, format) = settings
            .as_ref()
            .map_or((self.baud, self.format), |s| (s.baud, s.format));
        let worker = self.worker.as_ref();
        Snapshot {
            port: settings.map(|s| s.port),
            baud,
            format: format.to_string(),
            connected: worker.is_some_and(LinkWorker::is_connected),
            received: worker.map_or(0, LinkWorker::bytes_received),
            view: self.session.mode(),
            log_path: self.session.log_path().map(|p| p.display().to_string()),
            generation: self.session.generation(),
            first_line: self.session.first_line(),
            end_line: self.session.end_line(),
            preview: self.session.preview().iter().map(view).collect(),
            presses: self.session.presses().count(),
            press_times: None,
            probe_status: worker.and_then(LinkWorker::probe_status),
            probe_outcome: self.probe.map(|outcome| ProbeView {
                best: outcome.best.map(|(baud, readable)| BestSpeed {
                    baud,
                    percent: (readable * 100.0).round() as u8,
                }),
                bytes_seen: outcome.bytes_seen,
                current: baud,
            }),
            notice: self.session.notice().map(Into::into),
        }
    }

    fn press_key(&self) -> PressKey {
        let presses = self.session.presses();
        (presses.count(), presses.history().next().copied())
    }

    fn press_times(&self) -> Vec<String> {
        self.session.presses().history().map(clock).collect()
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

fn view(line: &Line) -> LineView {
    LineView {
        time: clock(&line.time),
        kind: line.kind,
        content: line.content(),
    }
}

fn clock(time: &Time) -> String {
    time.format("%H:%M:%S%.3f").to_string()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use stm32_core::model::{LineKind, LinkEvent};

    use super::*;

    /// A fresh folder, removed when the test ends.
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            static NEXT: AtomicU32 = AtomicU32::new(0);
            let n = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!("stm32-app-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn only(&self, extension: &str) -> PathBuf {
            let mut files: Vec<PathBuf> = std::fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .filter(|path| path.extension().is_some_and(|e| e == extension))
                .collect();
            assert_eq!(files.len(), 1, "{extension} files: {files:?}");
            files.remove(0)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn pump_until(app: &mut AppState, what: &str, done: impl Fn(&AppState) -> bool) {
        let start = Instant::now();
        loop {
            app.pump(Instant::now());
            if done(app) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "no {what}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn lines(app: &AppState) -> Vec<LineView> {
        app.get_lines(0, usize::MAX).lines
    }

    fn shows(app: &AppState, part: &str) -> bool {
        lines(app).iter().any(|line| line.content.contains(part))
    }

    fn demo() -> AppState {
        let mut app = AppState::new();
        app.connect(DEMO_PORT);
        pump_until(&mut app, "connection", |a| a.snapshot().connected);
        app
    }

    #[test]
    fn demo_press_reaches_the_snapshot() {
        let mut app = demo();
        app.demo_press();
        pump_until(&mut app, "press", |a| a.snapshot().presses == 1);
        let times = app.snapshot().press_times.unwrap();
        assert_eq!(times.len(), 1);
        app.reset_presses();
        assert_eq!(app.snapshot().presses, 0);
        assert_eq!(app.snapshot().press_times, Some(vec![]));
    }

    #[test]
    fn send_text_adds_the_ending() {
        let mut app = demo();
        for (ending, sent) in [
            ("crlf", "x\r\n"),
            ("lf", "x\n"),
            ("cr", "x\r"),
            ("none", "x"),
        ] {
            app.clear();
            app.send_text("x", ending).unwrap();
            let expected = stm32_core::byte_text::text(sent.as_bytes());
            pump_until(&mut app, ending, |a| {
                lines(a)
                    .iter()
                    .any(|l| l.kind == LineKind::Sent && l.content == expected)
            });
        }
        assert_eq!(
            app.send_text("x", "tab"),
            Err("'tab' is not a line ending, use crlf, lf, cr or none".into())
        );
    }

    #[test]
    fn bad_hex_is_an_error() {
        let mut app = demo();
        assert_eq!(
            app.send_hex("AA 5"),
            Err("Not valid hex. Write bytes like: AA 55 0D".into())
        );
        app.send_hex("AA 55").unwrap();
        pump_until(&mut app, "sent line", |a| {
            lines(a).iter().any(|l| l.kind == LineKind::Sent)
        });
    }

    #[test]
    fn sending_without_a_port_is_an_error() {
        let mut app = AppState::new();
        let no_port = Err("Choose a port first".into());
        assert_eq!(app.send_text("x", "crlf"), no_port);
        assert_eq!(app.send_hex("AA"), no_port);
        assert_eq!(app.start_probe(), no_port);
        // Nothing to send is not an error, as in the console app.
        assert_eq!(app.send_text("", "none"), Ok(()));
        assert_eq!(app.send_hex(""), Ok(()));
    }

    #[test]
    fn sending_and_checking_while_not_connected_are_errors() {
        let mut app = AppState::new();
        app.connect("/nonexistent/port");
        let not_sent = Err("Not connected, so this was not sent".into());
        assert_eq!(app.send_text("x", "crlf"), not_sent);
        assert_eq!(app.send_hex("AA"), not_sent);
        assert_eq!(app.send_text("", "none"), Ok(()));
        assert_eq!(
            app.start_probe(),
            Err("Not connected, so the speed cannot be checked".into())
        );
    }

    #[test]
    fn a_log_that_cannot_start_is_an_error() {
        let dir = TempDir::new();
        let file = dir.0.join("file");
        std::fs::write(&file, "").unwrap();
        let mut app = AppState::new();
        let reason = app.start_log(&file).unwrap_err();
        assert!(reason.starts_with("Cannot write a log in "), "{reason}");
        assert_eq!(app.snapshot().notice, Some(reason));
        assert_eq!(app.start_log(&dir.0), Ok(()));
    }

    #[test]
    fn the_snapshot_says_why_a_port_does_not_open() {
        let mut app = AppState::new();
        assert_eq!(app.snapshot().notice, None);
        app.connect("/nonexistent/port");
        pump_until(&mut app, "notice", |a| {
            a.snapshot()
                .notice
                .is_some_and(|n| n.starts_with("Cannot open /nonexistent/port"))
        });
    }

    #[test]
    fn shutdown_finishes_the_log() {
        let dir = TempDir::new();
        let mut app = AppState::new();
        app.start_log(&dir.0).unwrap();
        app.session.add(LinkEvent {
            time: chrono::Local::now(),
            kind: stm32_core::model::EventKind::Rx,
            data: b"first\r\nunfinished".to_vec(),
        });
        app.shutdown();
        assert_eq!(app.snapshot().log_path, None);
        assert_eq!(
            std::fs::read(dir.only("bin")).unwrap(),
            b"first\r\nunfinished"
        );
        let log = std::fs::read_to_string(dir.only("log")).unwrap();
        assert!(log.contains("RX   unfinished\n"), "{log}");
        app.shutdown();
        assert_eq!(std::fs::read_to_string(dir.only("log")).unwrap(), log);
    }

    #[test]
    fn shutdown_logs_what_the_worker_had_received_and_stays_closed() {
        let dir = TempDir::new();
        let mut app = AppState::new();
        app.start_log(&dir.0).unwrap();
        app.connect(DEMO_PORT);
        // Not pumped: all of it is still waiting in the worker. More than one message.
        let start = Instant::now();
        while app.snapshot().received <= 150 {
            assert!(start.elapsed() < Duration::from_secs(10));
            thread::sleep(Duration::from_millis(5));
        }
        app.shutdown();
        let logged = std::fs::read(dir.only("bin")).unwrap();
        assert_eq!(logged.len() as u64, app.snapshot().received);
        app.connect(DEMO_PORT);
        assert!(!app.snapshot().connected);
    }

    #[test]
    fn no_log_starts_after_shutdown() {
        let dir = TempDir::new();
        let mut app = AppState::new();
        app.shutdown();
        assert!(app.start_log(&dir.0).is_err());
        assert_eq!(app.snapshot().log_path, None);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn get_lines_gives_only_the_part_of_the_asked_range_that_exists() {
        let mut app = AppState::new();
        for i in 0..=stm32_core::session::MAX_LINES {
            app.session.add(LinkEvent {
                time: chrono::Local::now(),
                kind: stm32_core::model::EventKind::Rx,
                data: format!("{i}\n").into_bytes(),
            });
        }
        assert_eq!(app.snapshot().first_line, 5000);
        assert!(app.get_lines(0, 100).lines.is_empty());
        let reply = app.get_lines(4990, 20);
        assert_eq!((reply.first, reply.lines.len()), (5000, 10));
        assert_eq!(reply.lines[0].content, "5000");
        assert_eq!(reply.lines[9].content, "5009");
    }

    /// Waits for a speed check to start, without taking in anything.
    fn wait_for_check(app: &AppState, running: bool) {
        let start = Instant::now();
        while app.snapshot().probe_status.is_some() != running {
            assert!(start.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// The demo board with a finished speed check whose result the pump has not taken.
    fn demo_with_a_waiting_result() -> AppState {
        let mut app = demo();
        app.start_probe().unwrap();
        wait_for_check(&app, true);
        wait_for_check(&app, false);
        // The result is stored just after the status is cleared.
        thread::sleep(Duration::from_millis(200));
        app
    }

    fn pump_on_another_port(app: &mut AppState) {
        app.connect("/nonexistent/port");
        pump_until(app, "failure", |a| {
            shows(a, "Cannot open /nonexistent/port")
        });
    }

    #[test]
    fn a_new_speed_check_discards_a_result_not_yet_taken() {
        let mut app = demo_with_a_waiting_result();
        app.start_probe().unwrap();
        app.pump(Instant::now());
        assert_eq!(app.snapshot().probe_outcome, None);
    }

    #[test]
    fn another_port_discards_a_result_not_yet_taken() {
        let mut app = demo_with_a_waiting_result();
        pump_on_another_port(&mut app);
        assert_eq!(app.snapshot().probe_outcome, None);
    }

    #[test]
    fn another_port_discards_the_result_of_a_running_check() {
        let mut app = demo();
        app.start_probe().unwrap();
        wait_for_check(&app, true);
        pump_on_another_port(&mut app);
        assert_eq!(app.snapshot().probe_outcome, None);
    }

    #[test]
    fn another_port_clears_the_result_on_screen() {
        let mut app = demo_with_a_waiting_result();
        app.pump(Instant::now());
        assert!(app.snapshot().probe_outcome.is_some());
        app.connect("/nonexistent/port");
        assert_eq!(app.snapshot().probe_outcome, None);
    }

    #[test]
    fn connects_by_itself_only_to_a_clear_choice_and_never_over_the_users() {
        let port = |name: &str| PortInfo {
            name: name.into(),
            description: String::new(),
            id: None,
            is_st_link: false,
        };
        let mut app = AppState::new();
        app.auto_connect(&[]);
        app.auto_connect(&[port("/nonexistent/a"), port("/nonexistent/b")]);
        assert_eq!(app.snapshot().port, None);
        app.auto_connect(&[port("/nonexistent/a")]);
        assert_eq!(app.snapshot().port.as_deref(), Some("/nonexistent/a"));
        app.auto_connect(&[port("/nonexistent/b")]);
        pump_until(&mut app, "failure", |a| {
            shows(a, "Cannot open /nonexistent/a")
        });
        assert_eq!(app.snapshot().port.as_deref(), Some("/nonexistent/a"));
    }

    #[test]
    fn switching_between_demo_and_a_real_port() {
        let mut app = demo();
        app.connect("/nonexistent/port");
        pump_until(&mut app, "failure", |a| {
            shows(a, "Cannot open /nonexistent/port")
        });
        assert!(!app.snapshot().connected);
        app.connect(DEMO_PORT);
        pump_until(&mut app, "demo again", |a| a.snapshot().connected);
        assert_eq!(app.snapshot().port.as_deref(), Some(DEMO_PORT));
    }

    #[test]
    fn speed_and_format_chosen_before_connecting_are_used() {
        let mut app = AppState::new();
        app.set_baud(9600).unwrap();
        app.set_format("7e2").unwrap();
        let snapshot = app.snapshot();
        assert_eq!((snapshot.baud, snapshot.format.as_str()), (9600, "7E2"));
        app.connect(DEMO_PORT);
        pump_until(&mut app, "notice", |a| {
            shows(a, "Connected to DEMO at 9600 7E2")
        });
    }

    #[test]
    fn bad_values_are_errors() {
        let mut app = AppState::new();
        assert_eq!(app.set_baud(0), Err("'0' is not a valid speed".into()));
        assert_eq!(
            app.set_format("9N1"),
            Err("'9N1' is not a valid format, use one like 8N1 or 8E1".into())
        );
        assert_eq!(
            app.set_view("raw"),
            Err("'raw' is not a view, use auto, text or hex".into())
        );
        app.set_view("hex").unwrap();
        assert_eq!(app.snapshot().view, ViewMode::Hex);
    }

    #[test]
    fn snapshots_are_throttled_and_carry_press_times_only_when_changed() {
        let mut app = AppState::new();
        let t = Instant::now();
        let ms = Duration::from_millis;
        assert_eq!(app.pump(t).unwrap().press_times, Some(vec![]));
        assert_eq!(app.pump(t + ms(100)), None);
        app.set_baud(9600).unwrap();
        assert_eq!(app.pump(t + ms(110)).unwrap().press_times, None);
        app.set_baud(4800).unwrap();
        assert_eq!(app.pump(t + ms(159)), None);
        assert_eq!(app.pump(t + ms(160)).unwrap().baud, 4800);
        app.session.add(LinkEvent {
            time: chrono::Local::now(),
            kind: stm32_core::model::EventKind::Rx,
            data: b"BUTTON_PRESSED\r\n".to_vec(),
        });
        assert_eq!(app.pump(t + ms(300)).unwrap().press_times.unwrap().len(), 1);
    }

    #[test]
    fn get_snapshot_makes_the_next_pump_emit_a_full_snapshot_once() {
        let mut app = AppState::new();
        let t = Instant::now();
        let ms = Duration::from_millis;
        app.pump(t).unwrap();
        assert_eq!(app.pump(t + ms(100)), None);
        let reply = app.get_snapshot();
        // Still no closer to the last one than the limit.
        assert_eq!(app.pump(t + ms(49)), None);
        assert_eq!(app.pump(t + ms(200)), Some(reply));
        assert_eq!(app.pump(t + ms(300)), None);
    }

    #[test]
    fn the_speed_check_result_stays_until_cleared() {
        let mut app = demo();
        app.start_probe().unwrap();
        pump_until(&mut app, "result", |a| a.snapshot().probe_outcome.is_some());
        app.pump(Instant::now() + Duration::from_secs(1));
        let outcome = app.snapshot().probe_outcome.unwrap();
        assert_eq!(outcome.current, 115_200);
        assert_eq!(outcome.best.map(|b| b.baud), Some(115_200));
        app.clear_probe_outcome();
        assert_eq!(app.snapshot().probe_outcome, None);
    }

    #[test]
    fn json_has_the_names_the_screen_reads() {
        let mut app = demo();
        app.demo_press();
        pump_until(&mut app, "press", |a| a.snapshot().presses == 1);
        let json = serde_json::to_value(app.snapshot()).unwrap();
        let mut keys: Vec<&str> = json
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            [
                "baud",
                "connected",
                "endLine",
                "firstLine",
                "format",
                "generation",
                "logPath",
                "notice",
                "port",
                "pressTimes",
                "presses",
                "preview",
                "probeOutcome",
                "probeStatus",
                "received",
                "view"
            ]
        );
        assert_eq!(json["view"], "auto");
        let time = json["pressTimes"][0].as_str().unwrap();
        chrono::NaiveTime::parse_from_str(time, "%H:%M:%S%.3f").unwrap();
        assert_eq!(time.len(), "12:00:00.000".len());

        let lines = serde_json::to_value(app.get_lines(0, 1)).unwrap();
        assert_eq!(lines["generation"], 0);
        assert_eq!(lines["first"], 0);
        assert_eq!(lines["lines"][0]["kind"], "info");
        assert!(lines["lines"][0]["time"].is_string());
        assert!(lines["lines"][0]["content"].is_string());

        let outcome = ProbeView {
            best: Some(BestSpeed {
                baud: 9600,
                percent: 97,
            }),
            bytes_seen: 5,
            current: 115_200,
        };
        assert_eq!(
            serde_json::to_value(outcome).unwrap(),
            serde_json::json!({"best": {"baud": 9600, "percent": 97}, "bytesSeen": 5, "current": 115_200})
        );
        assert_eq!(
            serde_json::to_value(list_ports())
                .unwrap()
                .as_array()
                .unwrap()
                .last()
                .unwrap(),
            &serde_json::json!({"name": "DEMO", "description": "simulated board", "id": null, "isStLink": false})
        );
    }
}
