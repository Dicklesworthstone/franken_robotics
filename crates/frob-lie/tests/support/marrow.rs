use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Value};
use fs_ad::Real;
use std::fs;
use std::path::{Path, PathBuf};

const EXPECTED_RECORD_COUNT: usize = 1000;
pub const EXPECTED_BOUNDARY_COUNT: usize = 64;
pub const FIELDS_PER_RECORD: usize = 135;

pub struct ParsedFixture {
    pub path: PathBuf,
    pub records_blake3: String,
    pub records: Vec<[u64; FIELDS_PER_RECORD]>,
}

fn fixture_path() -> PathBuf {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .join("tests/fixtures/oracle/marrow/po_marrow_01.frobfix")
}

pub fn load_fixture() -> ParsedFixture {
    read_fixture().expect("PO-MARROW-01 fixture must decode")
}

fn read_fixture() -> Result<ParsedFixture, String> {
    let path = fixture_path();
    let bytes =
        fs::read(&path).map_err(|e| format!("failed reading fixture {}: {e}", path.display()))?;
    let root = toml::parse(&bytes)
        .map_err(|e| format!("failed parsing fixture {}: {e}", path.display()))?;

    assert_eq!(root.get("kind").and_then(Value::as_str), Some("oracle"));
    assert_eq!(
        root.get("oracle").and_then(Value::as_str),
        Some("frankensim-referee")
    );

    let payload = root
        .get("payload")
        .and_then(Value::as_table)
        .expect("[payload] table must exist in po_marrow_01.frobfix");
    assert_eq!(
        payload.get("record_count").and_then(Value::as_int),
        Some(EXPECTED_RECORD_COUNT as i64)
    );
    assert_eq!(
        payload.get("boundary_count").and_then(Value::as_int),
        Some(EXPECTED_BOUNDARY_COUNT as i64)
    );
    assert_eq!(
        payload.get("fields_per_record").and_then(Value::as_int),
        Some(FIELDS_PER_RECORD as i64)
    );

    let declared_b3 = payload
        .get("records_blake3")
        .and_then(Value::as_str)
        .expect("records_blake3 must exist")
        .to_owned();
    let raw_records = payload
        .get("records")
        .and_then(Value::as_array)
        .expect("records array must exist");
    assert_eq!(raw_records.len(), EXPECTED_RECORD_COUNT);

    let mut canonical_section = String::with_capacity(EXPECTED_RECORD_COUNT * 2170);
    let mut records = Vec::with_capacity(EXPECTED_RECORD_COUNT);

    for (idx, sp) in raw_records.iter().enumerate() {
        let line = sp
            .value
            .as_str()
            .ok_or_else(|| format!("record {idx} must be a string"))?;
        canonical_section.push_str(line);
        canonical_section.push('\n');
        records.push(decode_record_line(idx, line)?);
    }

    let computed_b3 = hash_blob(canonical_section.as_bytes()).to_hex();
    assert_eq!(
        computed_b3,
        declared_b3,
        "PO-MARROW-01 fixture records_blake3 mismatch for {}",
        path.display()
    );

    Ok(ParsedFixture {
        path,
        records_blake3: declared_b3,
        records,
    })
}

fn decode_record_line(expected_idx: usize, line: &str) -> Result<[u64; FIELDS_PER_RECORD], String> {
    let (prefix, hex_body) = line
        .split_once(':')
        .ok_or_else(|| format!("record {expected_idx} missing ':' prefix"))?;
    let parsed_idx: usize = prefix
        .parse()
        .map_err(|e| format!("record {expected_idx} invalid index `{prefix}`: {e}"))?;
    assert_eq!(parsed_idx, expected_idx, "record index out of order");
    assert_eq!(
        hex_body.len(),
        FIELDS_PER_RECORD * 16,
        "record {expected_idx} hex payload length mismatch"
    );

    let mut out = [0u64; FIELDS_PER_RECORD];
    let (fields, _) = hex_body.as_bytes().as_chunks::<16>();
    for (slot, chunk) in out.iter_mut().zip(fields) {
        let s = std::str::from_utf8(chunk)
            .map_err(|e| format!("record {expected_idx} invalid hex field: {e}"))?;
        *slot = u64::from_str_radix(s, 16)
            .map_err(|e| format!("record {expected_idx} invalid u64 hex `{s}`: {e}"))?;
    }
    Ok(out)
}

/// Test-only `f32` scalar wrapper implementing `fs_ad::Real` to exercise
/// `frob_lie::reference` at single precision without modifying `../frankensim`
/// or introducing a `Se3f32` struct (ADR-MARROW-04).
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct TestF32(pub f32);

impl std::ops::Add for TestF32 {
    type Output = Self;
    fn add(self, rhs: Self) -> Self {
        Self(self.0 + rhs.0)
    }
}
impl std::ops::Sub for TestF32 {
    type Output = Self;
    fn sub(self, rhs: Self) -> Self {
        Self(self.0 - rhs.0)
    }
}
impl std::ops::Mul for TestF32 {
    type Output = Self;
    fn mul(self, rhs: Self) -> Self {
        Self(self.0 * rhs.0)
    }
}
impl std::ops::Div for TestF32 {
    type Output = Self;
    fn div(self, rhs: Self) -> Self {
        Self(self.0 / rhs.0)
    }
}
impl std::ops::Neg for TestF32 {
    type Output = Self;
    fn neg(self) -> Self {
        Self(-self.0)
    }
}

impl Real for TestF32 {
    fn zero() -> Self {
        Self(0.0)
    }
    fn one() -> Self {
        Self(1.0)
    }
    fn from_f64(v: f64) -> Self {
        Self(v as f32)
    }
    fn value(self) -> f64 {
        f64::from(self.0)
    }
    fn mul_add(self, a: Self, b: Self) -> Self {
        Self(self.0.mul_add(a.0, b.0))
    }
    fn recip(self) -> Self {
        Self(self.0.recip())
    }
    fn sqrt(self) -> Self {
        Self(self.0.sqrt())
    }
    fn abs(self) -> Self {
        Self(self.0.abs())
    }
    fn exp(self) -> Self {
        Self(self.0.exp())
    }
    fn ln(self) -> Self {
        Self(self.0.ln())
    }
    fn sin(self) -> Self {
        Self(self.0.sin())
    }
    fn cos(self) -> Self {
        Self(self.0.cos())
    }
    fn tanh(self) -> Self {
        Self(self.0.tanh())
    }
    fn asin(self) -> Self {
        Self(self.0.asin())
    }
    fn acos(self) -> Self {
        Self(self.0.acos())
    }
    fn atan(self) -> Self {
        Self(self.0.atan())
    }
    fn atan2(self, x: Self) -> Self {
        Self(self.0.atan2(x.0))
    }
    fn powi(self, n: i32) -> Self {
        Self(self.0.powi(n))
    }
}
