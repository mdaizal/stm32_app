//! Turns arbitrary bytes into strings that are safe to show: no control character survives.

use std::fmt::Write;

use unicode_general_category::{GeneralCategory, get_general_category};

pub const HEX_ROW: usize = 16;

/// UTF-8 text, with control bytes as symbols (␛) and undecodable bytes as `<B0>`.
pub fn text(mut bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    while !bytes.is_empty() {
        let (c, len) = decode(bytes);
        match c {
            Some('\t') => out.push_str("    "),
            Some(c @ '\0'..='\x1F') => out.extend(char::from_u32(0x2400 + u32::from(c))),
            Some('\x7F') => out.push('\u{2421}'),
            Some(c) if is_printable(c) => out.push(c),
            _ => {
                out.push('<');
                push_hex(&mut out, &bytes[..len]);
                out.push('>');
            }
        }
        bytes = &bytes[len..];
    }
    out
}

/// One hex row with its printable ASCII beside it.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(HEX_ROW * 4 + 2);
    push_hex(&mut out, bytes);
    while out.len() < HEX_ROW * 3 - 1 {
        out.push(' ');
    }
    out.push_str(" |");
    out.extend(bytes.iter().map(|&b| {
        if (0x20..0x7F).contains(&b) {
            char::from(b)
        } else {
            '.'
        }
    }));
    out.push('|');
    out
}

/// Number of bytes that would not occur in ordinary firmware text output.
pub fn count_unreadable(mut bytes: &[u8]) -> usize {
    let mut bad = 0;
    while !bytes.is_empty() {
        let (readable, len) = next_is_readable(bytes);
        if !readable {
            bad += len;
        }
        bytes = &bytes[len..];
    }
    bad
}

/// Index just past the last unreadable byte, or 0 if all are readable.
pub fn end_of_unreadable(bytes: &[u8]) -> usize {
    let (mut i, mut end) = (0, 0);
    while i < bytes.len() {
        let (readable, len) = next_is_readable(&bytes[i..]);
        i += len;
        if !readable {
            end = i;
        }
    }
    end
}

/// True when the last bytes are the start of a UTF-8 character that has not fully arrived.
pub fn has_incomplete_tail(bytes: &[u8]) -> bool {
    // The last byte that is not a continuation byte starts the last character.
    let start = bytes.iter().rposition(|&b| b & 0xC0 != 0x80);
    match start {
        Some(i) if bytes.len() - i <= 3 => std::str::from_utf8(&bytes[i..])
            .is_err_and(|e| e.valid_up_to() == 0 && e.error_len().is_none()),
        _ => false,
    }
}

/// The first character of `bytes` (`None` if it cannot be decoded) and the number of bytes it takes.
/// `bytes` must not be empty.
fn decode(bytes: &[u8]) -> (Option<char>, usize) {
    let head = &bytes[..bytes.len().min(4)];
    let valid = match std::str::from_utf8(head) {
        Ok(s) => s,
        Err(e) if e.valid_up_to() > 0 => {
            std::str::from_utf8(&head[..e.valid_up_to()]).unwrap_or_default()
        }
        // No error length means the character is cut off: it takes all that is left.
        Err(e) => return (None, e.error_len().unwrap_or(head.len())),
    };
    match valid.chars().next() {
        Some(c) => (Some(c), c.len_utf8()),
        None => (None, 1),
    }
}

fn next_is_readable(bytes: &[u8]) -> (bool, usize) {
    let (c, len) = decode(bytes);
    let readable = c.is_some_and(|c| {
        matches!(c, '\t' | '\r' | '\n' | '\x1B' | '\x07' | '\x08' | '\x0C') || is_printable(c)
    });
    (readable, len)
}

fn is_printable(c: char) -> bool {
    use GeneralCategory::*;
    !matches!(
        get_general_category(c),
        Control | Format | Surrogate | PrivateUse | Unassigned | LineSeparator | ParagraphSeparator
    )
}

/// Appends the bytes as space-separated pairs of hex digits.
fn push_hex(out: &mut String, bytes: &[u8]) {
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{b:02X}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_possible_byte_is_visible_and_harmless() {
        for b in 0..=255u8 {
            for s in [text(&[b]), hex(&[b])] {
                assert!(!s.is_empty());
                assert!(!s.chars().any(char::is_control), "byte {b:#04X} gave {s:?}");
            }
        }
    }

    #[test]
    fn escape_sequences_are_shown_not_executed() {
        assert_eq!(text(b"\x1b[31mERR\x1b[0m"), "␛[31mERR␛[0m");
    }

    #[test]
    fn direction_overrides_are_escaped() {
        assert_eq!(text("a\u{202E}b".as_bytes()), "a<E2 80 AE>b");
    }

    #[test]
    fn hex_row_layout() {
        let expected = format!("AA 55 41 0A{} |.UA.|", " ".repeat(36));
        assert_eq!(hex(&[0xAA, 0x55, 0x41, 0x0A]), expected);
    }

    #[test]
    fn a_cut_off_character_is_one_group_and_counts_as_incomplete() {
        assert_eq!(text(b"a\xE2\x80"), "a<E2 80>");
        assert!(has_incomplete_tail(b"a\xE2\x80"));
        assert!(has_incomplete_tail(b"\xF0\x9F\x98"));
        assert!(!has_incomplete_tail("a°".as_bytes()));
        assert!(!has_incomplete_tail(b"a\xB0"));
        assert!(!has_incomplete_tail(b""));
    }

    #[test]
    fn unreadable_bytes_are_counted_and_located() {
        assert_eq!(count_unreadable(b"ok\t\r\n\x1b\x07\x08\x0c"), 0);
        assert_eq!(count_unreadable(b"a\x00b\xFFc"), 2);
        assert_eq!(end_of_unreadable(b"a\x00b\xFFc"), 4);
        assert_eq!(end_of_unreadable(b"abc"), 0);
    }
}
