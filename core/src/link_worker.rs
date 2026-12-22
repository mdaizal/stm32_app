//! Owns the connection on its own thread: opens it, reads it, and reopens it after it is lost.
//! Everything that happens comes out as events, read with [`LinkWorker::try_read`].

use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use chrono::Local;

use crate::baud_probe::{self, COMMON_RATES, ProbeOutcome, ProbeSample};
use crate::link::{Link, LinkSettings, SerialFormat};
use crate::model::{EventKind, LinkEvent};
use crate::port_finder::PortInfo;

/// A driver stuck in a call must not keep the app from closing.
const STOP_WAIT: Duration = Duration::from_millis(2900);

#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// Between attempts to open the port.
    pub retry: Duration,
    /// How long a speed check listens at each speed.
    pub probe_time: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            retry: Duration::from_secs(1),
            probe_time: Duration::from_millis(1500),
        }
    }
}

enum Command {
    Send(Vec<u8>),
    SetPort(String),
    SetBaud(u32),
    SetFormat(SerialFormat),
    /// With the number of the speed check.
    Probe(u64),
    Stop,
}

/// Where a speed check leaves its result.
#[derive(Default)]
struct ProbeSlot {
    /// The number of the newest check that is still wanted. Any other one stops.
    wanted: u64,
    outcome: Option<ProbeOutcome>,
}

/// Written by the worker thread, read by the owner.
struct Shared {
    settings: Mutex<LinkSettings>,
    connected: AtomicBool,
    received: AtomicU64,
    probe_status: Mutex<Option<String>>,
    probe_outcome: Mutex<ProbeSlot>,
    stop: AtomicBool,
}

pub struct LinkWorker {
    commands: Sender<Command>,
    events: Receiver<LinkEvent>,
    shared: Arc<Shared>,
    /// Closes when the thread ends.
    done: Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl LinkWorker {
    pub fn start(
        settings: LinkSettings,
        open: impl FnMut(&LinkSettings) -> io::Result<Box<dyn Link>> + Send + 'static,
        find_ports: impl FnMut() -> Vec<PortInfo> + Send + 'static,
        timing: Timing,
    ) -> Self {
        let (commands, command_queue) = mpsc::channel();
        let (event_queue, events) = mpsc::channel();
        let (running, done) = mpsc::channel::<()>();
        let shared = Arc::new(Shared {
            settings: Mutex::new(settings.clone()),
            connected: AtomicBool::new(false),
            received: AtomicU64::new(0),
            probe_status: Mutex::new(None),
            probe_outcome: Mutex::default(),
            stop: AtomicBool::new(false),
        });
        let worker = Worker {
            open: Box::new(open),
            find_ports: Box::new(find_ports),
            timing,
            commands: command_queue,
            events: event_queue,
            shared: shared.clone(),
            settings,
            link: None,
            device_id: None,
            last_notice: None,
            waiting_after_loss: false,
            just_lost: false,
        };
        let thread = thread::Builder::new()
            .name("serial link".into())
            .spawn(move || {
                let _running = running;
                worker.run();
            })
            .expect("cannot start the serial link thread");
        Self {
            commands,
            events,
            shared,
            done,
            thread: Some(thread),
        }
    }

    /// The next thing that happened, without waiting.
    pub fn try_read(&self) -> Option<LinkEvent> {
        self.events.try_recv().ok()
    }

    pub fn send(&self, data: Vec<u8>) {
        self.command(Command::Send(data));
    }

    /// A running speed check is cancelled, and the result of a finished one is dropped: it was
    /// another port's.
    pub fn set_port(&self, port: String) {
        self.discard_probe_outcome();
        self.command(Command::SetPort(port));
    }

    /// A running speed check is cancelled.
    pub fn set_baud(&self, baud: u32) {
        self.cancel_probe();
        self.command(Command::SetBaud(baud));
    }

    /// A running speed check is cancelled.
    pub fn set_format(&self, format: SerialFormat) {
        self.cancel_probe();
        self.command(Command::SetFormat(format));
    }

    /// A running speed check is cancelled, and the result of a finished one is dropped.
    pub fn start_probe(&self) {
        let number = self.discard_probe_outcome();
        self.command(Command::Probe(number));
    }

    pub fn settings(&self) -> LinkSettings {
        lock(&self.shared.settings).clone()
    }

    pub fn is_connected(&self) -> bool {
        self.shared.connected.load(Relaxed)
    }

    pub fn bytes_received(&self) -> u64 {
        self.shared.received.load(Relaxed)
    }

    /// Set while a speed check runs.
    pub fn probe_status(&self) -> Option<String> {
        lock(&self.shared.probe_status).clone()
    }

    /// The result of the last speed check, once.
    pub fn take_probe_outcome(&self) -> Option<ProbeOutcome> {
        lock(&self.shared.probe_outcome).outcome.take()
    }

    /// Call before sending the command that replaces the check, so that the worker comes to it
    /// soon.
    fn cancel_probe(&self) {
        lock(&self.shared.probe_outcome).wanted += 1;
    }

    /// Returns the number for the next speed check.
    fn discard_probe_outcome(&self) -> u64 {
        let mut slot = lock(&self.shared.probe_outcome);
        slot.outcome = None;
        slot.wanted += 1;
        slot.wanted
    }

    /// Stops the thread and closes the port, waiting a limited time. What happened before can
    /// still be read.
    pub fn stop(&mut self) {
        let Some(thread) = self.thread.take() else {
            return;
        };
        self.shared.stop.store(true, Relaxed);
        self.command(Command::Stop);
        if self.done.recv_timeout(STOP_WAIT) == Err(RecvTimeoutError::Disconnected) {
            let _ = thread.join();
        }
    }

    fn command(&self, command: Command) {
        // Fails only if the thread is gone, and then there is nothing to tell.
        let _ = self.commands.send(command);
    }
}

impl Drop for LinkWorker {
    fn drop(&mut self) {
        self.stop();
    }
}

type Open = Box<dyn FnMut(&LinkSettings) -> io::Result<Box<dyn Link>> + Send>;

/// The state of the worker thread.
struct Worker {
    open: Open,
    find_ports: Box<dyn FnMut() -> Vec<PortInfo> + Send>,
    timing: Timing,
    commands: Receiver<Command>,
    events: Sender<LinkEvent>,
    shared: Arc<Shared>,
    settings: LinkSettings,
    link: Option<Box<dyn Link>>,
    /// Identifies the device behind the port, to find it again under another name.
    device_id: Option<String>,
    last_notice: Option<String>,
    waiting_after_loss: bool,
    /// Wait before reopening, so that a port that opens and then fails cannot flood the user.
    just_lost: bool,
}

impl Worker {
    fn run(mut self) {
        let mut buffer = [0; 4096];
        while !self.stopping() {
            // While disconnected, wait on the command queue so that a port change acts at once.
            if self.link.is_none() && (std::mem::take(&mut self.just_lost) || !self.try_open()) {
                if let Ok(command) = self.commands.recv_timeout(self.timing.retry) {
                    self.handle(command);
                }
                continue;
            }
            while !self.stopping() {
                let Ok(command) = self.commands.try_recv() else {
                    break;
                };
                self.handle(command);
            }
            let Some(link) = &mut self.link else {
                continue;
            };
            match link.read(&mut buffer) {
                Ok(0) => {}
                Ok(n) => {
                    self.shared.received.fetch_add(n as u64, Relaxed);
                    self.post(EventKind::Rx, buffer[..n].to_vec());
                }
                Err(e) => self.lose(&e),
            }
        }
        self.close();
    }

    fn handle(&mut self, command: Command) {
        match command {
            Command::Send(data) => self.send(data),
            Command::SetPort(port) => {
                self.settings.port = port;
                self.device_id = None;
                self.reopen();
            }
            Command::SetFormat(format) => {
                self.settings.format = format;
                self.reopen();
            }
            Command::SetBaud(baud) => self.set_baud(baud),
            Command::Probe(number) => self.probe(number),
            Command::Stop => {}
        }
    }

    /// Closes the link so that it is opened again with the current settings.
    fn reopen(&mut self) {
        self.close();
        self.publish_settings();
        self.last_notice = None;
        self.waiting_after_loss = false;
        self.just_lost = false;
    }

    fn send(&mut self, data: Vec<u8>) {
        let Some(link) = &mut self.link else {
            self.info("Not connected, so this was not sent");
            return;
        };
        match link.write(&data) {
            Ok(()) => self.post(EventKind::Tx, data),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => self.info("Sending timed out"),
            Err(e) => self.lose(&e),
        }
    }

    fn set_baud(&mut self, baud: u32) {
        let old = self.settings.baud;
        let accepted = baud > 0
            && self
                .link
                .as_mut()
                .is_none_or(|link| link.set_baud(baud).is_ok());
        if accepted {
            self.settings.baud = baud;
            self.publish_settings();
            // What was read at the old speed may be garbage with no line ending.
            self.stream_start(&format!("Speed is now {baud}"));
            return;
        }
        self.info(&format!(
            "This port does not support {baud}, staying at {old}"
        ));
        if let Some(Err(e)) = self.link.as_mut().map(|link| link.set_baud(old)) {
            self.lose(&e);
        }
    }

    fn try_open(&mut self) -> bool {
        let ports = (self.find_ports)();
        let mut current = ports.iter().find(|p| p.name == self.settings.port);
        if let Some(id) = &self.device_id {
            let mut same = ports.iter().filter(|p| p.id.as_ref() == Some(id));
            match (same.next(), same.next()) {
                (Some(moved), None) if current.is_none() => {
                    current = Some(moved);
                    self.settings.port = moved.name.clone();
                    self.publish_settings();
                }
                (Some(_), Some(_)) => self.device_id = None,
                _ => {}
            }
        }
        match (self.open)(&self.settings) {
            Ok(link) => {
                self.link = Some(link);
                // An id that another port shares does not tell the devices apart.
                if let Some(current) = current {
                    let alone = ports.iter().filter(|p| p.id == current.id).count() == 1;
                    self.device_id = current.id.clone().filter(|_| alone);
                }
                self.shared.connected.store(true, Relaxed);
                self.last_notice = None;
                self.waiting_after_loss = false;
                let LinkSettings { port, baud, format } = &self.settings;
                let notice = format!("Connected to {port} at {baud} {format}");
                self.stream_start(&notice);
                true
            }
            Err(e) => {
                let port = &self.settings.port;
                let notice = format!("Cannot open {port}: {}. Retrying", explain(&e));
                // After a loss the port being absent is expected and has already been reported.
                if !self.waiting_after_loss && self.last_notice.as_ref() != Some(&notice) {
                    self.info(&notice);
                }
                self.last_notice = Some(notice);
                false
            }
        }
    }

    fn lose(&mut self, error: &io::Error) {
        self.close();
        // A twin of the device that was plugged in since connecting must not be taken for it.
        if let Some(id) = &self.device_id
            && (self.find_ports)()
                .iter()
                .any(|p| p.name != self.settings.port && p.id.as_ref() == Some(id))
        {
            self.device_id = None;
        }
        let reason = error.to_string();
        self.info(&format!(
            "Disconnected ({}). Waiting for {} to come back",
            reason.trim_end_matches('.'),
            self.settings.port
        ));
        self.last_notice = None;
        self.waiting_after_loss = true;
        self.just_lost = true;
    }

    fn probe(&mut self, number: u64) {
        // Cancelled while it waited its turn.
        if self.cut_short(number) {
            return;
        }
        let Some(mut link) = self.link.take() else {
            self.info("Not connected, so the speed cannot be checked");
            return;
        };
        let result = self.listen_at_each_speed(link.as_mut(), number);
        *lock(&self.shared.probe_status) = None;
        self.link = Some(link);
        // Closing, so there is no one left to tell.
        if self.stopping() {
            return;
        }
        match result {
            Ok(samples) => {
                let seen = samples.iter().map(|s| s.data.len()).sum();
                let how = if self.cut_short(number) {
                    "cancelled"
                } else {
                    "finished"
                };
                self.stream_start(&format!(
                    "Speed check {how}. {seen} bytes received during the check are not shown \
                     or logged"
                ));
                let mut slot = lock(&self.shared.probe_outcome);
                if slot.wanted == number {
                    slot.outcome = Some(ProbeOutcome {
                        best: baud_probe::best(&samples).map(|s| (s.baud, s.readable())),
                        bytes_seen: seen,
                    });
                }
            }
            Err(e) => self.lose(&e),
        }
    }

    /// Tries the current speed first and leaves the link at it.
    fn listen_at_each_speed(
        &self,
        link: &mut dyn Link,
        number: u64,
    ) -> io::Result<Vec<ProbeSample>> {
        let original = self.settings.baud;
        let others = COMMON_RATES.into_iter().filter(|&r| r != original);
        let mut samples = Vec::new();
        for baud in std::iter::once(original).chain(others) {
            if self.cut_short(number) {
                break;
            }
            *lock(&self.shared.probe_status) = Some(format!("Checking {baud} baud..."));
            if link.set_baud(baud).is_err() {
                continue;
            }
            let sample = self.listen(link, baud, number)?;
            let enough = sample.is_convincing() && sample.data.len() >= 64;
            samples.push(sample);
            if enough {
                break;
            }
        }
        link.set_baud(original)?;
        // What is still waiting was received at another speed.
        settle_and_discard(link)?;
        Ok(samples)
    }

    fn listen(&self, link: &mut dyn Link, baud: u32, number: u64) -> io::Result<ProbeSample> {
        settle_and_discard(link)?;
        let mut data = Vec::new();
        let mut buffer = [0; 256];
        let start = Instant::now();
        while !self.cut_short(number)
            && start.elapsed() < self.timing.probe_time
            && data.len() < 200
        {
            let n = link.read(&mut buffer)?;
            data.extend_from_slice(&buffer[..n]);
        }
        Ok(ProbeSample { baud, data })
    }

    fn close(&mut self) {
        self.shared.connected.store(false, Relaxed);
        self.link = None;
    }

    fn stopping(&self) -> bool {
        self.shared.stop.load(Relaxed)
    }

    /// Whether this speed check is to end now.
    fn cut_short(&self, number: u64) -> bool {
        self.stopping() || lock(&self.shared.probe_outcome).wanted != number
    }

    fn publish_settings(&self) {
        *lock(&self.shared.settings) = self.settings.clone();
    }

    fn stream_start(&self, message: &str) {
        self.emit(LinkEvent::stream_start(Local::now(), message));
    }

    fn info(&self, message: &str) {
        self.emit(LinkEvent::info(Local::now(), message));
    }

    fn post(&self, kind: EventKind, data: Vec<u8>) {
        self.emit(LinkEvent {
            time: Local::now(),
            kind,
            data,
        });
    }

    fn emit(&self, event: LinkEvent) {
        // Fails only while the owner is dropping the worker.
        let _ = self.events.send(event);
    }
}

/// Drops what was received around a speed change.
fn settle_and_discard(link: &mut dyn Link) -> io::Result<()> {
    thread::sleep(Duration::from_millis(30));
    link.discard_input()
}

fn explain(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::NotFound => "the port does not exist. Is the board plugged in?".into(),
        io::ErrorKind::PermissionDenied if cfg!(target_os = "linux") => {
            "access denied. Another program may be using it, or your user is not in the \
             'dialout' group"
                .into()
        }
        io::ErrorKind::PermissionDenied => {
            "access denied. Another program is probably using it".into()
        }
        _ => error.to_string().trim_end_matches('.').into(),
    }
}

/// Nothing panics while holding one of these locks, so a poisoned one is still sound.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::demo_link::{BOARD_BAUD, DemoButton, DemoLink};
    use crate::presses::Presses;
    use crate::uart_sim;
    use std::collections::VecDeque;
    use std::time::Instant;

    #[derive(Default)]
    struct Wire {
        incoming: Mutex<VecDeque<Vec<u8>>>,
        written: Mutex<Vec<Vec<u8>>>,
        bauds: Mutex<Vec<u32>>,
        unplugged: AtomicBool,
        write_error: Mutex<Option<io::ErrorKind>>,
        stuck: AtomicBool,
        writing: AtomicBool,
        /// When each speed was set and each discard made.
        baud_set_at: Mutex<Option<Instant>>,
        discarded_at: Mutex<Option<Instant>>,
    }

    struct FakeLink(Arc<Wire>);

    impl Link for FakeLink {
        fn set_baud(&mut self, baud: u32) -> io::Result<()> {
            if baud == 1234 {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            self.0.bauds.lock().unwrap().push(baud);
            *self.0.baud_set_at.lock().unwrap() = Some(Instant::now());
            Ok(())
        }

        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            if self.0.unplugged.load(Relaxed) {
                return Err(io::Error::other("gone."));
            }
            if let Some(data) = self.0.incoming.lock().unwrap().pop_front() {
                buffer[..data.len()].copy_from_slice(&data);
                return Ok(data.len());
            }
            thread::sleep(Duration::from_millis(1));
            Ok(0)
        }

        fn write(&mut self, data: &[u8]) -> io::Result<()> {
            self.0.writing.store(true, Relaxed);
            if self.0.stuck.load(Relaxed) {
                thread::sleep(Duration::from_secs(60));
            }
            if let Some(kind) = *self.0.write_error.lock().unwrap() {
                return Err(io::Error::new(kind, "write failed"));
            }
            self.0.written.lock().unwrap().push(data.to_vec());
            Ok(())
        }

        fn discard_input(&mut self) -> io::Result<()> {
            *self.0.discarded_at.lock().unwrap() = Some(Instant::now());
            Ok(())
        }
    }

    fn settings() -> LinkSettings {
        LinkSettings {
            port: "COM5".into(),
            baud: 115_200,
            format: SerialFormat::default(),
        }
    }

    fn quick() -> Timing {
        Timing {
            retry: Duration::from_millis(5),
            probe_time: Duration::from_millis(100),
        }
    }

    fn port(name: &str, id: &str) -> PortInfo {
        PortInfo {
            name: name.into(),
            description: "ST-Link".into(),
            id: Some(id.into()),
            is_st_link: true,
        }
    }

    fn on_wire(wire: &Arc<Wire>) -> LinkWorker {
        let wire = wire.clone();
        LinkWorker::start(
            settings(),
            move |_| Ok(Box::new(FakeLink(wire.clone())) as Box<dyn Link>),
            Vec::new,
            quick(),
        )
    }

    fn msg(e: &LinkEvent) -> String {
        String::from_utf8_lossy(&e.data).into_owned()
    }

    fn read_until(w: &LinkWorker, stop: impl Fn(&LinkEvent) -> bool) -> Vec<LinkEvent> {
        let start = Instant::now();
        let mut seen: Vec<LinkEvent> = Vec::new();
        while start.elapsed() < Duration::from_secs(10) {
            while let Some(e) = w.try_read() {
                let done = stop(&e);
                seen.push(e);
                if done {
                    return seen;
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("Got: {:?}", seen.iter().map(msg).collect::<Vec<_>>());
    }

    fn wait_for(what: impl Fn() -> bool) {
        let start = Instant::now();
        while !what() {
            assert!(start.elapsed() < Duration::from_secs(30), "timed out");
            thread::sleep(Duration::from_millis(2));
        }
    }

    fn says(start: &str) -> impl Fn(&LinkEvent) -> bool {
        move |e| e.kind != EventKind::Rx && msg(e).starts_with(start)
    }

    #[test]
    fn survives_unplug_and_follows_the_board_to_its_new_port_name() {
        let first = Arc::new(Wire::default());
        let second = Arc::new(Wire::default());
        let ports = Arc::new(Mutex::new(vec![port("COM5", "board-1")]));
        let (a, b, listed) = (first.clone(), second.clone(), ports.clone());
        let w = LinkWorker::start(
            settings(),
            move |s| match s.port.as_str() {
                "COM5" if !a.unplugged.load(Relaxed) => {
                    Ok(Box::new(FakeLink(a.clone())) as Box<dyn Link>)
                }
                "COM7" => Ok(Box::new(FakeLink(b.clone())) as Box<dyn Link>),
                _ => Err(io::Error::new(io::ErrorKind::NotFound, "no such port")),
            },
            move || listed.lock().unwrap().clone(),
            quick(),
        );

        let seen = read_until(&w, says("Connected"));
        assert_eq!(msg(&seen[0]), "Connected to COM5 at 115200 8N1");
        assert_eq!(seen[0].kind, EventKind::StreamStart);
        assert!(w.is_connected());
        first.unplugged.store(true, Relaxed);
        let seen = read_until(&w, says("Disconnected"));
        assert_eq!(
            msg(seen.last().unwrap()),
            "Disconnected (gone). Waiting for COM5 to come back"
        );
        assert!(!w.is_connected());

        *ports.lock().unwrap() = vec![port("COM7", "board-1")];
        let seen = read_until(&w, says("Connected to COM7"));
        assert_eq!(seen.len(), 1, "nothing is said while waiting");
        second.incoming.lock().unwrap().push_back(b"back".to_vec());
        read_until(&w, |e| e.kind == EventKind::Rx && e.data == b"back");
        assert_eq!(w.settings().port, "COM7");
        assert_eq!(w.bytes_received(), 4);
    }

    #[test]
    fn busy_port_is_reported_once_and_connects_when_freed() {
        let wire = Arc::new(Wire::default());
        let mut tries = 0;
        let w = LinkWorker::start(
            settings(),
            move |_| {
                tries += 1;
                if tries <= 5 {
                    Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"))
                } else {
                    Ok(Box::new(FakeLink(wire.clone())) as Box<dyn Link>)
                }
            },
            Vec::new,
            quick(),
        );
        let seen = read_until(&w, says("Connected"));
        let kinds: Vec<_> = seen.iter().map(|e| e.kind).collect();
        assert_eq!(kinds, [EventKind::Info, EventKind::StreamStart]);
        assert!(msg(&seen[0]).starts_with("Cannot open COM5: access denied. Another program"));
        assert!(msg(&seen[0]).ends_with(". Retrying"));
        assert!(w.try_read().is_none());
    }

    #[test]
    fn a_missing_port_is_explained() {
        let w = LinkWorker::start(
            settings(),
            |_| Err(io::Error::new(io::ErrorKind::NotFound, "x")),
            Vec::new,
            quick(),
        );
        let seen = read_until(&w, |_| true);
        assert_eq!(
            msg(&seen[0]),
            "Cannot open COM5: the port does not exist. Is the board plugged in?. Retrying"
        );
    }

    #[test]
    fn sending_while_disconnected_says_so() {
        let w = LinkWorker::start(
            settings(),
            |_| Err(io::Error::other("x.")),
            Vec::new,
            quick(),
        );
        w.send(vec![1]);
        read_until(&w, says("Not connected, so this was not sent"));
        w.start_probe();
        read_until(&w, says("Not connected, so the speed cannot be checked"));
    }

    #[test]
    fn sent_bytes_are_written_and_reported() {
        let wire = Arc::new(Wire::default());
        let w = on_wire(&wire);
        w.send(b"hi".to_vec());
        read_until(&w, |e| e.kind == EventKind::Tx && e.data == b"hi");
        assert_eq!(*wire.written.lock().unwrap(), [b"hi".to_vec()]);
    }

    #[test]
    fn a_write_that_times_out_keeps_the_connection() {
        let wire = Arc::new(Wire::default());
        *wire.write_error.lock().unwrap() = Some(io::ErrorKind::TimedOut);
        let w = on_wire(&wire);
        w.send(vec![1]);
        let seen = read_until(&w, says("Sending timed out"));
        assert!(seen.iter().all(|e| e.kind != EventKind::Tx));
        assert!(w.is_connected());
    }

    #[test]
    fn a_write_that_fails_disconnects() {
        let wire = Arc::new(Wire::default());
        *wire.write_error.lock().unwrap() = Some(io::ErrorKind::BrokenPipe);
        let w = on_wire(&wire);
        w.send(vec![1]);
        let seen = read_until(&w, says("Disconnected (write failed)"));
        assert!(seen.iter().all(|e| e.kind != EventKind::Tx));
    }

    #[test]
    fn an_unsupported_speed_is_refused() {
        let wire = Arc::new(Wire::default());
        let w = on_wire(&wire);
        w.set_baud(9600);
        read_until(&w, says("Speed is now 9600"));
        w.set_baud(1234);
        read_until(&w, says("This port does not support 1234, staying at 9600"));
        assert_eq!(w.settings().baud, 9600);
        assert_eq!(*wire.bauds.lock().unwrap(), [9600, 9600]);
    }

    #[test]
    fn changing_format_or_port_reopens_with_it() {
        let wire = Arc::new(Wire::default());
        let opened = Arc::new(Mutex::new(Vec::new()));
        let log = opened.clone();
        let w = LinkWorker::start(
            settings(),
            move |s| {
                log.lock().unwrap().push(format!("{} {}", s.port, s.format));
                Ok(Box::new(FakeLink(wire.clone())) as Box<dyn Link>)
            },
            Vec::new,
            quick(),
        );
        read_until(&w, says("Connected"));
        w.set_format(SerialFormat::parse("8E1").unwrap());
        let seen = read_until(&w, says("Connected to COM5 at 115200 8E1"));
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].kind, EventKind::StreamStart);
        w.set_port("COM6".into());
        let seen = read_until(&w, says("Connected to COM6"));
        assert_eq!(seen[0].kind, EventKind::StreamStart);
        assert_eq!(
            *opened.lock().unwrap(),
            ["COM5 8N1", "COM5 8E1", "COM6 8E1"]
        );
    }

    #[test]
    fn probe_finds_the_demo_boards_rate_and_restores_the_old_one() {
        let w = LinkWorker::start(
            LinkSettings {
                baud: 9600,
                ..settings()
            },
            |s| {
                let demo = DemoLink::with_interval(
                    s.baud,
                    DemoButton::default(),
                    Duration::from_millis(20),
                );
                Ok(Box::new(demo) as Box<dyn Link>)
            },
            Vec::new,
            Timing {
                retry: Duration::from_millis(5),
                probe_time: Duration::from_millis(400),
            },
        );
        read_until(&w, says("Connected"));
        w.start_probe();
        wait_for(|| w.probe_status().is_some());
        let outcome = outcome_of(&w);
        assert_eq!(outcome.best.map(|b| b.0), Some(BOARD_BAUD));
        assert!(outcome.bytes_seen >= 64);
        assert_eq!(w.settings().baud, 9600);
        assert_eq!(w.probe_status(), None);
        assert_eq!(w.take_probe_outcome(), None);
    }

    /// The default demo board against the default timing, started at different moments.
    #[test]
    fn find_speed_works_on_the_default_demo_board() {
        let runs: Vec<_> = [0, 500, 1000]
            .into_iter()
            .map(|delay| {
                thread::spawn(move || {
                    let button = DemoButton::default();
                    let w = LinkWorker::start(
                        LinkSettings {
                            baud: 9600,
                            ..settings()
                        },
                        move |s| {
                            let demo = DemoLink::new(s.baud, button.clone());
                            Ok(Box::new(demo) as Box<dyn Link>)
                        },
                        Vec::new,
                        Timing::default(),
                    );
                    read_until(&w, says("Connected"));
                    thread::sleep(Duration::from_millis(delay));
                    w.start_probe();
                    assert_eq!(outcome_of(&w).best.map(|b| b.0), Some(BOARD_BAUD));
                })
            })
            .collect();
        for run in runs {
            run.join().unwrap();
        }
    }

    fn outcome_of(w: &LinkWorker) -> ProbeOutcome {
        let start = Instant::now();
        loop {
            if let Some(outcome) = w.take_probe_outcome() {
                return outcome;
            }
            assert!(start.elapsed() < Duration::from_secs(30), "no outcome");
            thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn bytes_received_during_a_speed_check_are_not_shown_or_counted() {
        let wire = Arc::new(Wire::default());
        let w = on_wire(&wire);
        read_until(&w, says("Connected"));
        w.start_probe();
        wait_for(|| w.probe_status().is_some());
        wire.incoming.lock().unwrap().push_back(b"secret".to_vec());
        let seen = read_until(&w, says("Speed check finished"));
        assert!(seen.iter().all(|e| e.kind != EventKind::Rx));
        assert_eq!(
            msg(seen.last().unwrap()),
            "Speed check finished. 6 bytes received during the check are not shown or logged"
        );
        assert_eq!(outcome_of(&w).bytes_seen, 6);
        assert_eq!(w.bytes_received(), 0);
        assert_eq!(seen.last().unwrap().kind, EventKind::StreamStart);
        assert_eq!(wire.bauds.lock().unwrap().last(), Some(&115_200));
        let restored = wire.baud_set_at.lock().unwrap().unwrap();
        let discarded = wire.discarded_at.lock().unwrap().unwrap();
        assert!(discarded.duration_since(restored) >= Duration::from_millis(30));
    }

    #[test]
    fn a_press_garbled_at_the_wrong_speed_does_not_hide_the_next_one() {
        const PRESS: &[u8] = b"BUTTON_PRESSED\r\n";
        let garbled = uart_sim::receive(PRESS, BOARD_BAUD, 19_200);
        assert!(!garbled.is_empty() && !garbled.contains(&b'\n'));
        let wire = Arc::new(Wire::default());
        let w = on_wire(&wire);
        w.set_baud(19_200);
        let mut seen = read_until(&w, says("Speed is now 19200"));
        wire.incoming.lock().unwrap().push_back(garbled.clone());
        seen.extend(read_until(&w, |e| e.kind == EventKind::Rx));
        w.set_baud(BOARD_BAUD);
        seen.extend(read_until(&w, says("Speed is now 115200")));
        wire.incoming.lock().unwrap().push_back(PRESS.to_vec());
        seen.extend(read_until(&w, |e| e.data == PRESS));

        let mut presses = Presses::new();
        seen.iter().for_each(|e| presses.feed(e));
        assert_eq!(presses.count(), 1);
    }

    /// Two adapters that report the same id, on COM5 and COM7.
    struct Twins {
        first: Arc<Wire>,
        listed: Arc<Mutex<Vec<PortInfo>>>,
        opened: Arc<Mutex<Vec<String>>>,
        worker: LinkWorker,
    }

    impl Twins {
        fn start(listed: &[&str]) -> Self {
            let first = Arc::new(Wire::default());
            let second = Arc::new(Wire::default());
            let listed = Arc::new(Mutex::new(ports_named(listed)));
            let opened = Arc::new(Mutex::new(Vec::new()));
            let (a, list, log) = (first.clone(), listed.clone(), opened.clone());
            let worker = LinkWorker::start(
                settings(),
                move |s| {
                    log.lock().unwrap().push(s.port.clone());
                    match s.port.as_str() {
                        "COM5" if !a.unplugged.load(Relaxed) => {
                            Ok(Box::new(FakeLink(a.clone())) as Box<dyn Link>)
                        }
                        "COM7" => Ok(Box::new(FakeLink(second.clone())) as Box<dyn Link>),
                        _ => Err(io::ErrorKind::NotFound.into()),
                    }
                },
                move || list.lock().unwrap().clone(),
                quick(),
            );
            read_until(&worker, says("Connected to COM5"));
            Self {
                first,
                listed,
                opened,
                worker,
            }
        }

        /// Unplugs COM5, waits through some attempts, then plugs it in again.
        fn unplug_and_replug_the_first(&self) {
            self.first.unplugged.store(true, Relaxed);
            *self.listed.lock().unwrap() = ports_named(&["COM7"]);
            read_until(&self.worker, says("Disconnected"));
            let before = self.opened.lock().unwrap().len();
            wait_for(|| self.opened.lock().unwrap().len() >= before + 5);
            self.first.unplugged.store(false, Relaxed);
            *self.listed.lock().unwrap() = ports_named(&["COM5", "COM7"]);
            read_until(&self.worker, says("Connected to COM5"));
            assert!(self.opened.lock().unwrap().iter().all(|p| p == "COM5"));
        }
    }

    fn ports_named(names: &[&str]) -> Vec<PortInfo> {
        names.iter().map(|name| port(name, "same")).collect()
    }

    #[test]
    fn does_not_move_to_another_adapter_with_the_same_id() {
        Twins::start(&["COM5", "COM7"]).unplug_and_replug_the_first();
    }

    #[test]
    fn does_not_move_to_a_twin_plugged_in_after_connecting() {
        let twins = Twins::start(&["COM5"]);
        *twins.listed.lock().unwrap() = ports_named(&["COM5", "COM7"]);
        twins.unplug_and_replug_the_first();
    }

    #[test]
    fn a_link_that_keeps_failing_is_not_reopened_in_a_tight_loop() {
        let wire = Arc::new(Wire::default());
        wire.unplugged.store(true, Relaxed);
        let start = Instant::now();
        let w = LinkWorker::start(
            settings(),
            move |_| Ok(Box::new(FakeLink(wire.clone())) as Box<dyn Link>),
            Vec::new,
            Timing {
                retry: Duration::from_millis(100),
                ..quick()
            },
        );
        thread::sleep(Duration::from_millis(350));
        let opened = std::iter::from_fn(|| w.try_read())
            .filter(|e| e.kind == EventKind::StreamStart)
            .count();
        let limit = start.elapsed().as_millis() / 100 + 1;
        assert!(opened as u128 <= limit, "{opened} opens, limit {limit}");
    }

    #[test]
    fn what_happened_before_stopping_can_still_be_read() {
        let wire = Arc::new(Wire::default());
        let mut w = on_wire(&wire);
        wire.incoming.lock().unwrap().push_back(b"abc".to_vec());
        wait_for(|| w.bytes_received() == 3);
        w.stop();
        w.stop();
        assert!(!w.is_connected());
        assert_eq!(Arc::strong_count(&wire), 1);
        read_until(&w, |e| e.kind == EventKind::Rx && e.data == b"abc");
        assert!(w.try_read().is_none());
    }

    #[test]
    fn a_speed_check_cut_short_by_stopping_says_nothing() {
        let wire = Arc::new(Wire::default());
        let mut w = LinkWorker::start(
            settings(),
            {
                let wire = wire.clone();
                move |_| Ok(Box::new(FakeLink(wire.clone())) as Box<dyn Link>)
            },
            Vec::new,
            Timing {
                probe_time: Duration::from_secs(30),
                ..quick()
            },
        );
        read_until(&w, says("Connected"));
        w.start_probe();
        wait_for(|| w.probe_status().is_some());
        w.stop();
        assert!(w.try_read().is_none());
        assert_eq!(w.take_probe_outcome(), None);
        assert_eq!(w.probe_status(), None);
    }

    /// A silent board, with a speed check that would take more than 20 s, already running.
    fn checking_a_silent_board(wire: &Arc<Wire>) -> LinkWorker {
        let w = {
            let wire = wire.clone();
            LinkWorker::start(
                settings(),
                move |_| Ok(Box::new(FakeLink(wire.clone())) as Box<dyn Link>),
                Vec::new,
                Timing {
                    probe_time: Duration::from_secs(2),
                    ..quick()
                },
            )
        };
        read_until(&w, says("Connected"));
        w.start_probe();
        wait_for(|| w.probe_status().is_some());
        w
    }

    /// Shorter than listening at one speed, so only a cancelled check gets there in time.
    const PROMPT: Duration = Duration::from_secs(1);

    const CANCELLED: &str =
        "Speed check cancelled. 0 bytes received during the check are not shown or logged";

    #[test]
    fn another_port_or_format_cancels_a_running_check() {
        type Choose = fn(&LinkWorker);
        let choices: [(Choose, &str); 2] = [
            (
                |w| w.set_port("COM6".into()),
                "Connected to COM6 at 115200 8N1",
            ),
            (
                |w| w.set_format(SerialFormat::parse("8E1").unwrap()),
                "Connected to COM5 at 115200 8E1",
            ),
        ];
        for (choose, connected) in choices {
            let wire = Arc::new(Wire::default());
            let w = checking_a_silent_board(&wire);
            let start = Instant::now();
            choose(&w);
            let seen = read_until(&w, says(connected));
            assert!(start.elapsed() < PROMPT, "{:?}", start.elapsed());
            assert_eq!(
                seen.iter().map(msg).collect::<Vec<_>>(),
                [CANCELLED, connected]
            );
            assert_eq!(wire.bauds.lock().unwrap().last(), Some(&115_200));
            assert_eq!(w.probe_status(), None);
            assert_eq!(w.take_probe_outcome(), None);
        }
    }

    #[test]
    fn another_speed_cancels_a_running_check_and_replaces_the_original() {
        let wire = Arc::new(Wire::default());
        let w = checking_a_silent_board(&wire);
        let start = Instant::now();
        w.set_baud(9600);
        let seen = read_until(&w, says("Speed is now 9600"));
        assert!(start.elapsed() < PROMPT, "{:?}", start.elapsed());
        assert_eq!(
            seen.iter().map(msg).collect::<Vec<_>>(),
            [CANCELLED, "Speed is now 9600"]
        );
        assert_eq!(*wire.bauds.lock().unwrap(), [115_200, 115_200, 9600]);
        assert_eq!(w.settings().baud, 9600);
        assert_eq!(w.probe_status(), None);
        assert_eq!(w.take_probe_outcome(), None);
    }

    #[test]
    fn another_check_cancels_the_running_one_and_starts_over() {
        let wire = Arc::new(Wire::default());
        let w = checking_a_silent_board(&wire);
        let start = Instant::now();
        w.start_probe();
        read_until(&w, says(CANCELLED));
        assert!(start.elapsed() < PROMPT, "{:?}", start.elapsed());
        wait_for(|| wire.bauds.lock().unwrap().len() >= 3);
        assert_eq!(*wire.bauds.lock().unwrap(), [115_200; 3]);
        assert_eq!(w.probe_status(), Some("Checking 115200 baud...".into()));
    }

    /// A refused speed brings no new stream of its own, so the cancelled check has to.
    #[test]
    fn presses_count_after_a_cancelled_check() {
        let wire = Arc::new(Wire::default());
        let w = on_wire(&wire);
        read_until(&w, says("Connected"));
        wire.incoming
            .lock()
            .unwrap()
            .push_back(b"BUTTON_PRE".to_vec());
        let mut seen = read_until(&w, |e| e.kind == EventKind::Rx);
        w.start_probe();
        wait_for(|| w.probe_status().is_some());
        w.set_baud(1234);
        seen.extend(read_until(&w, says("This port does not support 1234")));
        wire.incoming
            .lock()
            .unwrap()
            .push_back(b"BUTTON_PRESSED\r\n".to_vec());
        seen.extend(read_until(&w, |e| e.kind == EventKind::Rx));

        let mut presses = Presses::new();
        assert!(seen.iter().any(|e| msg(e) == CANCELLED));
        seen.iter().for_each(|e| presses.feed(e));
        assert_eq!(presses.count(), 1);
    }

    #[test]
    fn dropping_stops_the_thread_and_closes_the_link() {
        let wire = Arc::new(Wire::default());
        let w = on_wire(&wire);
        read_until(&w, says("Connected"));
        let start = Instant::now();
        drop(w);
        assert!(start.elapsed() < Duration::from_secs(2));
        assert_eq!(Arc::strong_count(&wire), 1);
    }

    #[test]
    fn dropping_does_not_wait_for_a_stuck_driver() {
        let wire = Arc::new(Wire::default());
        wire.stuck.store(true, Relaxed);
        let w = on_wire(&wire);
        read_until(&w, says("Connected"));
        w.send(vec![1]);
        wait_for(|| wire.writing.load(Relaxed));
        let start = Instant::now();
        drop(w);
        let took = start.elapsed();
        assert!(took >= Duration::from_secs(2), "{took:?}");
        assert!(took < Duration::from_millis(3500), "{took:?}");
    }
}
