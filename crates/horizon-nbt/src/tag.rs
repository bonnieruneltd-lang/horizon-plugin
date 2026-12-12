use std::collections::BTreeMap;

pub const TAG_END: u8 = 0;
pub const TAG_BYTE: u8 = 1;
pub const TAG_SHORT: u8 = 2;
pub const TAG_INT: u8 = 3;
pub const TAG_LONG: u8 = 4;
pub const TAG_FLOAT: u8 = 5;
pub const TAG_DOUBLE: u8 = 6;
pub const TAG_BYTE_ARRAY: u8 = 7;
pub const TAG_STRING: u8 = 8;
pub const TAG_LIST: u8 = 9;
pub const TAG_COMPOUND: u8 = 10;
pub const TAG_INT_ARRAY: u8 = 11;
pub const TAG_LONG_ARRAY: u8 = 12;

/// One NBT payload. Compounds use a `BTreeMap` so encoding is deterministic.
#[derive(Debug, Clone, PartialEq)]
pub enum NbtTag {
    End,
    Byte(i8),
    Short(i16),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    ByteArray(Vec<u8>),
    String(String),
    List(Vec<NbtTag>),
    Compound(BTreeMap<String, NbtTag>),
    IntArray(Vec<i32>),
    LongArray(Vec<i64>),
}

/// A named root tag (the unit written to disk).
#[derive(Debug, Clone, PartialEq)]
pub struct NamedTag {
    pub name: String,
    pub tag: NbtTag,
}

impl NamedTag {
    pub fn new(name: impl Into<String>, tag: NbtTag) -> Self {
        Self {
            name: name.into(),
            tag,
        }
    }

    pub fn root(tag: NbtTag) -> Self {
        Self::new("", tag)
    }
}

impl NbtTag {
    pub fn type_id(&self) -> u8 {
        match self {
            NbtTag::End => TAG_END,
            NbtTag::Byte(_) => TAG_BYTE,
            NbtTag::Short(_) => TAG_SHORT,
            NbtTag::Int(_) => TAG_INT,
            NbtTag::Long(_) => TAG_LONG,
            NbtTag::Float(_) => TAG_FLOAT,
            NbtTag::Double(_) => TAG_DOUBLE,
            NbtTag::ByteArray(_) => TAG_BYTE_ARRAY,
            NbtTag::String(_) => TAG_STRING,
            NbtTag::List(_) => TAG_LIST,
            NbtTag::Compound(_) => TAG_COMPOUND,
            NbtTag::IntArray(_) => TAG_INT_ARRAY,
            NbtTag::LongArray(_) => TAG_LONG_ARRAY,
        }
    }

    pub fn compound(entries: impl IntoIterator<Item = (impl Into<String>, NbtTag)>) -> Self {
        NbtTag::Compound(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    pub fn empty_compound() -> Self {
        NbtTag::Compound(BTreeMap::new())
    }

    pub fn as_compound(&self) -> Option<&BTreeMap<String, NbtTag>> {
        match self {
            NbtTag::Compound(map) => Some(map),
            _ => None,
        }
    }

    pub fn as_compound_mut(&mut self) -> Option<&mut BTreeMap<String, NbtTag>> {
        match self {
            NbtTag::Compound(map) => Some(map),
            _ => None,
        }
    }

    pub fn get(&self, key: &str) -> Option<&NbtTag> {
        self.as_compound().and_then(|m| m.get(key))
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut NbtTag> {
        self.as_compound_mut().and_then(|m| m.get_mut(key))
    }

    pub fn insert(&mut self, key: impl Into<String>, value: NbtTag) -> Option<NbtTag> {
        self.as_compound_mut()
            .expect("insert called on a non-compound NBT tag")
            .insert(key.into(), value)
    }

    pub fn remove(&mut self, key: &str) -> Option<NbtTag> {
        self.as_compound_mut().and_then(|m| m.remove(key))
    }

    pub fn get_i8(&self, key: &str) -> Option<i8> {
        match self.get(key) {
            Some(NbtTag::Byte(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn get_i16(&self, key: &str) -> Option<i16> {
        match self.get(key) {
            Some(NbtTag::Short(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn get_i32(&self, key: &str) -> Option<i32> {
        match self.get(key) {
            Some(NbtTag::Int(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn get_i64(&self, key: &str) -> Option<i64> {
        match self.get(key) {
            Some(NbtTag::Long(v)) => Some(*v),
            _ => None,
        }
    }

    pub fn get_str(&self, key: &str) -> Option<&str> {
        match self.get(key) {
            Some(NbtTag::String(v)) => Some(v),
            _ => None,
        }
    }

    pub fn get_list(&self, key: &str) -> Option<&[NbtTag]> {
        match self.get(key) {
            Some(NbtTag::List(v)) => Some(v),
            _ => None,
        }
    }

    pub fn get_compound(&self, key: &str) -> Option<&BTreeMap<String, NbtTag>> {
        self.get(key).and_then(NbtTag::as_compound)
    }
}
