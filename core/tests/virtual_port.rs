//! The real serial code against a pseudo-terminal, which stands in for the board.
#![cfg(unix)]

use std::io::{Read, Write};
use std::thread;
use std::time::{Duration, Instant};

use serialport::{SerialPort, TTYPort};
use stm32_core::link::{Link, LinkSettings, SerialFormat};
use stm32_core::link_worker::{LinkWorker, Timing};
use stm32_core::model::{EventKind, LinkEvent};
use stm32_core::serial_link::SerialLink;

const LIMIT: Duration = Duration::from_secs(10);

/// Reads events until `done` is true for all of them so far.
fn read_until(worker: &LinkWorker, done: impl Fn(&[LinkEvent]) -> bool) {
    let start = Instant::now();
    let mut seen = Vec::new();
    while !done(&seen) {
        assert!(start.elapsed() < LIMIT, "got {seen:?}");
        match worker.try_read() {
            Some(event) => seen.push(event),
            None => thread::sleep(Duration::from_millis(2)),
        }
    }
}

fn says(events: &[LinkEvent], start: &str) -> bool {
    events
        .iter()
        .any(|e| e.kind != EventKind::Rx && e.data.starts_with(start.as_bytes()))
}

#[test]
fn talks_over_a_virtual_port_and_notices_when_it_goes() {
    let (mut master, slave) = TTYPort::pair().unwrap();
    let settings = LinkSettings {
        port: slave.name().unwrap(),
        baud: 115_200,
        format: SerialFormat::default(),
    };
    let worker = LinkWorker::start(
        settings,
        |s| SerialLink::open(s).map(|l| Box::new(l) as Box<dyn Link>),
        Vec::new,
        Timing::default(),
    );
    read_until(&worker, |e| says(e, "Connected"));

    master.write_all(b"BUTTON_PRESSED\r\n").unwrap();
    read_until(&worker, |events| {
        let rx: Vec<u8> = events
            .iter()
            .filter(|e| e.kind == EventKind::Rx)
            .flat_map(|e| e.data.clone())
            .collect();
        rx == b"BUTTON_PRESSED\r\n"
    });

    worker.send(b"hi".to_vec());
    let start = Instant::now();
    let mut got = Vec::new();
    while got.len() < 2 {
        assert!(start.elapsed() < LIMIT, "got {got:?}");
        let mut buffer = [0; 16];
        match master.read(&mut buffer) {
            Ok(n) => got.extend_from_slice(&buffer[..n]),
            Err(e) => assert_eq!(e.kind(), std::io::ErrorKind::TimedOut),
        }
    }
    assert_eq!(got, b"hi");

    drop(master);
    read_until(&worker, |e| says(e, "Disconnected"));
    assert!(!worker.is_connected());
}
