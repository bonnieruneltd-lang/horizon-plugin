use crate::error::NbtError;
use crate::tag::*;
use std::io::{Read, Write};

const MAX_DEPTH: usize = 512;
const MAX_ELEMENTS: u64 = 16_777_216;
const MAX_STRING_BYTES: usize = u16::MAX as usize;

/// Encodes a named root tag to bytes (uncompressed).
pub fn to_bytes(named: &NamedTag) -> Vec<u8> {
    let mut out = Vec::new();
    write_named(&mut out, named).expect("writing to a Vec cannot fail");
    out
}

/// Decodes an uncompressed named root tag, rejecting trailing bytes.
pub fn from_bytes(bytes: &[u8]) -> Result<NamedTag, NbtError> {
    let mut reader = Reader::new(bytes);
    let named = reader.named(0)?;
    if reader.has_more()? {
        return Err(NbtError::TrailingBytes);
    }
    Ok(named)
}

pub fn read_named<R: Read>(mut reader: R) -> Result<NamedTag, NbtError> {
    Reader::new(&mut reader).named(0)
}

pub fn write_named<W: Write>(writer: &mut W, named: &NamedTag) -> Result<(), NbtError> {
    writer.write_all(&[named.tag.type_id()])?;
    write_string(writer, &named.name)?;
    write_payload(writer, &named.tag)
}

pub fn read_gzip(path: &std::path::Path) -> Result<NamedTag, NbtError> {
    let file = std::fs::File::open(path)?;
    read_named(flate2::read::GzDecoder::new(file))
}

pub fn write_gzip(path: &std::path::Path, named: &NamedTag) -> Result<(), NbtError> {
    let file = std::fs::File::create(path)?;
    let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
    write_named(&mut encoder, named)?;
    encoder.finish()?;
    Ok(())
}

struct Reader<R> {
    inner: R,
    consumed: u64,
}

impl<R: Read> Reader<R> {
    fn new(inner: R) -> Self {
        Self { inner, consumed: 0 }
    }

    fn take(&mut self, n: usize) -> Result<Vec<u8>, NbtError> {
        if n as u64 > MAX_ELEMENTS {
            return Err(NbtError::LengthLimit(n as u64));
        }
        let mut buf = vec![0u8; n];
        self.inner.read_exact(&mut buf).map_err(|e| {
            if e.kind() == std::io::ErrorKind::UnexpectedEof {
                NbtError::UnexpectedEof
            } else {
                NbtError::Io(e)
            }
        })?;
        self.consumed += n as u64;
        Ok(buf)
    }

    fn u8(&mut self) -> Result<u8, NbtError> {
        Ok(self.take(1)?[0])
    }

    fn i8(&mut self) -> Result<i8, NbtError> {
        Ok(self.u8()? as i8)
    }

    fn u16(&mut self) -> Result<u16, NbtError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn i16(&mut self) -> Result<i16, NbtError> {
        Ok(self.u16()? as i16)
    }

    fn i32(&mut self) -> Result<i32, NbtError> {
        let b = self.take(4)?;
        Ok(i32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn i64(&mut self) -> Result<i64, NbtError> {
        let b = self.take(8)?;
        Ok(i64::from_be_bytes([
            b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7],
        ]))
    }

    fn f32(&mut self) -> Result<f32, NbtError> {
        Ok(f32::from_bits(self.i32()? as u32))
    }

    fn f64(&mut self) -> Result<f64, NbtError> {
        Ok(f64::from_bits(self.i64()? as u64))
    }

    fn string(&mut self) -> Result<String, NbtError> {
        let len = self.u16()? as usize;
        if len > MAX_STRING_BYTES {
            return Err(NbtError::StringTooLong);
        }
        let bytes = self.take(len)?;
        decode_modified_utf8(&bytes)
    }
}

impl<R: Read> Reader<R> {
    fn has_more(&mut self) -> Result<bool, NbtError> {
        let mut probe = [0u8; 1];
        match self.inner.read(&mut probe) {
            Ok(0) => Ok(false),
            Ok(_) => Ok(true),
            Err(e) => Err(NbtError::Io(e)),
        }
    }
}

impl<R: Read> Reader<R> {
    /// Reads a tag type + name + payload (root and list-of-compound style).
    fn named(&mut self, depth: usize) -> Result<NamedTag, NbtError> {
        let tag = self.u8()?;
        if tag == TAG_END {
            return Ok(NamedTag::root(NbtTag::End));
        }
        let name = self.string()?;
        let tag = self.payload(tag, depth)?;
        Ok(NamedTag { name, tag })
    }

    fn payload(&mut self, tag: u8, depth: usize) -> Result<NbtTag, NbtError> {
        if depth > MAX_DEPTH {
            return Err(NbtError::DepthLimit(MAX_DEPTH));
        }
        Ok(match tag {
            TAG_BYTE => NbtTag::Byte(self.i8()?),
            TAG_SHORT => NbtTag::Short(self.i16()?),
            TAG_INT => NbtTag::Int(self.i32()?),
            TAG_LONG => NbtTag::Long(self.i64()?),
            TAG_FLOAT => NbtTag::Float(self.f32()?),
            TAG_DOUBLE => NbtTag::Double(self.f64()?),
            TAG_BYTE_ARRAY => {
                let len = self.i32()?;
                if len < 0 {
                    return Err(NbtError::LengthLimit(0));
                }
                NbtTag::ByteArray(self.take(len as usize)?)
            }
            TAG_STRING => NbtTag::String(self.string()?),
            TAG_LIST => {
                let element = self.u8()?;
                let len = self.i32()?;
                if len < 0 {
                    return Err(NbtError::LengthLimit(0));
                }
                if len == 0 {
                    NbtTag::List(Vec::new())
                } else {
                    if element == TAG_END {
                        return Err(NbtError::HeterogeneousList {
                            declared: element,
                            element: TAG_END,
                        });
                    }
                    if len as u64 > MAX_ELEMENTS {
                        return Err(NbtError::LengthLimit(len as u64));
                    }
                    let mut items = Vec::with_capacity((len as usize).min(4096));
                    for _ in 0..len {
                        items.push(self.payload(element, depth + 1)?);
                    }
                    NbtTag::List(items)
                }
            }
            TAG_COMPOUND => {
                let mut map = std::collections::BTreeMap::new();
                loop {
                    let element = self.u8()?;
                    if element == TAG_END {
                        break;
                    }
                    let name = self.string()?;
                    let value = self.payload(element, depth + 1)?;
                    map.insert(name, value);
                }
                NbtTag::Compound(map)
            }
            TAG_INT_ARRAY => {
                let len = self.i32()?;
                if len < 0 {
                    return Err(NbtError::LengthLimit(0));
                }
                let mut out = Vec::with_capacity((len as usize).min(4096));
                for _ in 0..len {
                    out.push(self.i32()?);
                }
                NbtTag::IntArray(out)
            }
            TAG_LONG_ARRAY => {
                let len = self.i32()?;
                if len < 0 {
                    return Err(NbtError::LengthLimit(0));
                }
                let mut out = Vec::with_capacity((len as usize).min(4096));
                for _ in 0..len {
                    out.push(self.i64()?);
                }
                NbtTag::LongArray(out)
            }
            other => return Err(NbtError::InvalidTag(other)),
        })
    }
}

fn write_payload<W: Write>(writer: &mut W, tag: &NbtTag) -> Result<(), NbtError> {
    match tag {
        NbtTag::End => {}
        NbtTag::Byte(v) => writer.write_all(&[*v as u8])?,
        NbtTag::Short(v) => writer.write_all(&v.to_be_bytes())?,
        NbtTag::Int(v) => writer.write_all(&v.to_be_bytes())?,
        NbtTag::Long(v) => writer.write_all(&v.to_be_bytes())?,
        NbtTag::Float(v) => writer.write_all(&v.to_bits().to_be_bytes())?,
        NbtTag::Double(v) => writer.write_all(&v.to_bits().to_be_bytes())?,
        NbtTag::ByteArray(items) => {
            writer.write_all(&(items.len() as i32).to_be_bytes())?;
            writer.write_all(items)?;
        }
        NbtTag::String(value) => write_string(writer, value)?,
        NbtTag::List(items) => {
            let element = items.first().map_or(TAG_END, NbtTag::type_id);
            writer.write_all(&[element])?;
            writer.write_all(&(items.len() as i32).to_be_bytes())?;
            for item in items {
                if item.type_id() != element {
                    return Err(NbtError::HeterogeneousList {
                        declared: element,
                        element: item.type_id(),
                    });
                }
                write_payload(writer, item)?;
            }
        }
        NbtTag::Compound(map) => {
            for (name, value) in map {
                writer.write_all(&[value.type_id()])?;
                write_string(writer, name)?;
                write_payload(writer, value)?;
            }
            writer.write_all(&[TAG_END])?;
        }
        NbtTag::IntArray(items) => {
            writer.write_all(&(items.len() as i32).to_be_bytes())?;
            for item in items {
                writer.write_all(&item.to_be_bytes())?;
            }
        }
        NbtTag::LongArray(items) => {
            writer.write_all(&(items.len() as i32).to_be_bytes())?;
            for item in items {
                writer.write_all(&item.to_be_bytes())?;
            }
        }
    }
    Ok(())
}

fn write_string<W: Write>(writer: &mut W, value: &str) -> Result<(), NbtError> {
    let bytes = encode_modified_utf8(value)?;
    if bytes.len() > MAX_STRING_BYTES {
        return Err(NbtError::StringTooLong);
    }
    writer.write_all(&(bytes.len() as u16).to_be_bytes())?;
    writer.write_all(&bytes)?;
    Ok(())
}

/// Java `DataOutput.writeUTF` encoding: NUL is `C0 80`, supplementary code
/// points are encoded as two 3-byte surrogate halves.
pub(crate) fn encode_modified_utf8(value: &str) -> Result<Vec<u8>, NbtError> {
    let mut out = Vec::with_capacity(value.len());
    for ch in value.chars() {
        let cp = ch as u32;
        match cp {
            0x0000 => out.extend_from_slice(&[0xC0, 0x80]),
            0x0001..=0x007F => out.push(cp as u8),
            0x0080..=0x07FF => {
                out.push(0xC0 | (cp >> 6) as u8);
                out.push(0x80 | (cp & 0x3F) as u8);
            }
            0x0800..=0xFFFF => {
                out.push(0xE0 | (cp >> 12) as u8);
                out.push(0x80 | ((cp >> 6) & 0x3F) as u8);
                out.push(0x80 | (cp & 0x3F) as u8);
            }
            _ => {
                let cp = cp - 0x1_0000;
                let hi = 0xD800 + (cp >> 10);
                let lo = 0xDC00 + (cp & 0x3FF);
                for s in [hi, lo] {
                    out.push(0xE0 | (s >> 12) as u8);
                    out.push(0x80 | ((s >> 6) & 0x3F) as u8);
                    out.push(0x80 | (s & 0x3F) as u8);
                }
            }
        }
    }
    if out.len() > MAX_STRING_BYTES {
        return Err(NbtError::StringTooLong);
    }
    Ok(out)
}

/// Java `DataInput.readUTF` decoding.
pub(crate) fn decode_modified_utf8(bytes: &[u8]) -> Result<String, NbtError> {
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        if b0 < 0x80 {
            if b0 == 0 {
                return Err(NbtError::Utf8);
            }
            out.push(b0 as char);
            i += 1;
        } else if b0 & 0xE0 == 0xC0 {
            let b1 = *bytes.get(i + 1).ok_or(NbtError::Utf8)?;
            if b1 & 0xC0 != 0x80 {
                return Err(NbtError::Utf8);
            }
            let cp = (((b0 & 0x1F) as u32) << 6) | (b1 & 0x3F) as u32;
            if cp == 0 {
                out.push('\0');
            } else if cp < 0x80 {
                return Err(NbtError::Utf8);
            } else {
                out.push(char::from_u32(cp).ok_or(NbtError::Utf8)?);
            }
            i += 2;
        } else if b0 & 0xF0 == 0xE0 {
            let b1 = *bytes.get(i + 1).ok_or(NbtError::Utf8)?;
            let b2 = *bytes.get(i + 2).ok_or(NbtError::Utf8)?;
            if b1 & 0xC0 != 0x80 || b2 & 0xC0 != 0x80 {
                return Err(NbtError::Utf8);
            }
            let mut cp =
                (((b0 & 0x0F) as u32) << 12) | (((b1 & 0x3F) as u32) << 6) | (b2 & 0x3F) as u32;
            i += 3;
            if (0xD800..=0xDBFF).contains(&cp) {
                // Surrogate pair: each half is a separate 3-byte sequence.
                if i + 2 >= bytes.len() {
                    return Err(NbtError::Utf8);
                }
                let c0 = bytes[i];
                let c1 = bytes[i + 1];
                let c2 = bytes[i + 2];
                if c0 & 0xF0 != 0xE0 || c1 & 0xC0 != 0x80 || c2 & 0xC0 != 0x80 {
                    return Err(NbtError::Utf8);
                }
                let lo =
                    (((c0 & 0x0F) as u32) << 12) | (((c1 & 0x3F) as u32) << 6) | (c2 & 0x3F) as u32;
                if !(0xDC00..=0xDFFF).contains(&lo) {
                    return Err(NbtError::Utf8);
                }
                cp = 0x1_0000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                i += 3;
            } else if (0xDC00..=0xDFFF).contains(&cp) {
                return Err(NbtError::Utf8);
            }
            out.push(char::from_u32(cp).ok_or(NbtError::Utf8)?);
        } else {
            return Err(NbtError::Utf8);
        }
    }
    Ok(out)
}
