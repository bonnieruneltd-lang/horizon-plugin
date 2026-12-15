//! A minimal, independent JSON reader for the status body.
//!
//! The probe is not allowed to add `serde_json`, and substring matching is not
//! an assertion: `{"motd":"x"}` would "contain" the right fields. This parser
//! is small (objects, arrays, strings with escapes and surrogate pairs,
//! numbers, booleans, null) and rejects trailing garbage, so a status body that
//! is not valid JSON fails the test that reads it.

/// A parsed JSON value. Field order is preserved; lookups are linear, which is
/// fine for a status document.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

/// A parse failure with the byte offset that caused it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError(pub String);

impl std::fmt::Display for JsonError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for JsonError {}

/// Maximum nesting the parser accepts, so a hostile body cannot recurse the
/// probe into a stack overflow.
const MAX_DEPTH: usize = 64;

impl Value {
    /// Parses a complete JSON document; trailing non-whitespace is an error.
    pub fn parse(text: &str) -> Result<Self, JsonError> {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            pos: 0,
            depth: 0,
        };
        let value = parser.parse_value()?;
        parser.skip_whitespace();
        if parser.pos != parser.bytes.len() {
            return Err(parser.error("trailing bytes after the JSON document"));
        }
        Ok(value)
    }

    /// Object lookup; `None` for a non-object or a missing key.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Self::Object(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    /// Dashed path lookup: `get_path("version.protocol")`.
    pub fn get_path(&self, path: &str) -> Option<&Value> {
        let mut current = self;
        for segment in path.split('.') {
            current = current.get(segment)?;
        }
        Some(current)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(text) => Some(text),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Number(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        self.as_f64()
            .filter(|value| *value >= 0.0)
            .map(|v| v as u64)
    }

    pub fn as_i64(&self) -> Option<i64> {
        self.as_f64().map(|value| value as i64)
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Self::Array(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&[(String, Value)]> {
        match self {
            Self::Object(entries) => Some(entries),
            _ => None,
        }
    }

    /// Flattens a chat component to its plain text: a bare string, an object
    /// with `text`, an object with `extra`, or an array of components.
    pub fn component_text(&self) -> Option<String> {
        match self {
            Self::String(text) => Some(text.clone()),
            Self::Array(items) => {
                let mut out = String::new();
                for item in items {
                    out.push_str(&item.component_text()?);
                }
                Some(out)
            }
            Self::Object(_) => {
                let mut out = self
                    .get("text")
                    .and_then(|t| t.as_str())
                    .unwrap_or("")
                    .to_string();
                if let Some(extra) = self.get("extra").and_then(|e| e.as_array()) {
                    for item in extra {
                        out.push_str(&item.component_text()?);
                    }
                }
                Some(out)
            }
            _ => None,
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn error(&self, message: &str) -> JsonError {
        JsonError(format!("JSON at byte {}: {message}", self.pos))
    }

    fn skip_whitespace(&mut self) {
        while let Some(byte) = self.peek() {
            if matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.pos += 1;
        Some(byte)
    }

    fn expect(&mut self, expected: u8) -> Result<(), JsonError> {
        match self.next() {
            Some(byte) if byte == expected => Ok(()),
            Some(byte) => Err(self.error(&format!(
                "expected {:?}, found {:?}",
                expected as char, byte as char
            ))),
            None => Err(self.error("unexpected end of input")),
        }
    }

    fn parse_value(&mut self) -> Result<Value, JsonError> {
        if self.depth >= MAX_DEPTH {
            return Err(self.error("nesting deeper than 64"));
        }
        self.skip_whitespace();
        match self.peek() {
            None => Err(self.error("unexpected end of input")),
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => Ok(Value::String(self.parse_string()?)),
            Some(b't') => self.parse_literal("true", Value::Bool(true)),
            Some(b'f') => self.parse_literal("false", Value::Bool(false)),
            Some(b'n') => self.parse_literal("null", Value::Null),
            Some(byte) if byte == b'-' || byte.is_ascii_digit() => self.parse_number(),
            Some(byte) => Err(self.error(&format!(
                "unexpected byte {:?} at the start of a value",
                byte as char
            ))),
        }
    }

    fn parse_literal(&mut self, word: &str, value: Value) -> Result<Value, JsonError> {
        let end = self.pos + word.len();
        if self.bytes.get(self.pos..end) != Some(word.as_bytes()) {
            return Err(self.error(&format!("expected the literal {word:?}")));
        }
        self.pos = end;
        Ok(value)
    }

    fn parse_object(&mut self) -> Result<Value, JsonError> {
        self.expect(b'{')?;
        self.depth += 1;
        let mut entries = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Value::Object(entries));
        }
        loop {
            self.skip_whitespace();
            let key = self.parse_string()?;
            self.skip_whitespace();
            self.expect(b':')?;
            let value = self.parse_value()?;
            entries.push((key, value));
            self.skip_whitespace();
            match self.next() {
                Some(b',') => continue,
                Some(b'}') => break,
                Some(byte) => {
                    return Err(self.error(&format!(
                        "expected ',' or '}}' in an object, found {:?}",
                        byte as char
                    )))
                }
                None => return Err(self.error("unterminated object")),
            }
        }
        self.depth -= 1;
        Ok(Value::Object(entries))
    }

    fn parse_array(&mut self) -> Result<Value, JsonError> {
        self.expect(b'[')?;
        self.depth += 1;
        let mut items = Vec::new();
        self.skip_whitespace();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(Value::Array(items));
        }
        loop {
            items.push(self.parse_value()?);
            self.skip_whitespace();
            match self.next() {
                Some(b',') => continue,
                Some(b']') => break,
                Some(byte) => {
                    return Err(self.error(&format!(
                        "expected ',' or ']' in an array, found {:?}",
                        byte as char
                    )))
                }
                None => return Err(self.error("unterminated array")),
            }
        }
        self.depth -= 1;
        Ok(Value::Array(items))
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        self.expect(b'"')?;
        let mut out: Vec<u8> = Vec::new();
        loop {
            match self.next() {
                None => return Err(self.error("unterminated string")),
                Some(b'"') => break,
                Some(b'\\') => self.parse_escape(&mut out)?,
                Some(byte) if byte < 0x20 => {
                    return Err(self.error("raw control character in a string"))
                }
                Some(byte) => out.push(byte),
            }
        }
        String::from_utf8(out).map_err(|error| self.error(&format!("invalid UTF-8: {error}")))
    }

    fn parse_escape(&mut self, out: &mut Vec<u8>) -> Result<(), JsonError> {
        match self.next() {
            None => Err(self.error("unterminated escape")),
            Some(b'"') => {
                out.push(b'"');
                Ok(())
            }
            Some(b'\\') => {
                out.push(b'\\');
                Ok(())
            }
            Some(b'/') => {
                out.push(b'/');
                Ok(())
            }
            Some(b'b') => {
                out.push(0x08);
                Ok(())
            }
            Some(b'f') => {
                out.push(0x0c);
                Ok(())
            }
            Some(b'n') => {
                out.push(b'\n');
                Ok(())
            }
            Some(b'r') => {
                out.push(b'\r');
                Ok(())
            }
            Some(b't') => {
                out.push(b'\t');
                Ok(())
            }
            Some(b'u') => {
                let first = self.parse_hex4()?;
                let code = if (0xd800..0xdc00).contains(&first) {
                    // High surrogate: a low surrogate must follow.
                    self.expect(b'\\')?;
                    self.expect(b'u')?;
                    let second = self.parse_hex4()?;
                    if !(0xdc00..0xe000).contains(&second) {
                        return Err(self.error("unpaired high surrogate"));
                    }
                    0x1_0000 + ((first - 0xd800) << 10) + (second - 0xdc00)
                } else if (0xdc00..0xe000).contains(&first) {
                    return Err(self.error("unpaired low surrogate"));
                } else {
                    first
                };
                let character = char::from_u32(code)
                    .ok_or_else(|| self.error("escape is not a Unicode scalar value"))?;
                let mut buffer = [0u8; 4];
                out.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                Ok(())
            }
            Some(byte) => Err(self.error(&format!("unknown escape \\{}", byte as char))),
        }
    }

    fn parse_hex4(&mut self) -> Result<u32, JsonError> {
        let mut value = 0u32;
        for _ in 0..4 {
            let byte = self.next().ok_or_else(|| self.error("short \\u escape"))?;
            let digit = (byte as char)
                .to_digit(16)
                .ok_or_else(|| self.error("non-hexadecimal digit in \\u escape"))?;
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<Value, JsonError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut digits = 0;
        while matches!(self.peek(), Some(byte) if byte.is_ascii_digit()) {
            self.pos += 1;
            digits += 1;
        }
        if digits == 0 {
            return Err(self.error("number without an integer part"));
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            let mut fraction = 0;
            while matches!(self.peek(), Some(byte) if byte.is_ascii_digit()) {
                self.pos += 1;
                fraction += 1;
            }
            if fraction == 0 {
                return Err(self.error("number with an empty fraction"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut exponent = 0;
            while matches!(self.peek(), Some(byte) if byte.is_ascii_digit()) {
                self.pos += 1;
                exponent += 1;
            }
            if exponent == 0 {
                return Err(self.error("number with an empty exponent"));
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|error| self.error(&format!("invalid UTF-8 in a number: {error}")))?;
        text.parse::<f64>()
            .map(Value::Number)
            .map_err(|_| self.error("number does not parse as f64"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_documented_status_shape() {
        let text = r#"{"version":{"name":"1.20.1","protocol":763},"players":{"max":7,"online":0,"sample":[]},"description":{"text":"hi"},"enforcesSecureChat":false}"#;
        let value = Value::parse(text).expect("valid JSON");
        assert_eq!(
            value.get_path("version.protocol").and_then(|v| v.as_i64()),
            Some(763)
        );
        assert_eq!(
            value.get_path("version.name").and_then(|v| v.as_str()),
            Some("1.20.1")
        );
        assert_eq!(
            value.get_path("players.max").and_then(|v| v.as_u64()),
            Some(7)
        );
        assert_eq!(
            value.get_path("players.online").and_then(|v| v.as_u64()),
            Some(0)
        );
        assert_eq!(
            value
                .get_path("players.sample")
                .and_then(|v| v.as_array())
                .map(|a| a.len()),
            Some(0)
        );
        assert_eq!(
            value
                .get("description")
                .and_then(|d| d.component_text())
                .as_deref(),
            Some("hi")
        );
        assert_eq!(
            value.get("enforcesSecureChat").and_then(|v| v.as_bool()),
            Some(false)
        );
    }

    #[test]
    fn escapes_and_unicode_are_decoded() {
        let value = Value::parse(r#""a\"b\\c\u00e9\ud83d\ude00""#).expect("valid JSON");
        assert_eq!(value.as_str(), Some("a\"b\\c\u{00e9}\u{1f600}"));
    }

    #[test]
    fn malformed_documents_are_rejected() {
        for text in [
            "{",
            "{\"a\":}",
            "[1,]",
            "\"unterminated",
            "{} trailing",
            "nul",
        ] {
            assert!(Value::parse(text).is_err(), "{text:?} must be rejected");
        }
        assert!(Value::parse("{\"a\":\"raw\u{1}control\"}").is_err());
    }

    #[test]
    fn nesting_is_bounded() {
        let deep = "[".repeat(200) + &"]".repeat(200);
        assert!(Value::parse(&deep).is_err());
    }
}
