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
            .open_native()
            .map_err(|e| open_error(&settings.port, e))?;
        #[cfg(windows)]
        enlarge_buffers(&port);
        let mut link = Self {
            port: Box::new(port),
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

/// The driver's own receive queue is small, and it overflows without a word while the thread is
/// busy writing. A driver that refuses keeps its default.
#[cfg(windows)]
fn enlarge_buffers(port: &serialport::COMPort) {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Devices::Communication::SetupComm;

    // SAFETY: the handle belongs to `port`, which is open for as long as it is borrowed.
    unsafe { SetupComm(port.as_raw_handle() as _, 1 << 20, 1 << 16) };
}

#[cfg(windows)]
fn exists(port: &str) -> bool {
    // If the list cannot be read, nothing is known against the port.
    listed_ports().is_none_or(|ports| ports.iter().any(|name| same_port(name, port)))
}

/// The COM port names the system has now. Much cheaper than describing every device, which
/// `serialport::available_ports` does.
#[cfg(windows)]
fn listed_ports() -> Option<Vec<String>> {
    use std::ptr;
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
    };
    use windows_sys::Win32::System::Registry::{
        HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumValueW, RegOpenKeyExW,
    };

    let path: Vec<u16> = "HARDWARE\\DEVICEMAP\\SERIALCOMM\0".encode_utf16().collect();
    let mut key: HKEY = 0;
    // SAFETY: `path` ends in a null and `key` is a valid place for the result.
    match unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, path.as_ptr(), 0, KEY_READ, &mut key) } {
        ERROR_SUCCESS => {}
        // The key is not there when there are no serial ports at all.
        ERROR_FILE_NOT_FOUND => return Some(Vec::new()),
        _ => return None,
    }
    let mut ports = Vec::new();
    let complete = loop {
        let mut value = [0u16; 256];
        let mut value_len = value.len() as u32;
        let mut data = [0u16; 256];
        let mut data_bytes = size_of_val(&data) as u32;
        // SAFETY: each buffer is passed with its own length, in the unit the function expects.
        let result = unsafe {
            RegEnumValueW(
                key,
                ports.len() as u32,
                value.as_mut_ptr(),
                &mut value_len,
                ptr::null(),
                ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut data_bytes,
            )
        };
        if result != ERROR_SUCCESS {
            break result == ERROR_NO_MORE_ITEMS;
        }
        let name = &data[..data.len().min(data_bytes as usize / 2)];
        ports.push(
            String::from_utf16_lossy(name)
                .trim_end_matches('\0')
                .to_string(),
        );
    };
    // SAFETY: `key` was opened above and is not used again.
    unsafe { RegCloseKey(key) };
    complete.then_some(ports)
}

/// Compares Windows port names: `com10`, `COM10` and `\\.\COM10` are one port.
#[cfg(any(windows, test))]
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
