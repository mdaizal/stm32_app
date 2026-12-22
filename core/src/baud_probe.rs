//! Guesses the speed: at the right one, a board that prints text produces readable bytes.

use serde::Serialize;

use crate::byte_text;

pub const COMMON_RATES: [u32; 12] = [
    115_200, 9600, 57_600, 38_400, 19_200, 230_400, 460_800, 921_600, 1_000_000, 2_000_000, 4800,
    2400,
];

const MIN_BYTES: usize = 24;

/// What arrived while listening at one speed.
#[derive(Clone, Debug)]
pub struct ProbeSample {
    pub baud: u32,
    pub data: Vec<u8>,
}

impl ProbeSample {
    /// The share of the bytes that could be firmware text, from 0 to 1.
    pub fn readable(&self) -> f64 {
        if self.data.is_empty() {
            return 0.0;
        }
        1.0 - byte_text::count_unreadable(&self.data) as f64 / self.data.len() as f64
    }

    pub fn is_convincing(&self) -> bool {
        self.data.len() >= MIN_BYTES && self.readable() >= 0.9
    }
}

/// The result of a speed check.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProbeOutcome {
    /// The best speed and how readable it was, if any speed was convincing.
    pub best: Option<(u32, f64)>,
    pub bytes_seen: usize,
}

/// The most readable convincing sample; the earliest one of equals.
pub fn best(samples: &[ProbeSample]) -> Option<&ProbeSample> {
    samples
        .iter()
        .filter(|s| s.is_convincing())
        .reduce(|best, s| {
            if s.readable() > best.readable() {
                s
            } else {
                best
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::uart_sim;

    fn sample() -> Vec<u8> {
        (0..8)
            .map(|i| format!("[{}] Temp={}.5 Hum=51 state=RUN\r\n", i * 250, 20 + i))
            .collect::<String>()
            .into_bytes()
    }

    fn at(baud: u32, data: Vec<u8>) -> ProbeSample {
        ProbeSample { baud, data }
    }

    #[test]
    fn finds_the_true_rate() {
        for actual in COMMON_RATES {
            let samples: Vec<_> = COMMON_RATES
                .iter()
                .map(|&r| at(r, uart_sim::receive(&sample(), actual, r)))
                .collect();
            assert_eq!(best(&samples).map(|s| s.baud), Some(actual));
        }
    }

    #[test]
    fn no_wrong_rate_is_ever_convincing() {
        for actual in COMMON_RATES {
            for r in COMMON_RATES.into_iter().filter(|&r| r != actual) {
                let s = at(r, uart_sim::receive(&sample(), actual, r));
                assert!(!s.is_convincing(), "{actual} read at {r}");
            }
        }
    }

    #[test]
    fn binary_or_silent_boards_get_no_suggestion() {
        let mut x = 1u64;
        let noise: Vec<u8> = (0..400)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x >> 24) as u8
            })
            .collect();
        let noisy: Vec<_> = COMMON_RATES.iter().map(|&r| at(r, noise.clone())).collect();
        assert!(best(&noisy).is_none());
        assert!(best(&[at(9600, vec![]), at(115_200, vec![])]).is_none());
    }

    #[test]
    fn equally_readable_rates_keep_the_one_tried_first() {
        let samples = [at(9600, sample()), at(115_200, sample())];
        assert_eq!(best(&samples).map(|s| s.baud), Some(9600));
    }

    #[test]
    fn a_convincing_sample_needs_24_bytes_and_90_percent_readable() {
        assert!(!at(9600, vec![b'a'; 23]).is_convincing());
        assert!(at(9600, vec![b'a'; 24]).is_convincing());
        let mut data = vec![b'a'; 90];
        data.extend([0; 10]);
        assert!(at(9600, data.clone()).is_convincing());
        data.push(0);
        assert!(!at(9600, data).is_convincing());
    }
}
