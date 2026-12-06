//! RFC 8446 / RFC 9420 TLS presentation-language reader and writer (with QUIC-style VarInts).

use thiserror::Error;

pub const MAX_OPAQUE_SIZE: usize = 1_048_576;

#[derive(Debug, Error)]
pub enum TlsError {
    #[error("TLS decode underflow: need {need} bytes, have {have} at position {pos}")]
    Underflow {
        need: usize,
        have: usize,
        pos: usize,
    },
    #[error("TLS opaque field length {0} exceeds maximum {MAX_OPAQUE_SIZE}")]
    OpaqueTooLarge(usize),
    #[error("TLS varint value out of range: {0}")]
    VarIntRange(usize),
    #[error("TLS varint {0} is not written in its shortest form")]
    VarIntNotShortest(usize),
    #[error("unsupported TLS VarInt prefix: 0x{0:02x}")]
    BadVarIntPrefix(u8),
    #[error("invalid TLS enum or discriminant: {0}")]
    InvalidValue(String),
    #[error("trailing {0} unread bytes in TLS buffer")]
    TrailingBytes(usize),
}

pub trait TlsEncode {
    fn encode_tls(&self, w: &mut TlsWriter);

    fn to_tls_bytes(&self) -> Vec<u8> {
        let mut w = TlsWriter::default();
        self.encode_tls(&mut w);
        w.into_bytes()
    }
}

#[derive(Clone, Debug, Default)]
pub struct TlsWriter {
    buf: Vec<u8>,
}

impl TlsWriter {
    pub fn with_capacity(cap: usize) -> Self {
        Self {
            buf: Vec::with_capacity(cap),
        }
    }

    pub fn put_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    pub fn put_u16(&mut self, v: u16) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn put_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn put_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_be_bytes());
    }

    pub fn put_bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    pub fn put_varint(&mut self, len: usize) {
        if len < 64 {
            self.put_u8(len as u8);
        } else if len < 16_384 {
            self.put_u16((len as u16) | 0x4000);
        } else {
            self.put_u32((len as u32) | 0x8000_0000);
        }
    }

    pub fn put_opaque1(&mut self, data: &[u8]) {
        debug_assert!(data.len() <= u8::MAX as usize);
        self.put_u8(data.len() as u8);
        self.put_bytes(data);
    }

    pub fn put_opaque2(&mut self, data: &[u8]) {
        debug_assert!(data.len() <= u16::MAX as usize);
        self.put_u16(data.len() as u16);
        self.put_bytes(data);
    }

    pub fn put_opaque4(&mut self, data: &[u8]) {
        self.put_u32(data.len() as u32);
        self.put_bytes(data);
    }

    pub fn put_opaque_varint(&mut self, data: &[u8]) {
        self.put_varint(data.len());
        self.put_bytes(data);
    }

    pub fn put_vector_varint<T: TlsEncode>(&mut self, items: &[T]) {
        let mut inner = TlsWriter::default();
        for item in items {
            item.encode_tls(&mut inner);
        }
        self.put_opaque_varint(inner.as_slice());
    }

    pub fn put_vector_varint_fn<F>(&mut self, f: F)
    where
        F: FnOnce(&mut TlsWriter),
    {
        let mut inner = TlsWriter::default();
        f(&mut inner);
        self.put_opaque_varint(inner.as_slice());
    }

    pub fn put_optional<T: TlsEncode>(&mut self, val: Option<&T>) {
        match val {
            Some(v) => {
                self.put_u8(1);
                v.encode_tls(self);
            }
            None => self.put_u8(0),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        &self.buf
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    pub fn len(&self) -> usize {
        self.buf.len()
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }
}

pub struct TlsReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> TlsReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    pub fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    pub fn has_remaining(&self) -> bool {
        self.pos < self.data.len()
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    fn check(&self, need: usize) -> Result<(), TlsError> {
        let have = self.remaining();
        if have < need {
            Err(TlsError::Underflow {
                need,
                have,
                pos: self.pos,
            })
        } else {
            Ok(())
        }
    }

    pub fn read_u8(&mut self) -> Result<u8, TlsError> {
        self.check(1)?;
        let b = self.data[self.pos];
        self.pos += 1;
        Ok(b)
    }

    pub fn read_u16(&mut self) -> Result<u16, TlsError> {
        self.check(2)?;
        let v = u16::from_be_bytes([self.data[self.pos], self.data[self.pos + 1]]);
        self.pos += 2;
        Ok(v)
    }

    pub fn read_u32(&mut self) -> Result<u32, TlsError> {
        self.check(4)?;
        let v = u32::from_be_bytes([
            self.data[self.pos],
            self.data[self.pos + 1],
            self.data[self.pos + 2],
            self.data[self.pos + 3],
        ]);
        self.pos += 4;
        Ok(v)
    }

    pub fn read_u64(&mut self) -> Result<u64, TlsError> {
        self.check(8)?;
        let mut arr = [0u8; 8];
        arr.copy_from_slice(&self.data[self.pos..self.pos + 8]);
        self.pos += 8;
        Ok(u64::from_be_bytes(arr))
    }

    pub fn read_bytes(&mut self, count: usize) -> Result<Vec<u8>, TlsError> {
        self.check(count)?;
        let slice = &self.data[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice.to_vec())
    }

    pub fn read_remaining_bytes(&mut self) -> Vec<u8> {
        let slice = &self.data[self.pos..];
        self.pos = self.data.len();
        slice.to_vec()
    }

    /// A length, in one, two or four bytes. Only the shortest form that
    /// holds the number is taken (RFC 9420, section 2.1.2): a longer one is
    /// a second spelling of the same message, which a signature made over
    /// the first spelling would still cover.
    pub fn read_varint(&mut self) -> Result<usize, TlsError> {
        let first = self.read_u8()?;
        let (val, least) = match first >> 6 {
            0 => (usize::from(first), 0),
            1 => {
                let b1 = self.read_u8()?;
                (((usize::from(first & 0x3F)) << 8) | usize::from(b1), 1 << 6)
            }
            2 => {
                let b1 = self.read_u8()?;
                let b2 = self.read_u8()?;
                let b3 = self.read_u8()?;
                let val = ((usize::from(first & 0x3F)) << 24)
                    | (usize::from(b1) << 16)
                    | (usize::from(b2) << 8)
                    | usize::from(b3);
                (val, 1 << 14)
            }
            _ => return Err(TlsError::BadVarIntPrefix(first)),
        };
        if val < least {
            return Err(TlsError::VarIntNotShortest(val));
        }
        Ok(val)
    }

    pub fn read_opaque1(&mut self) -> Result<Vec<u8>, TlsError> {
        let len = usize::from(self.read_u8()?);
        self.read_bytes(len)
    }

    pub fn read_opaque2(&mut self) -> Result<Vec<u8>, TlsError> {
        let len = usize::from(self.read_u16()?);
        if len > MAX_OPAQUE_SIZE {
            return Err(TlsError::OpaqueTooLarge(len));
        }
        self.read_bytes(len)
    }

    pub fn read_opaque_varint(&mut self) -> Result<Vec<u8>, TlsError> {
        let len = self.read_varint()?;
        if len > MAX_OPAQUE_SIZE {
            return Err(TlsError::OpaqueTooLarge(len));
        }
        self.read_bytes(len)
    }

    pub fn read_vector_varint<T, E, F>(&mut self, mut read_item: F) -> Result<Vec<T>, E>
    where
        E: From<TlsError>,
        F: FnMut(&mut TlsReader<'_>) -> Result<T, E>,
    {
        let vec_bytes = self.read_opaque_varint()?;
        let mut inner = TlsReader::new(&vec_bytes);
        let mut out = Vec::new();
        while inner.has_remaining() {
            out.push(read_item(&mut inner)?);
        }
        Ok(out)
    }

    pub fn read_optional<T, E, F>(&mut self, mut read_val: F) -> Result<Option<T>, E>
    where
        E: From<TlsError>,
        F: FnMut(&mut TlsReader<'_>) -> Result<T, E>,
    {
        let present = self.read_u8()?;
        if present == 1 {
            Ok(Some(read_val(self)?))
        } else {
            Ok(None)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_length_is_read_only_in_its_shortest_form() {
        let shortest: [(&[u8], usize); 5] = [
            (&[0x00], 0),
            (&[0x3f], 63),
            (&[0x40, 0x40], 64),
            (&[0x7f, 0xff], 16_383),
            (&[0x80, 0x00, 0x40, 0x00], 16_384),
        ];
        for (bytes, value) in shortest {
            assert_eq!(TlsReader::new(bytes).read_varint().unwrap(), value);
        }
        let longer: [&[u8]; 4] = [
            &[0x40, 0x02],
            &[0x40, 0x3f],
            &[0x80, 0x00, 0x00, 0x02],
            &[0x80, 0x00, 0x3f, 0xff],
        ];
        for bytes in longer {
            assert!(
                matches!(
                    TlsReader::new(bytes).read_varint(),
                    Err(TlsError::VarIntNotShortest(_))
                ),
                "{bytes:02x?} was read"
            );
        }
        for value in [0, 63, 64, 16_383, 16_384, 1_000_000] {
            let mut w = TlsWriter::default();
            w.put_varint(value);
            assert_eq!(TlsReader::new(w.as_slice()).read_varint().unwrap(), value);
        }
    }
}
