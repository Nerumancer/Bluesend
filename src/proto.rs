//! Wire protocol for Nullwave.
//!
//! Every BLE characteristic value carries one small packet:
//!
//! ```text
//! +------+--------+---------+---------+---------+
//! | kind | msg_id | index   | total   | data... |
//! | u8   | u8     | u16 LE  | u16 LE  |         |
//! +------+--------+---------+---------+---------+
//! ```
//!
//! A message (text, image, hello) is split into `total` packets with the same
//! `msg_id`. The receiver joins them in order. A BLE notification or write is
//! never larger than the negotiated ATT payload.

/// Custom 128-bit identifiers for the Nullwave GATT service.
pub const SERVICE_UUID: &str = "b1e5e4d2-7c3a-4f6b-9d21-5a8c3e0f4b10";
/// Written by the connecting side (central -> peripheral).
pub const RX_UUID: &str = "b1e5e4d2-7c3a-4f6b-9d21-5a8c3e0f4b11";
/// Notified by the advertising side (peripheral -> central).
pub const TX_UUID: &str = "b1e5e4d2-7c3a-4f6b-9d21-5a8c3e0f4b12";

/// `nw-` + 16 hex digits in the BLE advertisement name.
pub const ADV_PREFIX: &str = "nw-";
pub const ADV_ID_HEX: usize = 16;

pub const HEADER_LEN: usize = 6;
/// Smallest usable ATT payload (default MTU 23 minus the 3 byte ATT header).
pub const MIN_PACKET: usize = 20;
pub const MAX_PACKET: usize = 517;
/// Cap on one reassembled message. Keeps a bad peer from using all memory.
pub const MAX_MESSAGE_BYTES: usize = 32 * 1024;
pub const MAX_NAME_CHARS: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Hello = 1,
    Text = 2,
    Image = 3,
    Ping = 4,
}

impl Kind {
    fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::Hello),
            2 => Some(Self::Text),
            3 => Some(Self::Image),
            4 => Some(Self::Ping),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Hello {
        username: String,
        max_packet: u16,
    },
    Text(String),
    Image(Vec<u8>),
    /// Keepalive. Carries no user data.
    Ping,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Packet {
    kind: Kind,
    msg_id: u8,
    index: u16,
    total: u16,
    data: Vec<u8>,
}

impl Packet {
    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(HEADER_LEN + self.data.len());
        out.push(self.kind as u8);
        out.push(self.msg_id);
        out.extend_from_slice(&self.index.to_le_bytes());
        out.extend_from_slice(&self.total.to_le_bytes());
        out.extend_from_slice(&self.data);
        out
    }

    fn decode(raw: &[u8]) -> Option<Self> {
        if raw.len() < HEADER_LEN {
            return None;
        }
        let kind = Kind::from_u8(raw[0])?;
        let msg_id = raw[1];
        let index = u16::from_le_bytes([raw[2], raw[3]]);
        let total = u16::from_le_bytes([raw[4], raw[5]]);
        if total == 0 || index >= total {
            return None;
        }
        Some(Self {
            kind,
            msg_id,
            index,
            total,
            data: raw[HEADER_LEN..].to_vec(),
        })
    }
}

/// Split one message into packets that each fit in `max_packet` bytes.
/// `max_packet` is the largest characteristic value the link can carry.
pub fn fragment(kind: Kind, msg_id: u8, payload: &[u8], max_packet: usize) -> Vec<Vec<u8>> {
    let max_packet = max_packet.clamp(HEADER_LEN + 1, MAX_PACKET);
    let chunk = max_packet - HEADER_LEN;
    let total = if payload.is_empty() {
        1
    } else {
        payload.len().div_ceil(chunk)
    };
    let total_u16 = total.min(u16::MAX as usize) as u16;
    let mut out = Vec::with_capacity(total);
    for index in 0..total {
        let start = index * chunk;
        let end = (start + chunk).min(payload.len());
        let data = if start < payload.len() {
            payload[start..end].to_vec()
        } else {
            Vec::new()
        };
        out.push(
            Packet {
                kind,
                msg_id,
                index: index as u16,
                total: total_u16,
                data,
            }
            .encode(),
        );
    }
    out
}

/// Payload of a Hello message: `[max_packet u16][username utf-8]`.
pub fn hello_payload(username: &str, max_packet: u16) -> Vec<u8> {
    let name = sanitize_username(username);
    let mut payload = Vec::with_capacity(2 + name.len());
    payload.extend_from_slice(&max_packet.to_le_bytes());
    payload.extend_from_slice(name.as_bytes());
    payload
}

/// Keep names short and free of control characters.
pub fn sanitize_username(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "user".to_string()
    } else {
        trimmed.to_string()
    }
}

fn decode_message(kind: Kind, data: &[u8]) -> Result<Message, String> {
    match kind {
        Kind::Ping => Ok(Message::Ping),
        Kind::Hello => {
            if data.len() < 2 {
                return Err("hello message is too short".into());
            }
            let max_packet = u16::from_le_bytes([data[0], data[1]]);
            let raw_name = String::from_utf8_lossy(&data[2..]);
            Ok(Message::Hello {
                username: sanitize_username(&raw_name),
                max_packet,
            })
        }
        Kind::Text => String::from_utf8(data.to_vec())
            .map(Message::Text)
            .map_err(|_| "text message is not valid UTF-8".to_string()),
        Kind::Image => {
            if data.is_empty() {
                return Err("image message is empty".into());
            }
            if data.len() > MAX_MESSAGE_BYTES {
                return Err("image message is too large".into());
            }
            Ok(Message::Image(data.to_vec()))
        }
    }
}

#[derive(Debug)]
struct Partial {
    kind: Kind,
    msg_id: u8,
    total: u16,
    next: u16,
    data: Vec<u8>,
}

/// Joins incoming packets back into messages. Feed it every characteristic value.
#[derive(Debug)]
pub struct Assembler {
    partial: Option<Partial>,
}

impl Default for Assembler {
    fn default() -> Self {
        Self { partial: None }
    }
}

impl Assembler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.partial = None;
    }

    /// Feed one characteristic value. Returns a message when one is complete.
    pub fn push(&mut self, raw: &[u8]) -> Result<Option<Message>, String> {
        let packet = Packet::decode(raw).ok_or_else(|| "bad packet".to_string())?;
        if packet.kind == Kind::Ping {
            if packet.total != 1 || packet.index != 0 {
                return Err("bad ping packet".into());
            }
            return Ok(Some(Message::Ping));
        }
        if packet.total == 1 {
            self.partial = None;
            return decode_message(packet.kind, &packet.data).map(Some);
        }

        if let Some(partial) = self.partial.as_mut() {
            if partial.kind == packet.kind
                && partial.msg_id == packet.msg_id
                && partial.total == packet.total
            {
                if packet.index != partial.next {
                    self.partial = None;
                    return Err("a fragment went missing".into());
                }
                if partial.data.len() + packet.data.len() > MAX_MESSAGE_BYTES {
                    self.partial = None;
                    return Err("message is too large".into());
                }
                partial.data.extend_from_slice(&packet.data);
                partial.next += 1;
                if partial.next == partial.total {
                    let done = self.partial.take().expect("partial exists");
                    return decode_message(done.kind, &done.data).map(Some);
                }
                return Ok(None);
            }
        }

        if packet.index != 0 {
            self.partial = None;
            return Err("message started in the middle".into());
        }
        if packet.data.len() > MAX_MESSAGE_BYTES {
            return Err("message is too large".into());
        }
        self.partial = Some(Partial {
            kind: packet.kind,
            msg_id: packet.msg_id,
            total: packet.total,
            next: 1,
            data: packet.data,
        });
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragments_fit_the_budget() {
        for max_packet in [MIN_PACKET, 23, 64, 182, MAX_PACKET] {
            let payload = vec![7u8; 500];
            let packets = fragment(Kind::Image, 1, &payload, max_packet);
            assert!(packets.iter().all(|p| p.len() <= max_packet));
            assert_eq!(packets.len(), 500usize.div_ceil(max_packet - HEADER_LEN));
        }
    }

    #[test]
    fn round_trip_hello_text_and_image() {
        for max_packet in [MIN_PACKET, 182] {
            let mut assembler = Assembler::new();

            let hello = hello_payload("alice", 185);
            let mut got = None;
            for packet in fragment(Kind::Hello, 0, &hello, max_packet) {
                if let Some(message) = assembler.push(&packet).unwrap() {
                    got = Some(message);
                }
            }
            assert_eq!(
                got,
                Some(Message::Hello {
                    username: "alice".into(),
                    max_packet: 185
                })
            );

            let text = "hello from the other side — こんにちは".as_bytes();
            let mut got = None;
            for packet in fragment(Kind::Text, 1, text, max_packet) {
                if let Some(message) = assembler.push(&packet).unwrap() {
                    got = Some(message);
                }
            }
            assert_eq!(
                got,
                Some(Message::Text(
                    "hello from the other side — こんにちは".into()
                ))
            );

            let image = vec![0xff, 0xd8, 1, 2, 3, 4, 5, 6, 7, 8, 9];
            let mut got = None;
            for packet in fragment(Kind::Image, 2, &image, max_packet) {
                if let Some(message) = assembler.push(&packet).unwrap() {
                    got = Some(message);
                }
            }
            assert_eq!(got, Some(Message::Image(image)));
        }
    }

    #[test]
    fn empty_payload_makes_one_packet() {
        let packets = fragment(Kind::Ping, 3, &[], MIN_PACKET);
        assert_eq!(packets.len(), 1);
        let mut assembler = Assembler::new();
        assert_eq!(assembler.push(&packets[0]).unwrap(), Some(Message::Ping));
    }

    #[test]
    fn missing_fragment_is_reported() {
        let payload = vec![1u8; 100];
        let packets = fragment(Kind::Text, 5, &payload, MIN_PACKET);
        assert!(packets.len() > 2);
        let mut assembler = Assembler::new();
        assert_eq!(assembler.push(&packets[0]).unwrap(), None);
        assert!(assembler.push(&packets[2]).is_err());
    }

    #[test]
    fn garbage_is_rejected() {
        let mut assembler = Assembler::new();
        assert!(assembler.push(&[]).is_err());
        assert!(assembler.push(&[99, 0, 0, 0, 1, 0]).is_err());
        assert!(assembler.push(&[2, 0, 1, 0, 1, 0, b'x']).is_err());
    }

    #[test]
    fn new_message_drops_an_unfinished_one() {
        let old = fragment(Kind::Text, 1, &[b'a'; 60], MIN_PACKET);
        let new = fragment(Kind::Text, 2, b"fresh", MIN_PACKET);
        let mut assembler = Assembler::new();
        assert_eq!(assembler.push(&old[0]).unwrap(), None);
        assert_eq!(
            assembler.push(&new[0]).unwrap(),
            Some(Message::Text("fresh".into()))
        );
    }
}
