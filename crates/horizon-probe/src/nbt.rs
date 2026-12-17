//! A minimal **skipper** for network NBT: it walks the tag structure and
//! returns where it ended, without allocating the tree.
//!
//! Written from the documented tag layout (protocol 763, network NBT):
//!
//! ```text
//! named tag   tag type (u8), name (u16 BE length + UTF-8), payload
//! TAG_List    element type (u8), i32 BE count, count payloads
//! TAG_*_Array i32 BE length, length * element bytes
//! TAG_Compound repeated named tags, terminated by TAG_End (0x00)
//! ```
//!
//! The join packet's dimension codec is the largest thing a 763 server sends
//! before the world, and the probe only needs two facts about it: it is one
//! well-formed compound, and it ends exactly where the next field starts. A
//! skipper answers both while refusing the shapes a hostile codec uses to burn
//! the client: unbounded nesting (`depth <= 512`), negative lengths, and lists
//! whose element type or count cannot be satisfied by the remaining bytes.
//!
//! The only allocation is the bounded root-key summary (at most
//! [`MAX_ROOT_KEYS`] names, each at most [`MAX_KEY_BYTES`]), which the join test
//! uses to check that the codec declares the registries a 763 client needs.
//! Nothing recurses past [`MAX_DEPTH`], so a hostile codec cannot overflow the
//! probe's stack either.

use std::fmt;

/// Deepest compound/list nesting a codec may use. Vanilla's own codec is six
/// levels deep; 512 is far past it and still small enough to bound recursion.
pub const MAX_DEPTH: usize = 512;
/// Largest element count accepted for one list or array tag before the payload
/// is even skipped (the remaining-bytes check bounds it further).
pub const MAX_ELEMENTS: i64 = 1 << 20;
/// Root keys recorded for the summary.
pub const MAX_ROOT_KEYS: usize = 32;
/// Longest root key name recorded verbatim.
pub const MAX_KEY_BYTES: usize = 64;

pub const TAG_END: u8 = 0x00;
pub const TAG_BYTE: u8 = 0x01;
pub const TAG_SHORT: u8 = 0x02;
pub const TAG_INT: u8 = 0x03;
pub const TAG_LONG: u8 = 0x04;
pub const TAG_FLOAT: u8 = 0x05;
pub const TAG_DOUBLE: u8 = 0x06;
pub const TAG_BYTE_ARRAY: u8 = 0x07;
pub const TAG_STRING: u8 = 0x08;
pub const TAG_LIST: u8 = 0x09;
pub const TAG_COMPOUND: u8 = 0x0a;
pub const TAG_INT_ARRAY: u8 = 0x0b;
pub const TAG_LONG_ARRAY: u8 = 0x0c;

/// A structural failure in the NBT stream. Every variant is reachable from
/// untrusted bytes and none of them panics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NbtError {
    /// Fewer bytes than the layout needs.
    Truncated { needed: usize, available: usize },
    /// A tag type outside `0x00..=0x0c`, or `TAG_End` where a value is required.
    UnknownTagType { tag: u8 },
    /// A negative list/array length.
    NegativeLength { tag: u8, length: i32 },
    /// Nesting deeper than [`MAX_DEPTH`].
    TooDeep { depth: usize, max: usize },
    /// A list/array longer than [`MAX_ELEMENTS`] or than the bytes can hold.
    TooManyElements { tag: u8, count: i64 },
    /// A list of `TAG_End` with a positive count: no element has a payload.
    EmptyListElement { count: i32 },
    /// The root tag of a network NBT value must be a compound.
    NotCompound { tag: u8 },
    /// Bytes left over after the root tag ended.
    TrailingBytes(usize),
}

impl fmt::Display for NbtError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated { needed, available } => {
                write!(
                    f,
                    "truncated NBT: needed {needed} bytes, {available} available"
                )
            }
            Self::UnknownTagType { tag } => write!(f, "unknown NBT tag type {tag:#04x}"),
            Self::NegativeLength { tag, length } => {
                write!(f, "negative length {length} for tag {tag:#04x}")
            }
            Self::TooDeep { depth, max } => {
                write!(f, "NBT nesting depth {depth} exceeds the {max} bound")
            }
            Self::TooManyElements { tag, count } => {
                write!(
                    f,
                    "tag {tag:#04x} declares {count} elements, over the bound"
                )
            }
            Self::EmptyListElement { count } => {
                write!(f, "list of TAG_End with count {count}")
            }
            Self::NotCompound { tag } => {
                write!(f, "network NBT root is tag {tag:#04x}, not a compound")
            }
            Self::TrailingBytes(count) => write!(f, "{count} trailing bytes after the NBT value"),
        }
    }
}

impl std::error::Error for NbtError {}

/// What the skipper saw. This is metadata, not the tree.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NbtSummary {
    /// Bytes the whole value (tag type, root name, payload) occupied.
    pub consumed: usize,
    /// Deepest compound/list nesting seen, the root compound counting as 1.
    pub max_depth: usize,
    /// Tag payloads visited, the root included.
    pub tags: usize,
    /// The root tag type; [`TAG_COMPOUND`] for a valid network NBT value.
    pub root_type: u8,
    /// Root compound entries: `(name, tag type, count)` where `count` is the
    /// element count of a list/array and 0 otherwise. Bounded by
    /// [`MAX_ROOT_KEYS`] and [`MAX_KEY_BYTES`] to stay a summary.
    pub root_keys: Vec<(String, u8, i64)>,
    /// Small root long arrays, retained for wire-semantic checks such as chunk
    /// heightmaps. Arrays larger than 64 entries remain summarized by count only.
    pub root_long_arrays: Vec<(String, Vec<i64>)>,
}

impl NbtSummary {
    /// The tag type of the first root entry called `name`.
    pub fn root_tag(&self, name: &str) -> Option<u8> {
        self.root_keys
            .iter()
            .find(|(key, _, _)| key == name)
            .map(|(_, tag, _)| *tag)
    }

    /// The element count of the first root array/list called `name`.
    pub fn root_count(&self, name: &str) -> Option<i64> {
        self.root_keys
            .iter()
            .find(|(key, _, _)| key == name)
            .map(|(_, _, count)| *count)
    }

    /// Values of a small root long array called `name`.
    pub fn root_long_array(&self, name: &str) -> Option<&[i64]> {
        self.root_long_arrays
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, values)| values.as_slice())
    }

    /// Root key names, in wire order.
    pub fn names(&self) -> Vec<&str> {
        self.root_keys
            .iter()
            .map(|(name, _, _)| name.as_str())
            .collect()
    }
}

struct Skipper<'a> {
    input: &'a [u8],
    pos: usize,
    max_depth: usize,
    max_depth_seen: usize,
    tags: usize,
    root_keys: Vec<(String, u8, i64)>,
    root_long_arrays: Vec<(String, Vec<i64>)>,
}

/// Skips exactly one network NBT value, requiring it to consume `input`
/// entirely, and reports what was there.
pub fn skip_exactly(input: &[u8]) -> Result<NbtSummary, NbtError> {
    let summary = skip_prefix(input)?;
    if summary.consumed != input.len() {
        return Err(NbtError::TrailingBytes(input.len() - summary.consumed));
    }
    Ok(summary)
}

/// Skips one network NBT value that is the *prefix* of `input` (a packet field
/// followed by more fields), and reports how many bytes it consumed.
pub fn skip_prefix(input: &[u8]) -> Result<NbtSummary, NbtError> {
    skip_prefix_with_depth(input, MAX_DEPTH)
}

/// [`skip_prefix`] with a caller-chosen depth bound.
pub fn skip_prefix_with_depth(input: &[u8], max_depth: usize) -> Result<NbtSummary, NbtError> {
    let mut skipper = Skipper {
        input,
        pos: 0,
        max_depth,
        max_depth_seen: 0,
        tags: 0,
        root_keys: Vec::new(),
        root_long_arrays: Vec::new(),
    };
    let root_type = skipper.u8()?;
    if root_type != TAG_COMPOUND {
        return Err(NbtError::NotCompound { tag: root_type });
    }
    skipper.name()?;
    skipper.payload(TAG_COMPOUND, 1)?;
    Ok(NbtSummary {
        consumed: skipper.pos,
        max_depth: skipper.max_depth_seen,
        tags: skipper.tags,
        root_type,
        root_keys: skipper.root_keys,
        root_long_arrays: skipper.root_long_arrays,
    })
}

/// [`skip_exactly`] with a caller-chosen depth bound, so a test can prove the
/// bound is enforced rather than assume it.
pub fn skip_with_depth(input: &[u8], max_depth: usize) -> Result<NbtSummary, NbtError> {
    let summary = skip_prefix_with_depth(input, max_depth)?;
    if summary.consumed != input.len() {
        return Err(NbtError::TrailingBytes(input.len() - summary.consumed));
    }
    Ok(summary)
}

impl<'a> Skipper<'a> {
    fn remaining(&self) -> usize {
        self.input.len() - self.pos
    }

    fn take(&mut self, count: usize) -> Result<&'a [u8], NbtError> {
        if self.remaining() < count {
            return Err(NbtError::Truncated {
                needed: count,
                available: self.remaining(),
            });
        }
        let slice = &self.input[self.pos..self.pos + count];
        self.pos += count;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, NbtError> {
        Ok(self.take(1)?[0])
    }

    fn u16_be(&mut self) -> Result<u16, NbtError> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn i32_be(&mut self) -> Result<i32, NbtError> {
        let bytes = self.take(4)?;
        Ok(i32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Reads a name (u16 BE length + bytes) and returns it undecoded.
    fn name(&mut self) -> Result<&'a [u8], NbtError> {
        let length = self.u16_be()? as usize;
        self.take(length)
    }

    fn record_root_key(&mut self, name: &[u8], tag: u8, count: i64) {
        if self.root_keys.len() >= MAX_ROOT_KEYS || name.len() > MAX_KEY_BYTES {
            return;
        }
        let name = std::str::from_utf8(name)
            .map(str::to_owned)
            .unwrap_or_else(|_| "<non-utf8>".to_string());
        self.root_keys.push((name, tag, count));
    }

    fn record_root_long_array(&mut self, name: &[u8], values: Option<Vec<i64>>) {
        let Some(values) = values else {
            return;
        };
        if self.root_long_arrays.len() >= MAX_ROOT_KEYS || name.len() > MAX_KEY_BYTES {
            return;
        }
        let name = std::str::from_utf8(name)
            .map(str::to_owned)
            .unwrap_or_else(|_| "<non-utf8>".to_string());
        self.root_long_arrays.push((name, values));
    }
}

impl<'a> Skipper<'a> {
    /// Skips the payload of `tag`; `depth` is this value's own nesting depth
    /// (the root compound is depth 1, its children depth 2). Returns the element
    /// count for list/array tags, 0 otherwise.
    fn payload(&mut self, tag: u8, depth: usize) -> Result<i64, NbtError> {
        self.tags += 1;
        match tag {
            TAG_BYTE => {
                self.take(1)?;
                Ok(0)
            }
            TAG_SHORT => {
                self.take(2)?;
                Ok(0)
            }
            TAG_INT | TAG_FLOAT => {
                self.take(4)?;
                Ok(0)
            }
            TAG_LONG | TAG_DOUBLE => {
                self.take(8)?;
                Ok(0)
            }
            TAG_BYTE_ARRAY => self.array(TAG_BYTE_ARRAY, 1),
            TAG_INT_ARRAY => self.array(TAG_INT_ARRAY, 4),
            TAG_LONG_ARRAY => self.array(TAG_LONG_ARRAY, 8),
            TAG_STRING => {
                let length = self.u16_be()? as usize;
                self.take(length)?;
                Ok(length as i64)
            }
            TAG_LIST => {
                let element = self.u8()?;
                if element == TAG_END {
                    let count = self.i32_be()?;
                    if count != 0 {
                        return Err(NbtError::EmptyListElement { count });
                    }
                    return Ok(0);
                }
                if element > TAG_LONG_ARRAY {
                    return Err(NbtError::UnknownTagType { tag: element });
                }
                let count = self.count(TAG_LIST)?;
                self.enter(depth)?;
                for _ in 0..count {
                    self.payload(element, depth + 1)?;
                }
                Ok(count)
            }
            TAG_COMPOUND => {
                self.enter(depth)?;
                loop {
                    let tag = self.u8()?;
                    if tag == TAG_END {
                        return Ok(0);
                    }
                    if tag > TAG_LONG_ARRAY {
                        return Err(NbtError::UnknownTagType { tag });
                    }
                    let name = self.name()?;
                    let count = if depth == 1 && tag == TAG_LONG_ARRAY {
                        let (count, values) = self.root_long_array()?;
                        self.record_root_long_array(name, values);
                        count
                    } else {
                        self.payload(tag, depth + 1)?
                    };
                    if depth == 1 {
                        self.record_root_key(name, tag, count);
                    }
                }
            }
            _ => Err(NbtError::UnknownTagType { tag }),
        }
    }

    /// Reads a non-negative element count for a list or array.
    fn count(&mut self, tag: u8) -> Result<i64, NbtError> {
        let count = self.i32_be()?;
        if count < 0 {
            return Err(NbtError::NegativeLength { tag, length: count });
        }
        if i64::from(count) > MAX_ELEMENTS {
            return Err(NbtError::TooManyElements {
                tag,
                count: i64::from(count),
            });
        }
        Ok(i64::from(count))
    }

    /// Skips a byte/int/long array payload: `element_bytes` per element, sized
    /// from the declared length and bounded by the bytes that remain.
    fn array(&mut self, tag: u8, element_bytes: usize) -> Result<i64, NbtError> {
        let count = self.count(tag)?;
        let needed = count
            .checked_mul(element_bytes as i64)
            .ok_or(NbtError::TooManyElements { tag, count })?;
        if needed > self.remaining() as i64 {
            return Err(NbtError::Truncated {
                needed: needed as usize,
                available: self.remaining(),
            });
        }
        self.take(needed as usize)?;
        Ok(count)
    }

    /// Reads a root long array, retaining only values from arrays of at most 64
    /// elements so a summary never turns a large untrusted array into an
    /// allocation.
    fn root_long_array(&mut self) -> Result<(i64, Option<Vec<i64>>), NbtError> {
        self.tags += 1;
        let count = self.count(TAG_LONG_ARRAY)?;
        let needed = count.checked_mul(8).ok_or(NbtError::TooManyElements {
            tag: TAG_LONG_ARRAY,
            count,
        })?;
        if needed > self.remaining() as i64 {
            return Err(NbtError::Truncated {
                needed: needed as usize,
                available: self.remaining(),
            });
        }
        if count > 64 {
            self.take(needed as usize)?;
            return Ok((count, None));
        }
        let mut values = Vec::with_capacity(count as usize);
        for _ in 0..count {
            let bytes = self.take(8)?;
            values.push(i64::from_be_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ]));
        }
        Ok((count, Some(values)))
    }

    fn enter(&mut self, depth: usize) -> Result<(), NbtError> {
        if depth > self.max_depth {
            return Err(NbtError::TooDeep {
                depth,
                max: self.max_depth,
            });
        }
        if depth > self.max_depth_seen {
            self.max_depth_seen = depth;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(super) fn put_name(out: &mut Vec<u8>, text: &str) {
        out.extend_from_slice(&(text.len() as u16).to_be_bytes());
        out.extend_from_slice(text.as_bytes());
    }

    pub(super) fn put_entry(out: &mut Vec<u8>, tag: u8, entry: &str) {
        out.push(tag);
        put_name(out, entry);
    }

    pub(super) fn compound(out: &mut Vec<u8>, entry: &str) {
        put_entry(out, TAG_COMPOUND, entry);
    }

    /// One compound exercising every tag type, including nested and empty
    /// containers.
    pub(super) fn kitchen_sink() -> Vec<u8> {
        let mut out = Vec::new();
        compound(&mut out, "");
        put_entry(&mut out, TAG_BYTE, "byte");
        out.push(0x7f);
        put_entry(&mut out, TAG_SHORT, "short");
        out.extend_from_slice(&0x1234u16.to_be_bytes());
        put_entry(&mut out, TAG_INT, "int");
        out.extend_from_slice(&763i32.to_be_bytes());
        put_entry(&mut out, TAG_LONG, "long");
        out.extend_from_slice(&i64::MIN.to_be_bytes());
        put_entry(&mut out, TAG_FLOAT, "float");
        out.extend_from_slice(&1.5f32.to_be_bytes());
        put_entry(&mut out, TAG_DOUBLE, "double");
        out.extend_from_slice(&(-2.25f64).to_be_bytes());
        put_entry(&mut out, TAG_BYTE_ARRAY, "bytes");
        out.extend_from_slice(&3i32.to_be_bytes());
        out.extend_from_slice(&[1, 2, 3]);
        put_entry(&mut out, TAG_STRING, "string");
        put_name(&mut out, "hello");
        put_entry(&mut out, TAG_LIST, "list");
        out.push(TAG_INT);
        out.extend_from_slice(&3i32.to_be_bytes());
        out.extend_from_slice(&[0u8; 12]);
        compound(&mut out, "nested");
        put_entry(&mut out, TAG_STRING, "inner");
        put_name(&mut out, "hi");
        out.push(TAG_END);
        put_entry(&mut out, TAG_LIST, "empty");
        out.push(TAG_END);
        out.extend_from_slice(&0i32.to_be_bytes());
        put_entry(&mut out, TAG_INT_ARRAY, "ints");
        out.extend_from_slice(&2i32.to_be_bytes());
        out.extend_from_slice(&[0u8; 8]);
        put_entry(&mut out, TAG_LONG_ARRAY, "longs");
        out.extend_from_slice(&1i32.to_be_bytes());
        out.extend_from_slice(&[0u8; 8]);
        out.push(TAG_END);
        out
    }

    /// `levels` nested compounds (root included), each with an empty name.
    fn nested(levels: usize) -> Vec<u8> {
        let mut out = Vec::new();
        compound(&mut out, "");
        for _ in 1..levels {
            compound(&mut out, "");
        }
        out.resize(out.len() + levels, TAG_END);
        out
    }

    #[test]
    fn skips_every_tag_type_and_reports_the_root_shape() {
        let bytes = kitchen_sink();
        let summary = skip_exactly(&bytes).expect("the kitchen sink is well formed");
        assert_eq!(summary.consumed, bytes.len(), "consumed every byte");
        assert_eq!(summary.root_type, TAG_COMPOUND);
        assert_eq!(summary.max_depth, 2, "root compound and one nested level");
        assert_eq!(summary.root_tag("byte"), Some(TAG_BYTE));
        assert_eq!(summary.root_tag("string"), Some(TAG_STRING));
        assert_eq!(summary.root_tag("nested"), Some(TAG_COMPOUND));
        assert_eq!(summary.root_count("bytes"), Some(3), "byte-array length");
        assert_eq!(summary.root_count("ints"), Some(2));
        assert_eq!(summary.root_count("longs"), Some(1));
        assert_eq!(summary.root_long_array("longs"), Some(&[0][..]));
        assert_eq!(summary.root_count("list"), Some(3));
        assert_eq!(summary.root_count("empty"), Some(0));
        assert!(summary.root_tag("absent").is_none());
        assert_eq!(summary.names().len(), 13);
    }

    #[test]
    fn root_long_array_values_are_retained_only_when_small() {
        let mut out = Vec::new();
        compound(&mut out, "");
        put_entry(&mut out, TAG_LONG_ARRAY, "heightmap");
        out.extend_from_slice(&65i32.to_be_bytes());
        for value in 0..65i64 {
            out.extend_from_slice(&value.to_be_bytes());
        }
        out.push(TAG_END);

        let summary = skip_exactly(&out).expect("bounded long array");
        assert_eq!(summary.root_count("heightmap"), Some(65));
        assert!(
            summary.root_long_array("heightmap").is_none(),
            "large arrays are summarized without retaining their contents"
        );
    }

    #[test]
    fn depth_512_is_accepted_and_513_is_refused() {
        let ok = nested(MAX_DEPTH);
        let summary = skip_exactly(&ok).expect("512 levels are inside the bound");
        assert_eq!(summary.max_depth, MAX_DEPTH);

        let too_deep = nested(MAX_DEPTH + 1);
        assert_eq!(
            skip_exactly(&too_deep),
            Err(NbtError::TooDeep {
                depth: MAX_DEPTH + 1,
                max: MAX_DEPTH
            })
        );
    }

    #[test]
    fn a_hostile_nest_is_refused_at_the_bound_not_at_the_stack_limit() {
        // 100 000 declared levels: the walker must stop at 512, which also
        // proves recursion stays bounded on the probe's own stack.
        let hostile = nested(100_000);
        assert_eq!(
            skip_exactly(&hostile),
            Err(NbtError::TooDeep {
                depth: MAX_DEPTH + 1,
                max: MAX_DEPTH
            })
        );
        // The custom bound is honoured too, so the default above is a bound
        // and not a coincidence.
        assert_eq!(
            skip_with_depth(&nested(4), 3),
            Err(NbtError::TooDeep { depth: 4, max: 3 })
        );
    }

    #[test]
    fn negative_and_oversized_lengths_are_refused() {
        let mut out = Vec::new();
        compound(&mut out, "");
        put_entry(&mut out, TAG_BYTE_ARRAY, "a");
        out.extend_from_slice(&(-1i32).to_be_bytes());
        out.push(TAG_END);
        assert_eq!(
            skip_exactly(&out),
            Err(NbtError::NegativeLength {
                tag: TAG_BYTE_ARRAY,
                length: -1
            })
        );

        let mut out = Vec::new();
        compound(&mut out, "");
        put_entry(&mut out, TAG_LIST, "l");
        out.push(TAG_BYTE);
        out.extend_from_slice(&(-7i32).to_be_bytes());
        out.push(TAG_END);
        assert_eq!(
            skip_exactly(&out),
            Err(NbtError::NegativeLength {
                tag: TAG_LIST,
                length: -7
            })
        );

        let mut out = Vec::new();
        compound(&mut out, "");
        put_entry(&mut out, TAG_INT_ARRAY, "a");
        out.extend_from_slice(&(MAX_ELEMENTS as i32).to_be_bytes());
        out.push(TAG_END);
        assert!(matches!(
            skip_exactly(&out),
            Err(NbtError::Truncated { .. })
        ));
    }

    #[test]
    fn hostile_list_shapes_are_refused() {
        let mut out = Vec::new();
        compound(&mut out, "");
        put_entry(&mut out, TAG_LIST, "end");
        out.push(TAG_END);
        out.extend_from_slice(&4i32.to_be_bytes());
        out.push(TAG_END);
        assert_eq!(
            skip_exactly(&out),
            Err(NbtError::EmptyListElement { count: 4 })
        );

        let mut out = Vec::new();
        compound(&mut out, "");
        put_entry(&mut out, TAG_LIST, "bad");
        out.push(0x0d);
        out.extend_from_slice(&1i32.to_be_bytes());
        out.push(TAG_END);
        assert_eq!(
            skip_exactly(&out),
            Err(NbtError::UnknownTagType { tag: 0x0d })
        );
    }

    #[test]
    fn truncation_trailing_bytes_and_the_root_type_are_pinned() {
        let bytes = kitchen_sink();
        assert!(matches!(
            skip_exactly(&bytes[..bytes.len() - 1]),
            Err(NbtError::Truncated { .. })
        ));

        let mut with_trailer = bytes;
        with_trailer.push(0x00);
        assert_eq!(skip_exactly(&with_trailer), Err(NbtError::TrailingBytes(1)));

        let mut root = Vec::new();
        put_entry(&mut root, TAG_INT, "");
        root.extend_from_slice(&0i32.to_be_bytes());
        assert_eq!(
            skip_exactly(&root),
            Err(NbtError::NotCompound { tag: TAG_INT })
        );
    }

    #[test]
    fn skip_prefix_stops_at_the_end_of_the_value() {
        let mut bytes = kitchen_sink();
        let nbt_len = bytes.len();
        bytes.extend_from_slice(b"TAIL");
        let summary = skip_prefix(&bytes).expect("prefix skip");
        assert_eq!(summary.consumed, nbt_len, "stops before the trailing field");
    }
}
