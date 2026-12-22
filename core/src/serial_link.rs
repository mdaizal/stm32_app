//! A real serial port.

use std::io::{self, Read, Write};
use std::thread;
use std::time::{Duration, Instant};

use serialport::{ClearBuffer, ErrorKind, FlowControl, SerialPort};

use crate::link::{Link, LinkSettings};

const WRITE_TIMEOUT: Duration = Duration::from_secs(2);
const PRESENCE_CHECK: Duration = Duration::from_millis(500);
const IDLE: Duration = Duration::from_millis(5);

pub struct SerialLink {
    port: Box<dyn SerialPort>,
    name: String,
    /// Whether the port could be found by name when it was opened, so that its absence means
    /// something. Some Windows virtual ports are never listed.
    watched: bool,
    checked: Instant,
}

impl SerialLink {
    /// Fails with `NotFound` for a port that does not exist and `PermissionDenied` for one that
    /// may not be used, for instance because another program holds it.
    pub fn open(settings: &LinkSettings) -> io::Result<Self> {
        let format = settings.format;
        let port = serialport::new(&settings.port, settings.baud)
            .data_bits(format.data_bits)
            .parity(format.parity)
            .stop_bits(format.stop_bits)
            .flow_control(FlowControl::None)
            // On Windows this is also the write timeout. Reads never wait: they only ask for
            // bytes that have arrived.
            .timeout(WRITE_TIMEOUT)
            .open()
            .map_err(|e| open_error(&settings.port, e))?;
        let mut link = Self {
            port,
            name: settings.port.clone(),
            watched: exists(&settings.port),
            checked: Instant::now(),
        };
        link.raise_lines();
        Ok(link)
    }

    /// Firmware using the chip's own USB port often waits for DTR before it prints.
    /// Virtual ports may not have these lines, which is fine.
    fn raise_lines(&mut self) {
        let _ = self.port.write_data_terminal_ready(true);
        let _ = self.port.write_request_to_send(true);
    }
}

impl Link for SerialLink {
    fn set_baud(&mut self, baud: u32) -> io::Result<()> {
        self.port.set_baud_rate(baud)?;
        // On Windows, changing a setting drops both lines again.
        self.raise_lines();
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let available = self.port.bytes_to_read()? as usize;
        if available > 0 {
            let wanted = available.min(buffer.len());
            return match self.port.read(&mut buffer[..wanted]) {
                Ok(0) => Err(io::Error::other("the port was closed")),
                Ok(n) => Ok(n),
                Err(e) if is_passing(&e) => Ok(0),
                Err(e) => Err(e),
            };
        }

        // Not every driver reports an unplugged device as an error, so also look for the port.
        if self.watched && self.checked.elapsed() > PRESENCE_CHECK {
            self.checked = Instant::now();
            if !exists(&self.name) {
                return Err(io::Error::other("the port disappeared"));
            }
        }
        thread::sleep(IDLE);
        Ok(0)
    }

    fn write(&mut self, mut data: &[u8]) -> io::Result<()> {
        // Not `write_all`: a Windows write that times out succeeds with fewer bytes.
        let start = Instant::now();
        while !data.is_empty() {
            match self.port.write(data) {
                Ok(0) => return Err(io::ErrorKind::TimedOut.into()),
                Ok(n) => data = &data[n..],
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
            if !data.is_empty() && start.elapsed() >= WRITE_TIMEOUT {
                return Err(io::ErrorKind::TimedOut.into());
            }
        }
        Ok(())
    }

    fn discard_input(&mut self) -> io::Result<()> {
        Ok(self.port.clear(ClearBuffer::Input)?)
    }
}

fn is_passing(e: &io::Error) -> bool {
    use io::ErrorKind::{Interrupted, TimedOut, WouldBlock};
    matches!(e.kind(), Interrupted | TimedOut | WouldBlock)
}

fn open_error(port: &str, error: serialport::Error) -> io::Error {
    let kind = match error.kind() {
        // Unix uses this for a port that is locked. Windows uses it both for that and for a
        // port that is not there, with a message in the system's language.
        ErrorKind::NoDevice if cfg!(unix) || exists(port) => io::ErrorKind::PermissionDenied,
        ErrorKind::NoDevice => io::ErrorKind::NotFound,
        _ => return error.into(),
    };
    io::Error::new(kind, error.description)
}

#[cfg(unix)]
fn exists(port: &str) -> bool {
    std::path::Path::new(port).exists()
}

#[cfg(not(unix))]
fn exists(port: &str) -> bool {
    // If the list cannot be read, nothing is known against the port.
    serialport::available_ports().map_or(true, |ports| {
        ports.iter().any(|p| same_port(&p.port_name, port))
    })
}

/// Compares Windows port names: `com10`, `COM10` and `\\.\COM10` are one port.
#[cfg(any(not(unix), test))]
fn same_port(a: &str, b: &str) -> bool {
    let bare = |name: &str| name.trim_start_matches(r"\\.\").to_ascii_uppercase();
    bare(a) == bare(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_port_names_match_however_they_are_written() {
        assert!(same_port(r"\\.\COM10", "com10"));
        assert!(same_port("COM5", "COM5"));
        assert!(!same_port("COM1", "COM10"));
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_port_is_not_found() {
        let settings = LinkSettings {
            port: "/dev/does-not-exist".into(),
            baud: 115_200,
            format: Default::default(),
        };
        let error = SerialLink::open(&settings).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_port_held_by_another_program_is_access_denied() {
        use serialport::SerialPort;
        let (_master, slave) = serialport::TTYPort::pair().unwrap();
        let settings = LinkSettings {
            port: slave.name().unwrap(),
            baud: 115_200,
            format: Default::default(),
        };
        let _first = SerialLink::open(&settings).unwrap();
        let error = SerialLink::open(&settings).err().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
    }
}
