//! What the link worker needs from a connection, and how one is configured.

use std::fmt;
use std::io;

use serialport::{DataBits, Parity, StopBits};

/// An open connection. Only the link worker's thread touches it.
pub trait Link: Send {
    fn set_baud(&mut self, baud: u32) -> io::Result<()>;

    /// Returns the bytes available, or 0 after about 5 ms of silence. Fails when the link is gone.
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize>;

    /// An error of kind `TimedOut` means the data was not taken but the link may still be there.
    fn write(&mut self, data: &[u8]) -> io::Result<()>;

    fn discard_input(&mut self) -> io::Result<()>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkSettings {
    pub port: String,
    pub baud: u32,
    pub format: SerialFormat,
}

/// Data bits, parity and stop bits, written like "8N1".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SerialFormat {
    pub data_bits: DataBits,
    pub parity: Parity,
    pub stop_bits: StopBits,
}

impl Default for SerialFormat {
    fn default() -> Self {
        Self {
            data_bits: DataBits::Eight,
            parity: Parity::None,
            stop_bits: StopBits::One,
        }
    }
}

impl SerialFormat {
    pub fn parse(s: &str) -> Option<Self> {
        let &[data, parity, stop] = s.as_bytes() else {
            return None;
        };
        Some(Self {
            data_bits: match data {
                b'7' => DataBits::Seven,
                b'8' => DataBits::Eight,
                _ => return None,
            },
            parity: match parity.to_ascii_uppercase() {
                b'N' => Parity::None,
                b'E' => Parity::Even,
                b'O' => Parity::Odd,
                _ => return None,
            },
            stop_bits: match stop {
                b'1' => StopBits::One,
                b'2' => StopBits::Two,
                _ => return None,
            },
        })
    }
}

impl fmt::Display for SerialFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let parity = match self.parity {
            Parity::None => 'N',
            Parity::Even => 'E',
            Parity::Odd => 'O',
        };
        write!(
            f,
            "{}{parity}{}",
            u8::from(self.data_bits),
            u8::from(self.stop_bits)
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_format_round_trips() {
        for s in ["8N1", "8E1", "7O2"] {
            assert_eq!(SerialFormat::parse(s).unwrap().to_string(), s);
        }
        assert_eq!(SerialFormat::parse("8e1").unwrap().to_string(), "8E1");
        assert_eq!(SerialFormat::default().to_string(), "8N1");
    }

    #[test]
    fn invalid_formats_are_rejected() {
        for s in ["9N1", "8X1", "", "8N3", "6N1", "8N11", "8°"] {
            assert_eq!(SerialFormat::parse(s), None, "{s:?}");
        }
    }
}
