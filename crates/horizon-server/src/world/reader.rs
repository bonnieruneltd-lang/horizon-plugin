//! Bounded payload cursor for the world codecs.
//!
//! Deliberately private: `world::palette`/`world::section` expose byte-slice
//! entry points instead of this type, so no cursor vocabulary leaks into the
//! public API. Every read checks the remaining length before touching memory,
//! so a truncated payload is an error and never a panic.

use super::WorldError;
use horizon_core::wire::VarInt;

/// A cursor over one payload body.
#[derive(Debug, Clone)]
pub(crate) struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub(crate) fn position(&self) -> usize {
        self.pos
    }

    pub(crate) fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], WorldError> {
        let available = self.remaining();
        if available < count {
            return Err(WorldError::Truncated {
                needed: count,
                available,
            });
        }
        let slice = &self.bytes[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice)
    }

    pub(crate) fn advance(&mut self, count: usize) -> Result<(), WorldError> {
        self.take(count).map(|_| ())
    }

    /// The unconsumed bytes. Used for the NBT fields, whose length is only known
    /// after parsing: `horizon_nbt::read_named` reads exactly one tag from a
    /// cursor, and the cursor position is the number of bytes to consume.
    pub(crate) fn rest(&self) -> &'a [u8] {
        &self.bytes[self.pos..]
    }

    pub(crate) fn u8(&mut self) -> Result<u8, WorldError> {
        Ok(self.take(1)?[0])
    }

    pub(crate) fn u16(&mut self) -> Result<u16, WorldError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    pub(crate) fn i16(&mut self) -> Result<i16, WorldError> {
        Ok(self.u16()? as i16)
    }

    pub(crate) fn i32(&mut self) -> Result<i32, WorldError> {
        let bytes = self.take(4)?;
        Ok(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    pub(crate) fn i64(&mut self) -> Result<i64, WorldError> {
        let bytes = self.take(8)?;
        let mut array = [0u8; 8];
        array.copy_from_slice(bytes);
        Ok(i64::from_be_bytes(array))
    }

    pub(crate) fn bool(&mut self) -> Result<bool, WorldError> {
        Ok(self.u8()? != 0)
    }

    /// Reads a VarInt and returns it, rejecting a value that does not fit the
    /// `i32` every protocol VarInt field is (the reader already rejects
    /// overlong encodings).
    pub(crate) fn var_int(&mut self) -> Result<i32, WorldError> {
        let (value, used) = VarInt::read_from(&self.bytes[self.pos..])?;
        self.pos += used;
        Ok(value.value())
    }

    /// Requires the payload to be fully consumed.
    pub(crate) fn finish(self) -> Result<(), WorldError> {
        if self.pos == self.bytes.len() {
            Ok(())
        } else {
            Err(WorldError::TrailingBytes(self.bytes.len() - self.pos))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_are_bounded_and_report_what_was_needed() {
        let mut reader = Reader::new(&[0x00, 0x01]);
        assert_eq!(reader.u8(), Ok(0));
        assert_eq!(
            reader.i32(),
            Err(WorldError::Truncated {
                needed: 4,
                available: 1
            })
        );
        assert_eq!(reader.remaining(), 1, "a failed read consumes nothing");
        assert_eq!(
            Reader::new(&[]).var_int(),
            Err(WorldError::Wire(horizon_core::wire::WireError::Truncated {
                needed: 5,
                available: 0
            }))
        );
        assert_eq!(Reader::new(&[]).finish(), Ok(()));
        assert_eq!(Reader::new(&[0x01]).u8().map(|_| ()), Ok(()));
        assert_eq!(
            Reader::new(&[0x01]).finish(),
            Err(WorldError::TrailingBytes(1))
        );
        let mut reader = Reader::new(&[0x01, 0x02]);
        assert_eq!(reader.u8(), Ok(1));
        assert_eq!(reader.finish(), Err(WorldError::TrailingBytes(1)));
    }
}
