//! Strict canonical JSON reader and re-serializer for `frob-cert` (BD-026).

use std::collections::HashSet;
use std::fmt;

use crate::bigint::{ArithError, BigInt};
use crate::limits::{
    Limits, MAX_JSON_INT, REFUSAL_ARITHMETIC_MALFORMED, RULE_JSON_BOM, RULE_JSON_DUPLICATE_KEY,
    RULE_JSON_ESCAPE, RULE_JSON_KEY_ORDER, RULE_JSON_SYNTAX, RULE_JSON_WHITESPACE,
    RULE_LIMITS_EXCEEDED, RULE_NUM_FLOAT_IN_BUNDLE, RULE_NUM_INT_FORM, RULE_NUM_INT_RANGE,
};
use crate::rational::Rational;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<JsonValue>),
    Obj(Vec<(String, JsonValue)>),
}

impl JsonValue {
    pub fn as_obj(&self) -> Option<&[(String, JsonValue)]> {
        match self {
            Self::Obj(e) => Some(e),
            _ => None,
        }
    }
    pub fn get(&self, key: &str) -> Option<&JsonValue> {
        self.as_obj()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s),
            _ => None,
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }
    pub fn as_arr(&self) -> Option<&[JsonValue]> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn parse_bigint(&self) -> Result<BigInt, ArithError> {
        match self {
            Self::Int(n) => Ok(BigInt::from_i64(*n)),
            Self::Str(s) => BigInt::parse_strict(s),
            _ => Err(ArithError::InvalidIntForm(
                "expected integer or decimal string".into(),
            )),
        }
    }

    pub fn parse_rational_pair(&self) -> Result<Rational, ArithError> {
        let items = self.as_arr().ok_or_else(|| {
            ArithError::InvalidRationalForm("expected 2-element string array".into())
        })?;
        if items.len() != 2 {
            return Err(ArithError::InvalidRationalForm(format!(
                "expected 2 elements in rational pair, got {}",
                items.len()
            )));
        }
        let p = items[0].as_str().ok_or_else(|| {
            ArithError::InvalidRationalForm("rational pair numerator must be string".into())
        })?;
        let q = items[1].as_str().ok_or_else(|| {
            ArithError::InvalidRationalForm("rational pair denominator must be string".into())
        })?;
        Rational::parse_pair_strict(p, q)
    }

    pub fn parse_rational_slash(&self) -> Result<Rational, ArithError> {
        let s = self.as_str().ok_or_else(|| {
            ArithError::InvalidRationalForm("expected string for slash rational".into())
        })?;
        Rational::parse_slash_strict(s)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JsonError {
    pub rule: &'static str,
    pub refusal: Option<&'static str>,
    pub path: String,
    pub offset: usize,
    pub message: String,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {} (byte {}): {}",
            self.rule, self.path, self.offset, self.message
        )
    }
}

impl std::error::Error for JsonError {}

#[derive(Debug, Clone, Copy)]
struct ParseOptions {
    enforce_canonical: bool,
    skip_key_order: bool,
    dup_first_wins: bool,
}

pub fn parse_canonical(bytes: &[u8], limits: &Limits) -> Result<JsonValue, JsonError> {
    parse_with_options(
        bytes,
        limits,
        ParseOptions {
            enforce_canonical: true,
            skip_key_order: cfg!(feature = "nc-skip-key-order"),
            dup_first_wins: cfg!(feature = "nc-dup-key-first-wins"),
        },
    )
}

pub fn parse_non_canonical(bytes: &[u8], limits: &Limits) -> Result<JsonValue, JsonError> {
    parse_with_options(
        bytes,
        limits,
        ParseOptions {
            enforce_canonical: false,
            skip_key_order: true,
            dup_first_wins: false,
        },
    )
}

pub fn canonicalize_bytes(bytes: &[u8], limits: &Limits) -> Result<Vec<u8>, JsonError> {
    Ok(serialize_canonical(&parse_non_canonical(bytes, limits)?).into_bytes())
}

#[cfg(any(test, feature = "nc-skip-key-order"))]
pub fn parse_skip_key_order_mutant(bytes: &[u8], limits: &Limits) -> Result<JsonValue, JsonError> {
    parse_with_options(
        bytes,
        limits,
        ParseOptions {
            enforce_canonical: true,
            skip_key_order: true,
            dup_first_wins: false,
        },
    )
}

#[cfg(any(test, feature = "nc-dup-key-first-wins"))]
pub fn parse_dup_first_wins_mutant(bytes: &[u8], limits: &Limits) -> Result<JsonValue, JsonError> {
    parse_with_options(
        bytes,
        limits,
        ParseOptions {
            enforce_canonical: true,
            skip_key_order: false,
            dup_first_wins: true,
        },
    )
}

pub fn serialize_canonical(value: &JsonValue) -> String {
    let mut out = String::new();
    write_canonical_value(&mut out, value);
    out
}

fn write_canonical_value(out: &mut String, value: &JsonValue) {
    match value {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonValue::Int(n) => out.push_str(&n.to_string()),
        JsonValue::Str(s) => write_canonical_string(out, s),
        JsonValue::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical_value(out, item);
            }
            out.push(']');
        }
        JsonValue::Obj(entries) => {
            out.push('{');
            let mut order: Vec<usize> = (0..entries.len()).collect();
            order.sort_by(|&a, &b| entries[a].0.as_bytes().cmp(entries[b].0.as_bytes()));
            for (pos, idx) in order.into_iter().enumerate() {
                if pos > 0 {
                    out.push(',');
                }
                write_canonical_string(out, &entries[idx].0);
                out.push(':');
                write_canonical_value(out, &entries[idx].1);
            }
            out.push('}');
        }
    }
}

fn write_canonical_string(out: &mut String, s: &str) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    out.push('"');
    let mut start = 0;
    for (idx, ch) in s.char_indices() {
        let code = ch as u32;
        if ch == '"' || ch == '\\' || code < 0x20 {
            if idx > start {
                out.push_str(&s[start..idx]);
            }
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                _ => {
                    let b = code as u8;
                    out.push_str("\\u00");
                    out.push(HEX[(b >> 4) as usize] as char);
                    out.push(HEX[(b & 0x0f) as usize] as char);
                }
            }
            start = idx + ch.len_utf8();
        }
    }
    if start < s.len() {
        out.push_str(&s[start..]);
    }
    out.push('"');
}

fn root_err(rule: &'static str, offset: usize, message: impl Into<String>) -> JsonError {
    JsonError {
        rule,
        refusal: None,
        path: "$".into(),
        offset,
        message: message.into(),
    }
}

fn parse_with_options(
    bytes: &[u8],
    limits: &Limits,
    opts: ParseOptions,
) -> Result<JsonValue, JsonError> {
    if bytes.len() > limits.max_file_bytes {
        return Err(root_err(
            RULE_LIMITS_EXCEEDED,
            0,
            format!(
                "file size {} bytes exceeds limit {} bytes",
                bytes.len(),
                limits.max_file_bytes
            ),
        ));
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return Err(root_err(
            RULE_JSON_BOM,
            0,
            "UTF-8 byte-order mark is forbidden",
        ));
    }
    let src = std::str::from_utf8(bytes).map_err(|e| {
        root_err(
            RULE_JSON_SYNTAX,
            e.valid_up_to(),
            format!("invalid UTF-8: {e}"),
        )
    })?;

    let mut p = Parser {
        src,
        bytes,
        pos: 0,
        depth: 0,
        numeric_entries: 0,
        limits: *limits,
        opts,
        path: Vec::new(),
        first_canon_err: None,
    };
    p.skip_ws();
    let val = p.parse_value()?;
    p.skip_ws();
    if p.pos != p.bytes.len() {
        return Err(p.syntax(p.pos, "trailing bytes after JSON document"));
    }
    if opts.enforce_canonical {
        if let Some(canon_err) = p.first_canon_err {
            return Err(canon_err);
        }
        if !opts.skip_key_order
            && !opts.dup_first_wins
            && serialize_canonical(&val).as_bytes() != bytes
        {
            return Err(root_err(
                RULE_JSON_SYNTAX,
                0,
                "re-serialized canonical JSON differed from input bytes",
            ));
        }
    }
    Ok(val)
}

#[derive(Debug, Clone)]
enum PathSeg {
    Key(String),
    Index(usize),
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
    numeric_entries: usize,
    limits: Limits,
    opts: ParseOptions,
    path: Vec<PathSeg>,
    first_canon_err: Option<JsonError>,
}

impl<'a> Parser<'a> {
    fn format_path(&self) -> String {
        let mut out = String::from("$");
        for seg in &self.path {
            match seg {
                PathSeg::Key(k) => {
                    out.push('.');
                    out.push_str(k);
                }
                PathSeg::Index(i) => {
                    out.push('[');
                    out.push_str(&i.to_string());
                    out.push(']');
                }
            }
        }
        out
    }

    fn err(
        &self,
        rule: &'static str,
        refusal: Option<&'static str>,
        offset: usize,
        message: impl Into<String>,
    ) -> JsonError {
        JsonError {
            rule,
            refusal,
            path: self.format_path(),
            offset,
            message: message.into(),
        }
    }

    fn syntax(&self, offset: usize, message: impl Into<String>) -> JsonError {
        self.err(RULE_JSON_SYNTAX, None, offset, message)
    }

    fn record_canon_err(&mut self, rule: &'static str, offset: usize, message: impl Into<String>) {
        if self.opts.enforce_canonical && self.first_canon_err.is_none() {
            self.first_canon_err = Some(self.err(rule, None, offset, message));
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        let start = self.pos;
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\r' | b'\n')) {
            self.pos += 1;
        }
        if self.pos > start {
            self.record_canon_err(
                RULE_JSON_WHITESPACE,
                start,
                "insignificant whitespace outside strings is forbidden",
            );
        }
    }

    fn enter_container(&mut self, open_pos: usize) -> Result<(), JsonError> {
        self.depth += 1;
        if self.depth > self.limits.max_json_depth {
            return Err(self.err(
                RULE_LIMITS_EXCEEDED,
                None,
                open_pos,
                format!(
                    "JSON nesting depth {} exceeds limit {}",
                    self.depth, self.limits.max_json_depth
                ),
            ));
        }
        self.pos += 1;
        self.skip_ws();
        Ok(())
    }

    fn parse_value(&mut self) -> Result<JsonValue, JsonError> {
        let Some(b) = self.peek() else {
            return Err(self.syntax(self.pos, "unexpected end of input"));
        };
        match b {
            b'{' => self.parse_object(),
            b'[' => self.parse_array(),
            b'"' => self.parse_string().map(JsonValue::Str),
            b't' => self.parse_literal(b"true", JsonValue::Bool(true)),
            b'f' => self.parse_literal(b"false", JsonValue::Bool(false)),
            b'n' => self.parse_literal(b"null", JsonValue::Null),
            b'-' | b'0'..=b'9' => self.parse_number(),
            other => Err(self.syntax(
                self.pos,
                format!("unexpected byte 0x{other:02x} expecting JSON value"),
            )),
        }
    }

    fn parse_literal(&mut self, expected: &[u8], value: JsonValue) -> Result<JsonValue, JsonError> {
        if self.bytes[self.pos..].starts_with(expected) {
            self.pos += expected.len();
            Ok(value)
        } else {
            Err(self.syntax(self.pos, format!("invalid literal at byte {}", self.pos)))
        }
    }

    fn parse_array(&mut self) -> Result<JsonValue, JsonError> {
        self.enter_container(self.pos)?;
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Arr(items));
        }
        let mut idx = 0;
        loop {
            self.path.push(PathSeg::Index(idx));
            let val = self.parse_value()?;
            self.path.pop();
            items.push(val);
            idx += 1;
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                }
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonValue::Arr(items));
                }
                _ => return Err(self.syntax(self.pos, "expected ',' or ']' in JSON array")),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonValue, JsonError> {
        self.enter_container(self.pos)?;
        let mut entries = Vec::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonValue::Obj(entries));
        }
        let (mut seen, mut prev_key): (HashSet<String>, Option<String>) = (HashSet::new(), None);
        loop {
            let key_pos = self.pos;
            if self.peek() != Some(b'"') {
                return Err(self.syntax(key_pos, "expected string key in JSON object"));
            }
            let key = self.parse_string()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(self.syntax(self.pos, "expected ':' after JSON object key"));
            }
            self.pos += 1;
            self.skip_ws();
            let is_dup = seen.contains(&key);
            if is_dup && !self.opts.dup_first_wins {
                return Err(self.err(
                    RULE_JSON_DUPLICATE_KEY,
                    None,
                    key_pos,
                    format!("duplicate object key {key:?} (after escape decoding)"),
                ));
            }
            if !is_dup {
                if !self.opts.skip_key_order
                    && let Some(prev) = &prev_key
                    && key.as_bytes() < prev.as_bytes()
                {
                    self.record_canon_err(
                        RULE_JSON_KEY_ORDER,
                        key_pos,
                        format!("object key {key:?} precedes previous key {prev:?}"),
                    );
                }
                seen.insert(key.clone());
                prev_key = Some(key.clone());
            }
            self.path.push(PathSeg::Key(key.clone()));
            let val = self.parse_value()?;
            self.path.pop();
            if !is_dup {
                entries.push((key, val));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                    self.skip_ws();
                }
                Some(b'}') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonValue::Obj(entries));
                }
                _ => return Err(self.syntax(self.pos, "expected ',' or '}' in JSON object")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, JsonError> {
        debug_assert_eq!(self.peek(), Some(b'"'));
        self.pos += 1;
        let (mut out, mut start) = (String::new(), self.pos);
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                if self.pos > start {
                    out.push_str(&self.src[start..self.pos]);
                }
                self.pos += 1;
                return Ok(out);
            }
            if b < 0x20 {
                return Err(self.syntax(
                    self.pos,
                    format!("unescaped control byte 0x{b:02x} in JSON string"),
                ));
            }
            if b == b'\\' {
                if self.pos > start {
                    out.push_str(&self.src[start..self.pos]);
                }
                let esc_pos = self.pos;
                self.pos += 1;
                let Some(esc) = self.peek() else {
                    return Err(self.syntax(esc_pos, "unterminated escape sequence in JSON string"));
                };
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                        let (ch, msg) = match esc {
                            b'/' => ('/', "non-minimal escape '\\/' (must be raw '/')"),
                            b'b' => ('\u{0008}', "non-minimal escape '\\b' (must be '\\u0008')"),
                            b'f' => ('\u{000C}', "non-minimal escape '\\f' (must be '\\u000c')"),
                            b'n' => ('\n', "non-minimal escape '\\n' (must be '\\u000a')"),
                            b'r' => ('\r', "non-minimal escape '\\r' (must be '\\u000d')"),
                            _ => ('\t', "non-minimal escape '\\t' (must be '\\u0009')"),
                        };
                        self.record_canon_err(RULE_JSON_ESCAPE, esc_pos, msg);
                        out.push(ch);
                    }
                    b'u' => {
                        let (code, all_lower) = self.parse_hex4(esc_pos)?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.pos + 2 > self.bytes.len()
                                || self.bytes[self.pos] != b'\\'
                                || self.bytes[self.pos + 1] != b'u'
                            {
                                return Err(self.syntax(
                                    esc_pos,
                                    "unpaired high UTF-16 surrogate in JSON string",
                                ));
                            }
                            self.pos += 2;
                            let (low, _) = self.parse_hex4(esc_pos)?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(self.syntax(
                                    esc_pos,
                                    "invalid low UTF-16 surrogate in JSON string",
                                ));
                            }
                            let scalar = 0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00));
                            let ch = char::from_u32(scalar).ok_or_else(|| {
                                self.syntax(esc_pos, "invalid Unicode scalar from surrogate pair")
                            })?;
                            self.record_canon_err(
                                RULE_JSON_ESCAPE,
                                esc_pos,
                                "non-minimal surrogate escape (must be raw UTF-8)",
                            );
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(self
                                .syntax(esc_pos, "unpaired low UTF-16 surrogate in JSON string"));
                        } else {
                            let ch = char::from_u32(code).ok_or_else(|| {
                                self.syntax(esc_pos, "invalid Unicode scalar in \\uXXXX escape")
                            })?;
                            if code >= 0x20 || !all_lower {
                                self.record_canon_err(
                                    RULE_JSON_ESCAPE,
                                    esc_pos,
                                    format!(
                                        "non-minimal \\u escape for U+{code:04X} (only lowercase \\u00xx for < 0x20)"
                                    ),
                                );
                            }
                            out.push(ch);
                        }
                    }
                    other => {
                        return Err(self.syntax(
                            esc_pos,
                            format!("invalid escape byte 0x{other:02x} in JSON string"),
                        ));
                    }
                }
                start = self.pos;
                continue;
            }
            self.pos += 1;
        }
        Err(self.syntax(self.pos, "unterminated JSON string"))
    }

    fn parse_hex4(&mut self, esc_pos: usize) -> Result<(u32, bool), JsonError> {
        if self.pos + 4 > self.bytes.len() {
            return Err(self.syntax(esc_pos, "truncated \\uXXXX escape"));
        }
        let (mut val, mut all_lower) = (0_u32, true);
        for i in 0..4 {
            let digit = match self.bytes[self.pos + i] {
                b @ b'0'..=b'9' => u32::from(b - b'0'),
                b @ b'a'..=b'f' => u32::from(b - b'a' + 10),
                b @ b'A'..=b'F' => {
                    all_lower = false;
                    u32::from(b - b'A' + 10)
                }
                _ => return Err(self.syntax(self.pos + i, "non-hex byte in \\uXXXX escape")),
            };
            val = (val << 4) | digit;
        }
        self.pos += 4;
        Ok((val, all_lower))
    }

    fn consume_digits(&mut self, err_msg: &str) -> Result<(), JsonError> {
        if !matches!(self.peek(), Some(b'0'..=b'9')) {
            return Err(self.syntax(self.pos, err_msg));
        }
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        Ok(())
    }

    fn parse_number(&mut self) -> Result<JsonValue, JsonError> {
        let start = self.pos;
        let neg = self.peek() == Some(b'-');
        if neg {
            self.pos += 1;
        }
        let digits_start = self.pos;
        match self.peek() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.peek(), Some(b'0'..=b'9')) {
                    return Err(self.syntax(start, "leading zero in JSON number"));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(self.syntax(start, "expected digit in JSON number")),
        }
        let digits_end = self.pos;

        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            self.consume_digits("expected digit after decimal point")?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            self.consume_digits("expected digit in number exponent")?;
        }
        if is_float {
            let raw = &self.src[start..self.pos];
            return Err(self.err(
                RULE_NUM_FLOAT_IN_BUNDLE,
                Some(REFUSAL_ARITHMETIC_MALFORMED),
                start,
                format!("floating-point or exponential JSON number {raw:?} is forbidden"),
            ));
        }

        let digits = &self.src[digits_start..digits_end];
        if neg && digits == "0" {
            return Err(self.err(
                RULE_NUM_INT_FORM,
                Some(REFUSAL_ARITHMETIC_MALFORMED),
                start,
                "negative zero '-0' is forbidden",
            ));
        }
        let mag: u64 = if digits.len() <= 16 {
            digits.parse().map_err(|_| {
                self.err(
                    RULE_NUM_INT_RANGE,
                    Some(REFUSAL_ARITHMETIC_MALFORMED),
                    start,
                    "JSON integer overflow",
                )
            })?
        } else {
            u64::MAX
        };
        if mag > MAX_JSON_INT as u64 {
            let raw = &self.src[start..digits_end];
            return Err(self.err(
                RULE_NUM_INT_RANGE,
                Some(REFUSAL_ARITHMETIC_MALFORMED),
                start,
                format!("JSON integer {raw} exceeds ±(2^53 - 1)"),
            ));
        }

        self.numeric_entries += 1;
        if self.numeric_entries > self.limits.max_numeric_entries {
            return Err(self.err(
                RULE_LIMITS_EXCEEDED,
                None,
                start,
                format!(
                    "numeric entry count {} exceeds limit {}",
                    self.numeric_entries, self.limits.max_numeric_entries
                ),
            ));
        }
        Ok(JsonValue::Int(if neg { -(mag as i64) } else { mag as i64 }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::COMPILED_LIMITS;

    #[test]
    fn nc_skip_key_order_mutant_accepts_unsorted() {
        let unsorted = br#"{"b":1,"a":2}"#;
        #[cfg(not(feature = "nc-skip-key-order"))]
        assert_eq!(
            parse_canonical(unsorted, &COMPILED_LIMITS)
                .unwrap_err()
                .rule,
            RULE_JSON_KEY_ORDER
        );
        assert!(parse_skip_key_order_mutant(unsorted, &COMPILED_LIMITS).is_ok());
    }

    #[test]
    fn nc_dup_key_first_wins_mutant_accepts_duplicate() {
        let dup = br#"{"wheel_radius_mm":60,"wheel_radius_mm":75}"#;
        #[cfg(not(feature = "nc-dup-key-first-wins"))]
        assert_eq!(
            parse_canonical(dup, &COMPILED_LIMITS).unwrap_err().rule,
            RULE_JSON_DUPLICATE_KEY
        );
        let m = parse_dup_first_wins_mutant(dup, &COMPILED_LIMITS).unwrap();
        assert_eq!(
            m.get("wheel_radius_mm").and_then(JsonValue::as_i64),
            Some(60)
        );
    }
}
