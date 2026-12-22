/// Parses "AA 55 0D", "aa550d" or "0xAA,0x55". `None` if anything else is in there, or nothing is.
pub fn parse(text: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    for token in text.split([' ', ',', ';']).filter(|t| !t.is_empty()) {
        let (digits, prefixed) = match token
            .strip_prefix("0x")
            .or_else(|| token.strip_prefix("0X"))
        {
            Some(rest) => (rest, true),
            None => (token, false),
        };
        let digits = if prefixed && digits.len() == 1 {
            format!("0{digits}")
        } else {
            digits.to_string()
        };
        if digits.is_empty()
            || digits.len() % 2 != 0
            || !digits.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return None;
        }
        for i in (0..digits.len()).step_by(2) {
            bytes.push(u8::from_str_radix(&digits[i..i + 2], 16).ok()?);
        }
    }
    (!bytes.is_empty()).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_common_spellings() {
        let cases: [(&str, &[u8]); 3] = [
            ("AA 55 0d", &[0xAA, 0x55, 0x0D]),
            ("aa550D", &[0xAA, 0x55, 0x0D]),
            ("0xAA,0x5", &[0xAA, 0x05]),
        ];
        for (s, expected) in cases {
            assert_eq!(parse(s).as_deref(), Some(expected), "{s:?}");
        }
    }

    #[test]
    fn rejects_everything_else() {
        // The last two: a sign is not a digit, and a non-ASCII character must not panic.
        for s in ["", "GG", "AA5", "0x", "+A", "a°b"] {
            assert_eq!(parse(s), None, "{s:?}");
        }
    }
}
