#![deny(unsafe_code)]

//! Derivation file reader and body-only BLAKE3 hasher for `known_answers.toml` (`N38a-12`, §38.6).
//!
//! Two layouts are admitted, resolved directly from each row's `derivation` path:
//! - one file per fixture (`docs/derivations/<fixture>.md`), shared by the rows of that case;
//! - one file per row (`docs/derivations/<fixture-dir>/<row>.md`), for fixtures whose manifest
//!   hashes each analytic row's derivation (`N24b-03`).
//!
//! Front matter is delimited by `+++` or `---` on line 1 and parsed through the workspace's
//! strict TOML-subset parser (`frob_core::registry::toml`). A derivation's content hash covers
//! ONLY the body below the closing front-matter delimiter, so editing front matter (`tests`,
//! `pending`, `rows`, `carrier`, `owing`) never changes a fixture's identity, while changing
//! even a single byte of the body does.
//!
//! Determinism class D0; prints nothing (rule L-7); zero `unsafe`.

use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};
use frob_core::testkit::registry::Row;

use crate::known_answers::validate::KaError;

/// Parsed `reread = { receipt = "blake3:...", session = "...", date = "..." }` record
/// for a FACT row sourced from a sibling repository or publication.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RereadRecord {
    pub receipt: String,
    pub session: String,
    pub date: String,
}

/// Parsed `conditional_on = "<decision bead>: <condition>"` declaration (`N38a-12` DESIGN).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionalOn {
    /// Decision bead identifier (e.g. `"BD-031"`).
    pub decision: String,
    /// Non-empty condition text (e.g. `"escape-hatch"`).
    pub condition: String,
    /// Canonical display form `"<decision>: <condition>"`.
    pub raw: String,
}

impl ConditionalOn {
    /// Parse `"<decision bead>: <condition>"` strictly.
    ///
    /// Rejects missing colon, malformed bead key (must start with ASCII uppercase letter,
    /// contain `-` and at least one digit, and contain no whitespace), or empty condition.
    pub fn parse(raw: &str, file: &str) -> Result<Self, KaError> {
        let trimmed = raw.trim();
        let Some((lhs, rhs)) = trimmed.split_once(':') else {
            return Err(KaError::new(
                file,
                None,
                None,
                format!(
                    "invalid `conditional_on` `{raw}`: expected `<decision bead>: <condition>`"
                ),
            ));
        };
        let decision = lhs.trim();
        let condition = rhs.trim();
        if !is_valid_bead_key(decision) {
            return Err(KaError::new(
                file,
                None,
                None,
                format!(
                    "invalid `conditional_on` `{raw}`: `{decision}` is not a valid decision bead key"
                ),
            ));
        }
        if condition.is_empty() {
            return Err(KaError::new(
                file,
                None,
                None,
                format!("invalid `conditional_on` `{raw}`: condition after `:` must be non-empty"),
            ));
        }
        Ok(Self {
            decision: decision.to_owned(),
            condition: condition.to_owned(),
            raw: format!("{decision}: {condition}"),
        })
    }
}

impl fmt::Display for ConditionalOn {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.raw)
    }
}

/// Per-row entry inside a derivation file's front matter (`[[row]]` or `rows = [...]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServedRowEntry {
    pub id: String,
    pub tests: Vec<String>,
    pub pending: Option<String>,
    pub carrier: Option<String>,
    pub owing: Option<String>,
}

/// Parsed front matter of a derivation file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivationFrontMatter {
    /// KA IDs or slugs served by this derivation file.
    pub rows: Vec<String>,
    /// Rich per-row entries when declared via `[[row]]`.
    pub row_entries: Vec<ServedRowEntry>,
    /// Top-level test bindings (`crate::test (bead)`).
    pub tests: Vec<String>,
    /// Optional top-level `pending = "<bead>"` mark.
    pub pending: Option<String>,
    /// Optional carrier bead key.
    pub carrier: Option<String>,
    /// Optional owing bead key.
    pub owing: Option<String>,
    /// FACT source: pilot identifier (`PILOT-...`), read live via `pilots::rerun_status_in`.
    pub pilot: Option<String>,
    /// FACT source: re-read / re-derivation receipt from sibling source or publication.
    pub reread: Option<RereadRecord>,
    /// Optional conditional gate opening (`conditional_on = "<bead>: <condition>"`).
    pub conditional_on: Option<ConditionalOn>,
}

impl DerivationFrontMatter {
    /// Returns `true` when this derivation file explicitly lists `row` by its `id` or `slug`.
    #[must_use]
    pub fn serves_row(&self, row: &Row) -> bool {
        let matches_key = |k: &str| {
            (!row.id.is_empty() && k == row.id) || (!row.slug.is_empty() && k == row.slug)
        };
        self.rows.iter().any(|k| matches_key(k))
            || self.row_entries.iter().any(|e| matches_key(&e.id))
    }
}

/// Complete parsed derivation file (front matter + body hash).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivationFile {
    pub path: String,
    pub front_matter: DerivationFrontMatter,
    /// `blake3:<64-hex>` digest of the body bytes strictly below the front matter.
    pub body_hash: String,
}

/// Split raw derivation Markdown bytes into `(front_matter_bytes, body_bytes)`.
///
/// Recognizes `+++` or `---` on line 1 as the opening delimiter and the next line matching
/// the same delimiter as the closing delimiter. The returned `body_bytes` starts at the byte
/// immediately following the closing delimiter's newline (or empty slice at EOF).
pub fn split_front_matter<'a>(
    bytes: &'a [u8],
    file: &str,
) -> Result<(&'a [u8], &'a [u8]), KaError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| KaError::new(file, None, None, format!("non-UTF-8 derivation file: {e}")))?;

    let (delim, rest_start) = if let Some(after) = text.strip_prefix("+++\r\n") {
        ("+++", text.len() - after.len())
    } else if let Some(after) = text.strip_prefix("+++\n") {
        ("+++", text.len() - after.len())
    } else if let Some(after) = text.strip_prefix("---\r\n") {
        ("---", text.len() - after.len())
    } else if let Some(after) = text.strip_prefix("---\n") {
        ("---", text.len() - after.len())
    } else {
        return Err(KaError::new(
            file,
            None,
            None,
            "derivation file must begin with `+++` or `---` front matter",
        ));
    };

    let mut pos = rest_start;
    let rest = &text[rest_start..];
    for line in rest.split_inclusive('\n') {
        let bare = line.trim_end_matches(['\r', '\n']);
        if bare == delim {
            let fm_bytes = &bytes[rest_start..pos];
            let body_start = pos + line.len();
            let body_bytes = &bytes[body_start..];
            return Ok((fm_bytes, body_bytes));
        }
        pos += line.len();
    }

    Err(KaError::new(
        file,
        None,
        None,
        format!("unterminated `{delim}` front matter in derivation file"),
    ))
}

/// Compute the body-only BLAKE3 digest (`blake3:<64-hex>`) of a derivation file.
///
/// Covers strictly the bytes below the closing front-matter delimiter (`N38a-12` rule 1,
/// `N24b-03`).
pub fn derivation_body_hash(bytes: &[u8], file: &str) -> Result<String, KaError> {
    let (_, body) = split_front_matter(bytes, file)?;
    Ok(format!("blake3:{}", hash_blob(body).to_hex()))
}

/// Parse a derivation file's front matter and compute its body-only hash.
pub fn parse_derivation_bytes(bytes: &[u8], file: &str) -> Result<DerivationFile, KaError> {
    let (fm_bytes, body_bytes) = split_front_matter(bytes, file)?;
    let tbl = toml::parse(fm_bytes).map_err(|e| {
        KaError::new(
            file,
            None,
            None,
            format!("invalid derivation front matter TOML: {e}"),
        )
    })?;
    let front_matter = parse_front_matter_table(tbl, file)?;
    let body_hash = format!("blake3:{}", hash_blob(body_bytes).to_hex());
    Ok(DerivationFile {
        path: file.to_owned(),
        front_matter,
        body_hash,
    })
}

/// Load and parse a derivation file at `root.join(rel_path)`.
pub fn load_derivation_file(
    root: &Path,
    rel_path: &str,
) -> Result<Option<DerivationFile>, KaError> {
    let trimmed = rel_path.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let full = root.join(trimmed);
    if !full.is_file() {
        return Ok(None);
    }
    let bytes = fs::read(&full).map_err(|e| {
        KaError::new(
            trimmed,
            None,
            None,
            format!("failed reading derivation file: {e}"),
        )
    })?;
    parse_derivation_bytes(&bytes, trimmed).map(Some)
}

fn parse_front_matter_table(tbl: Table, file: &str) -> Result<DerivationFrontMatter, KaError> {
    let mut f = Fields::new(tbl, format!("derivation[{file}]"));

    let mut rows = Vec::new();
    let mut row_entries = Vec::new();

    if let Some(items) = f
        .opt_array("rows")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
    {
        for sp in items {
            match sp.value {
                Value::Str(s) => {
                    if s.trim().is_empty() {
                        return Err(f.fail(KaError::new(
                            file,
                            None,
                            None,
                            "`rows` entry must be non-empty",
                        )));
                    }
                    rows.push(s);
                }
                Value::Table(rt) => {
                    let entry = parse_row_entry(rt, file).map_err(|e| f.fail(e))?;
                    rows.push(entry.id.clone());
                    row_entries.push(entry);
                }
                other => {
                    return Err(f.fail(KaError::new(
                        file,
                        None,
                        None,
                        format!(
                            "`rows` element expected string or table, found {}",
                            other.type_name()
                        ),
                    )));
                }
            }
        }
    }

    if let Some(items) = f
        .opt_array("row")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
    {
        for sp in items {
            match sp.value {
                Value::Table(rt) => {
                    let entry = parse_row_entry(rt, file).map_err(|e| f.fail(e))?;
                    if !rows.iter().any(|r| r == &entry.id) {
                        rows.push(entry.id.clone());
                    }
                    row_entries.push(entry);
                }
                other => {
                    return Err(f.fail(KaError::new(
                        file,
                        None,
                        None,
                        format!("`row` element expected table, found {}", other.type_name()),
                    )));
                }
            }
        }
    }

    let tests = match f
        .opt_array("tests")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
    {
        Some(items) => str_array(items, "tests", file).map_err(|e| f.fail(e))?,
        None => Vec::new(),
    };
    let pending = f
        .opt_str("pending")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    let carrier = f
        .opt_str("carrier")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    let owing = f
        .opt_str("owing")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    let pilot = f
        .opt_str("pilot")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    let reread = match f
        .opt_table("reread")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
    {
        Some(rt) => Some(parse_reread(rt, file).map_err(|e| f.fail(e))?),
        None => None,
    };
    let conditional_on = match f
        .opt_str("conditional_on")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
    {
        Some(raw) => Some(ConditionalOn::parse(&raw, file).map_err(|e| f.fail(e))?),
        None => None,
    };

    f.finish()
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;

    Ok(DerivationFrontMatter {
        rows,
        row_entries,
        tests,
        pending,
        carrier,
        owing,
        pilot,
        reread,
        conditional_on,
    })
}

fn parse_row_entry(tbl: Table, file: &str) -> Result<ServedRowEntry, KaError> {
    let mut f = Fields::new(tbl, format!("derivation[{file}].row"));
    let id = f
        .require_str("id")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    if id.trim().is_empty() {
        return Err(f.fail(KaError::new(
            file,
            None,
            None,
            "derivation `row.id` must be non-empty",
        )));
    }
    let tests = match f
        .opt_array("tests")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
    {
        Some(items) => str_array(items, "row.tests", file).map_err(|e| f.fail(e))?,
        None => Vec::new(),
    };
    let pending = f
        .opt_str("pending")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    let carrier = f
        .opt_str("carrier")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    let owing = f
        .opt_str("owing")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    f.finish()
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    Ok(ServedRowEntry {
        id,
        tests,
        pending,
        carrier,
        owing,
    })
}

fn parse_reread(tbl: Table, file: &str) -> Result<RereadRecord, KaError> {
    let mut f = Fields::new(tbl, format!("derivation[{file}].reread"));
    let receipt = f
        .opt_str("receipt")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
        .unwrap_or_default();
    let session = f
        .opt_str("session")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
        .unwrap_or_default();
    let date = f
        .opt_str("date")
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?
        .unwrap_or_default();
    f.finish()
        .map_err(|e| KaError::new(file, None, None, e.to_string()))?;
    Ok(RereadRecord {
        receipt,
        session,
        date,
    })
}

fn str_array(items: Vec<Spanned<Value>>, key: &str, file: &str) -> Result<Vec<String>, KaError> {
    items
        .into_iter()
        .map(|sp| match sp.value {
            Value::Str(s) => Ok(s),
            other => Err(KaError::new(
                file,
                None,
                None,
                format!(
                    "`{key}` element expected string, found {}",
                    other.type_name()
                ),
            )),
        })
        .collect()
}

/// Check whether `s` has the structural shape of a FrankenRobotics bead / decision key
/// (e.g. `BD-031`, `N33-KA`, `N38b-27`, `ADR-GAUNT-02`, `OPEN-GAUNT-6`).
fn is_valid_bead_key(s: &str) -> bool {
    if s.len() < 3 {
        return false;
    }
    let bytes = s.as_bytes();
    if !bytes[0].is_ascii_uppercase() {
        return false;
    }
    let has_dash = bytes.contains(&b'-');
    let has_digit = bytes.iter().any(u8::is_ascii_digit);
    let valid_chars = bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || *b == b'-' || *b == b'_');
    has_dash && has_digit && valid_chars && !s.starts_with('-') && !s.ends_with('-')
}
