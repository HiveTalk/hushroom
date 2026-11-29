//! Deterministic little-endian value-move binary wire codec (`anthos-graph::codec`).
//!
//! Used across Anthos local persistence stores (`anthos-graph`, `anthos-agent`, `anthos-state`)
//! for compact, dependency-free binary serialization without external `bincode` overhead.

use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodecError {
    UnexpectedEof,
    InvalidTag(u8),
    InvalidUtf8,
}

impl std::fmt::Display for CodecError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "unexpected end of binary wire frame"),
            Self::InvalidTag(tag) => write!(f, "invalid binary codec tag 0x{tag:02x}"),
            Self::InvalidUtf8 => write!(f, "invalid UTF-8 byte slice in binary frame"),
        }
    }
}

impl std::error::Error for CodecError {}

/// Compact little-endian binary serialization trait (`encode_to` / `decode_from`).
pub trait WireCodec: Sized {
    fn encode_to(&self, out: &mut Vec<u8>);
    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError>;

    fn encode_vec(&self) -> Vec<u8> {
        let mut buf = Vec::with_capacity(64);
        self.encode_to(&mut buf);
        buf
    }

    fn decode_slice(mut bytes: &[u8]) -> Result<Self, CodecError> {
        Self::decode_from(&mut bytes)
    }
}

impl WireCodec for bool {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.push(u8::from(*self));
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        let (&b, rest) = cursor.split_first().ok_or(CodecError::UnexpectedEof)?;
        *cursor = rest;
        match b {
            0 => Ok(false),
            1 => Ok(true),
            other => Err(CodecError::InvalidTag(other)),
        }
    }
}

impl WireCodec for u8 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.push(*self);
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        let (&b, rest) = cursor.split_first().ok_or(CodecError::UnexpectedEof)?;
        *cursor = rest;
        Ok(b)
    }
}

impl WireCodec for u16 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        if cursor.len() < 2 {
            return Err(CodecError::UnexpectedEof);
        }
        let (head, rest) = cursor.split_at(2);
        *cursor = rest;
        Ok(u16::from_le_bytes([head[0], head[1]]))
    }
}

impl WireCodec for u32 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        if cursor.len() < 4 {
            return Err(CodecError::UnexpectedEof);
        }
        let (head, rest) = cursor.split_at(4);
        *cursor = rest;
        Ok(u32::from_le_bytes([head[0], head[1], head[2], head[3]]))
    }
}

impl WireCodec for i32 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        if cursor.len() < 4 {
            return Err(CodecError::UnexpectedEof);
        }
        let (head, rest) = cursor.split_at(4);
        *cursor = rest;
        Ok(i32::from_le_bytes([head[0], head[1], head[2], head[3]]))
    }
}

impl WireCodec for u64 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        if cursor.len() < 8 {
            return Err(CodecError::UnexpectedEof);
        }
        let (head, rest) = cursor.split_at(8);
        *cursor = rest;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(head);
        Ok(u64::from_le_bytes(arr))
    }
}

impl WireCodec for i64 {
    fn encode_to(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.to_le_bytes());
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        if cursor.len() < 8 {
            return Err(CodecError::UnexpectedEof);
        }
        let (head, rest) = cursor.split_at(8);
        *cursor = rest;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(head);
        Ok(i64::from_le_bytes(arr))
    }
}

impl WireCodec for String {
    fn encode_to(&self, out: &mut Vec<u8>) {
        let bytes = self.as_bytes();
        (bytes.len() as u32).encode_to(out);
        out.extend_from_slice(bytes);
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        let len = u32::decode_from(cursor)? as usize;
        if cursor.len() < len {
            return Err(CodecError::UnexpectedEof);
        }
        let (head, rest) = cursor.split_at(len);
        *cursor = rest;
        std::str::from_utf8(head)
            .map(str::to_owned)
            .map_err(|_| CodecError::InvalidUtf8)
    }
}

impl<T: WireCodec> WireCodec for Vec<T> {
    fn encode_to(&self, out: &mut Vec<u8>) {
        (self.len() as u32).encode_to(out);
        for item in self {
            item.encode_to(out);
        }
    }

    fn decode_from(cursor: &mut &[u8]) -> Result<Self, CodecError> {
        let count = u32::decode_from(cursor)? as usize;
        if count > 65_536 {
            return Err(CodecError::UnexpectedEof);
        }
        let mut items = Vec::with_capacity(count.min(256));
        for _ in 0..count {
            items.push(T::decode_from(cursor)?);
        }
        Ok(items)
    }
}

/// Formats up to `max_bytes` of a binary frame as compact hex (`01 14 00 00 ...`).
pub fn format_wire_preview(bytes: &[u8], max_bytes: usize) -> String {
    let take = bytes.len().min(max_bytes);
    let mut out = String::with_capacity(take * 3 + 8);
    for (idx, b) in bytes.iter().take(take).enumerate() {
        if idx > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{b:02x}");
    }
    if bytes.len() > max_bytes {
        let _ = write!(out, " … (+{}B)", bytes.len() - max_bytes);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_primitives_and_strings_little_endian() {
        let mut buf = Vec::new();
        true.encode_to(&mut buf);
        (-42i32).encode_to(&mut buf);
        9001u64.encode_to(&mut buf);
        (-1_700_000_000_000i64).encode_to(&mut buf);
        "anthos|native".to_string().encode_to(&mut buf);

        let mut slice = buf.as_slice();
        assert!(bool::decode_from(&mut slice).unwrap());
        assert_eq!(i32::decode_from(&mut slice).unwrap(), -42);
        assert_eq!(u64::decode_from(&mut slice).unwrap(), 9001);
        assert_eq!(i64::decode_from(&mut slice).unwrap(), -1_700_000_000_000);
        assert_eq!(String::decode_from(&mut slice).unwrap(), "anthos|native");
        assert!(slice.is_empty());
    }
}
