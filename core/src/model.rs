use serde::Serialize;

use crate::byte_text;

pub type Time = chrono::DateTime<chrono::Local>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ViewMode {
    Auto,
    Text,
    Hex,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    Rx,
    Tx,
    Info,
    /// The byte stream starts afresh: what follows does not continue what came before.
    /// Its data is a notice to show.
    StreamStart,
}

/// Something that happened on the link: bytes in, bytes out, or a notice for the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkEvent {
    pub time: Time,
    pub kind: EventKind,
    pub data: Vec<u8>,
}

impl LinkEvent {
    pub fn info(time: Time, message: &str) -> Self {
        Self {
            time,
            kind: EventKind::Info,
            data: message.into(),
        }
    }

    pub fn stream_start(time: Time, message: &str) -> Self {
        Self {
            time,
            kind: EventKind::StreamStart,
            data: message.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    Text,
    Hex,
    Sent,
    Info,
}

/// One display line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub time: Time,
    pub kind: LineKind,
    /// Exactly what arrived.
    pub raw: Vec<u8>,
}

impl Line {
    /// `raw`, except that a text line's line ending is left out.
    pub fn body(&self) -> &[u8] {
        let mut body = self.raw.as_slice();
        if self.kind == LineKind::Text {
            body = body.strip_suffix(b"\n").unwrap_or(body);
            body = body.strip_suffix(b"\r").unwrap_or(body);
        }
        body
    }

    /// The body as it is shown.
    pub fn content(&self) -> String {
        match self.kind {
            LineKind::Hex => byte_text::hex(self.body()),
            _ => byte_text::text(self.body()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Local;

    #[test]
    fn notices_carry_their_message_and_kind() {
        let t = Local::now();
        let info = LinkEvent::info(t, "Disconnected");
        assert_eq!(
            (info.time, info.kind, info.data),
            (t, EventKind::Info, b"Disconnected".to_vec())
        );
        let up = LinkEvent::stream_start(t, "Connected");
        assert_eq!(
            (up.time, up.kind, up.data),
            (t, EventKind::StreamStart, b"Connected".to_vec())
        );
    }

    #[test]
    fn a_text_body_leaves_out_one_line_ending() {
        let body = |kind, raw: &[u8]| {
            Line {
                time: Local::now(),
                kind,
                raw: raw.to_vec(),
            }
            .body()
            .to_vec()
        };
        assert_eq!(body(LineKind::Text, b"a\r\n"), b"a");
        assert_eq!(body(LineKind::Text, b"a\r"), b"a");
        assert_eq!(body(LineKind::Text, b"a\n\n"), b"a\n");
        assert_eq!(body(LineKind::Sent, b"a\r\n"), b"a\r\n");
        assert_eq!(body(LineKind::Hex, b"a\n"), b"a\n");
    }

    #[test]
    fn content_is_hex_for_hex_lines_and_text_otherwise() {
        let content = |kind| {
            Line {
                time: Local::now(),
                kind,
                raw: b"A".to_vec(),
            }
            .content()
        };
        assert_eq!(content(LineKind::Text), "A");
        assert_eq!(content(LineKind::Hex), crate::byte_text::hex(b"A"));
    }

    #[test]
    fn modes_and_kinds_serialize_in_lowercase() {
        assert_eq!(serde_json::to_string(&ViewMode::Auto).unwrap(), "\"auto\"");
        assert_eq!(serde_json::to_string(&LineKind::Sent).unwrap(), "\"sent\"");
    }
}
