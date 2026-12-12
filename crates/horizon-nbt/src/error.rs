use thiserror::Error;

#[derive(Debug, Error)]
pub enum NbtError {
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("unknown NBT tag id {0}")]
    InvalidTag(u8),
    #[error("unexpected end of NBT payload")]
    UnexpectedEof,
    #[error("nesting deeper than {0} levels")]
    DepthLimit(usize),
    #[error("length limit exceeded: {0} items/bytes")]
    LengthLimit(u64),
    #[error("invalid modified UTF-8 in NBT string")]
    Utf8,
    #[error("string longer than the u16 length prefix allows")]
    StringTooLong,
    #[error("trailing bytes after NBT payload")]
    TrailingBytes,
    #[error("list element tag id {element} does not match list type {declared}")]
    HeterogeneousList { declared: u8, element: u8 },
}
