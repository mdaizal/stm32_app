//! Simulates an 8N1 receiver listening at the wrong speed. Used by demo mode and the tests.

pub fn receive(sent: &[u8], sender_baud: u32, receiver_baud: u32) -> Vec<u8> {
    // Time is measured in sender bits. The line idles high; a start bit is low, a stop bit high.
    let level = |t: f64| {
        let bit = t.floor();
        if bit < 0.0 || bit >= (sent.len() * 10) as f64 {
            return true;
        }
        let bit = bit as usize;
        let pos = bit % 10;
        pos == 9 || (pos != 0 && (sent[bit / 10] >> (pos - 1)) & 1 != 0)
    };

    let rx_bit = f64::from(sender_baud) / f64::from(receiver_baud);
    let step = rx_bit.min(1.0) / 16.0;
    let end = (sent.len() * 10) as f64;
    let mut received = Vec::new();
    let mut t = -1.0;
    while t < end {
        while t < end && !level(t) {
            t += step; // wait for idle
        }
        while t < end && level(t) {
            t += step; // wait for a start bit
        }
        if t >= end {
            break;
        }
        let mut value = 0u8;
        for i in 0..8 {
            if level(t + rx_bit * (1.5 + f64::from(i))) {
                value |= 1 << i;
            }
        }
        received.push(value);
        t += rx_bit * 9.5;
    }
    received
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simulated_uart_at_the_right_rate_is_lossless() {
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(receive(&all, 115_200, 115_200), all);
    }
}
