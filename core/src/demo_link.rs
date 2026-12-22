//! A pretend board that mixes text, binary frames and awkward bytes. It runs at 115200 baud.

use std::io;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::link::Link;
use crate::uart_sim;

/// The port name that stands for the demo board.
pub const DEMO_PORT: &str = "DEMO";
pub const BOARD_BAUD: u32 = 115_200;

/// Short enough that every listening time of a speed check gets a message, long enough to read
/// along. Each message on its own is enough to recognise the speed.
pub const DEFAULT_INTERVAL: Duration = Duration::from_secs(1);

const FIRST_MESSAGE: Duration = Duration::from_millis(200);

pub struct DemoLink {
    baud: u32,
    interval: Duration,
    started: Instant,
    next: Instant,
    /// Received bytes that have not been read yet.
    unread: Vec<u8>,
    random: u64,
    count: u64,
}

impl DemoLink {
    pub fn new(baud: u32) -> Self {
        Self::with_interval(baud, DEFAULT_INTERVAL)
    }

    pub fn with_interval(baud: u32, interval: Duration) -> Self {
        let started = Instant::now();
        let seed = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        Self {
            baud,
            interval,
            started,
            next: started + FIRST_MESSAGE,
            unread: Vec::new(),
            random: seed | 1,
            count: 0,
        }
    }

    /// A number below `below`, from a xorshift generator.
    fn random(&mut self, below: u64) -> u64 {
        self.random ^= self.random << 13;
        self.random ^= self.random >> 7;
        self.random ^= self.random << 17;
        self.random % below
    }

    /// Every message is a long enough readable line for a speed check to go by.
    fn next_message(&mut self) -> Vec<u8> {
        let ms = self.started.elapsed().as_millis();
        self.count += 1;
        match (self.count - 1) % 8 {
            1 => {
                let temp = 24.0 + self.random(10) as f64 / 10.0;
                format!("Temp={temp:.1}°C Hum=51 Pressure=1013 hPa Supply=3.29 V, sensor status ok\r\n")
                    .into_bytes()
            }
            3 => {
                let mut message = format!(
                    "[{ms:>6}] sending a binary frame now: header AA 55, then five random bytes\r\n"
                )
                .into_bytes();
                message.extend([0xAA, 0x55, 0x05]);
                message.extend((0..5).map(|_| self.random(256) as u8));
                // Ends the line, so that what follows is a line of its own.
                message.extend(b"\r\n");
                message
            }
            4 => b"\x1b[33mWARN\x1b[0m battery low: 3.05 V on the backup cell, please replace it soon\r\n"
                .to_vec(),
            6 => b"Temp=24.6\xB0C (a Latin-1 degree sign, which is a byte that is not valid UTF-8)\r\n"
                .to_vec(),
            n => {
                let [a, b, c, d] = [0; 4].map(|_| self.random(4096));
                // What the Nucleo's firmware sends when its button is pressed.
                let press = if n == 5 { "BUTTON_PRESSED\r\n" } else { "" };
                format!("[{ms:>6}] ADC ch0={a:4} ch1={b:4} ch2={c:4} ch3={d:4} state=RUN err=0\r\n{press}")
                    .into_bytes()
            }
        }
    }
}

impl Link for DemoLink {
    fn set_baud(&mut self, baud: u32) -> io::Result<()> {
        self.baud = baud;
        Ok(())
    }

    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.unread.is_empty() {
            let sent = if Instant::now() >= self.next {
                self.next = Instant::now() + self.interval;
                self.next_message()
            } else {
                thread::sleep(Duration::from_millis(5));
                return Ok(0);
            };
            self.unread = if self.baud == BOARD_BAUD {
                sent
            } else {
                uart_sim::receive(&sent, BOARD_BAUD, self.baud)
            };
        }
        let n = self.unread.len().min(buffer.len());
        buffer[..n].copy_from_slice(&self.unread[..n]);
        self.unread.drain(..n);
        Ok(n)
    }

    /// The real firmware never reads what it is sent.
    fn write(&mut self, _data: &[u8]) -> io::Result<()> {
        Ok(())
    }

    fn discard_input(&mut self) -> io::Result<()> {
        self.unread.clear();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::baud_probe::{COMMON_RATES, ProbeSample};
    use crate::link_worker::Timing;
    use std::time::Instant;

    /// Reads until `want` is satisfied by everything read so far.
    fn read_until(link: &mut DemoLink, want: impl Fn(&[u8]) -> bool) -> Vec<u8> {
        let start = Instant::now();
        let mut seen = Vec::new();
        let mut buffer = [0; 7];
        while !want(&seen) {
            assert!(start.elapsed() < Duration::from_secs(10), "got {seen:?}");
            let n = link.read(&mut buffer).unwrap();
            seen.extend_from_slice(&buffer[..n]);
        }
        seen
    }

    fn contains(data: &[u8], part: &[u8]) -> bool {
        data.windows(part.len()).any(|w| w == part)
    }

    const QUIET: Duration = Duration::from_secs(3600);

    #[test]
    fn at_a_wrong_speed_messages_arrive_garbled() {
        let mut link = DemoLink::with_interval(9600, QUIET);
        let seen = read_until(&mut link, |d| !d.is_empty());
        assert!(!contains(&seen, b"ADC"), "{seen:?}");
    }

    #[test]
    fn what_is_sent_to_the_board_is_ignored() {
        let mut link = DemoLink::with_interval(BOARD_BAUD, QUIET);
        link.write(b"hello\r\n").unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(400) {
            let mut buffer = [0; 256];
            let n = link.read(&mut buffer).unwrap();
            assert!(!contains(&buffer[..n], b"hello"));
        }
    }

    fn messages(count: usize, seed: u64) -> Vec<Vec<u8>> {
        let mut link = DemoLink::new(BOARD_BAUD);
        link.random = seed;
        (0..count).map(|_| link.next_message()).collect()
    }

    /// What makes Find speed independent of when it is started.
    #[test]
    fn every_listening_time_holds_enough_readable_bytes_at_the_right_speed_only() {
        assert!(DEFAULT_INTERVAL <= Timing::default().probe_time * 3 / 4);
        for seed in 1..=4 {
            let sent = messages(40, seed * 0x9E37_79B9);
            for (i, message) in sent.iter().enumerate() {
                assert!(message.len() >= 64, "message {i} is short");
                assert!(message.ends_with(b"\r\n"), "message {i} has no line ending");
                let pair = [message.as_slice(), &sent[(i + 1) % sent.len()]].concat();
                for window in [message, &pair] {
                    for rate in COMMON_RATES {
                        let sample = ProbeSample {
                            baud: rate,
                            data: uart_sim::receive(window, BOARD_BAUD, rate),
                        };
                        assert_eq!(
                            sample.is_convincing(),
                            rate == BOARD_BAUD,
                            "seed {seed} message {i} at {rate}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_messages_include_binary_and_awkward_bytes() {
        let all = messages(8, 7).concat();
        for part in [
            &b"\xAA\x55"[..],
            b"\x1b[33m",
            b"\xB0",
            "°C".as_bytes(),
            b"\r\nBUTTON_PRESSED\r\n",
        ] {
            assert!(contains(&all, part), "{part:?}");
        }
    }
}
