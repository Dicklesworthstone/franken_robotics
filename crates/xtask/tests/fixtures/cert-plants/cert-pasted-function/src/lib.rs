// synthetic
#![forbid(unsafe_code)]

// Planted CX-362 copy of `crates/frob-core/src/id.rs` lines 10..=97 (>60 normalized code lines)
// verifying `cert.shared-source` catches copied hashing code that Cargo dependency checks cannot see.
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    InvalidHex {
        input: String,
    },
    InvalidPrefix {
        expected: &'static str,
        input: String,
    },
    InvalidSchemaName {
        input: String,
        reason: &'static str,
    },
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidHex { input } => write!(
                f,
                "invalid BLAKE3 digest `{input}`: expected 64 lower-case hex digits"
            ),
            Self::InvalidPrefix { expected, input } => write!(
                f,
                "invalid identifier prefix in `{input}`: expected `{expected}`"
            ),
            Self::InvalidSchemaName { input, reason } => {
                write!(f, "invalid schema name `{input}`: {reason}")
            }
        }
    }
}
impl std::error::Error for IdError {}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Blake3([u8; Self::LEN]);

impl Blake3 {
    pub const LEN: usize = 32;
    #[must_use]
    pub const fn from_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }

    #[must_use]
    pub fn to_hex(&self) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(64);
        for &b in &self.0 {
            out.push(HEX[usize::from(b >> 4)] as char);
            out.push(HEX[usize::from(b & 0x0f)] as char);
        }
        out
    }

    pub fn from_hex(s: &str) -> Result<Self, IdError> {
        let raw = s.as_bytes();
        if raw.len() != 64 {
            return Err(IdError::InvalidHex {
                input: s.to_owned(),
            });
        }
        let mut out = [0u8; Self::LEN];
        for (i, dst) in out.iter_mut().enumerate() {
            let hi = decode_lower_hex(raw[i * 2]).ok_or_else(|| IdError::InvalidHex {
                input: s.to_owned(),
            })?;
            let lo = decode_lower_hex(raw[i * 2 + 1]).ok_or_else(|| IdError::InvalidHex {
                input: s.to_owned(),
            })?;
            *dst = (hi << 4) | lo;
        }
        Ok(Self(out))
    }
}

const fn decode_lower_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}
