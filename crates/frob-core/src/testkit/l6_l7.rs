#![deny(unsafe_code)]

//! Rules L-6 and L-7 enforcement helpers for `frob_core::testkit` (`N34-05`, §34.3, §34.5, §34.6).
//!
//! - **Rule L-6** (quantity-typed public APIs above layer 1):
//!   [`public_signatures`] walks `pub` modules from `<crate_dir>/src/lib.rs` with a pure-`std`
//!   Rust tokenizer and returns every reachable `pub fn`, inherent `pub fn` method, `pub` trait
//!   method, `pub` struct/enum field, `pub type` alias, and `pub const`/`static` signature.
//!   [`assert_no_bare_float`] and [`check_no_bare_float`] reject any bare `f64`/`f32` outside
//!   layers `0..=1`, a `qty` module, or a non-empty, non-stale `[api.float_ok]` entry in
//!   `contract.toml`.
//! - **Rule L-7** (silent libraries, no per-step evidence/JSON in hot loops):
//!   [`CountingEvidenceSink`] is a real [`EvidenceSink`] implementation returning content-derived
//!   [`EvidenceId`]s while recording exact call and payload byte counts. [`check_chunked_sink_usage`]
//!   and [`assert_chunked_sink_usage`] verify zero sink calls occur between chunk boundaries.
//!
//! Determinism class D0; zero `unsafe`; built only behind feature `test-support`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::graph_id::{EvidenceId, EvidenceKind};
use crate::ports::{EvidenceRecord, EvidenceSink};
use crate::refusal::Refusal;
use crate::registry::toml;

// ============================================================================
// Rule L-6: Public-signature tokenizer, walker, and bare-float checker
// ============================================================================

/// Kind of public API item recorded by [`public_signatures`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SigKind {
    Fn,
    Method,
    TraitMethod,
    StructField,
    EnumField,
    TypeAlias,
    Const,
    Static,
}

impl SigKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fn => "pub fn",
            Self::Method => "pub method",
            Self::TraitMethod => "pub trait method",
            Self::StructField => "pub field",
            Self::EnumField => "pub enum field",
            Self::TypeAlias => "pub type",
            Self::Const => "pub const",
            Self::Static => "pub static",
        }
    }
}

/// One parameter `(name, type_text)` extracted from a public function or method signature.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ParamSig {
    pub name: String,
    pub ty: String,
}

/// One public signature item reachable through `pub` modules of a crate.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sig {
    /// Module-qualified path relative to the crate root (e.g. `brick::codec::encode`).
    pub path: String,
    /// Kind of public item.
    pub kind: SigKind,
    /// Function/method parameters (`self` receivers omitted).
    pub params: Vec<ParamSig>,
    /// Return type (for functions/methods) or declared type (for fields, aliases, consts).
    pub ret: Option<String>,
    /// Source file path relative to the crate root (forward slashes).
    pub file: String,
    /// 1-based line number of the item declaration.
    pub line: usize,
}

/// One Rule L-6 violation reported by [`check_no_bare_float`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum L6Violation {
    /// A public signature mentions bare `f64` or `f32` without a valid `[api.float_ok]` exemption.
    BareFloat {
        path: String,
        kind: SigKind,
        slot: String,
        bare_type: &'static str,
        type_text: String,
        file: String,
        line: usize,
    },
    /// An `[api.float_ok]` entry carries an empty or whitespace-only reason string.
    EmptyAllowReason { path: String },
    /// An `[api.float_ok]` entry names a path that matches no scanned public signature.
    StaleAllowEntry { path: String },
    /// `contract.toml` could not be parsed or `[api.float_ok]` had an invalid value type.
    InvalidContract { detail: String },
}

impl fmt::Display for L6Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BareFloat {
                path,
                kind,
                slot,
                bare_type,
                type_text,
                file,
                line,
            } => write!(
                f,
                "rule L-6 violation at {file}:{line}: {} `{path}` has bare `{bare_type}` in {slot} (`{type_text}`); use a `frob_core::qty` type or document an exemption in contract.toml [api.float_ok]",
                kind.as_str()
            ),
            Self::EmptyAllowReason { path } => write!(
                f,
                "rule L-6 violation: contract.toml [api.float_ok].\"{path}\" has an empty reason string"
            ),
            Self::StaleAllowEntry { path } => write!(
                f,
                "rule L-6 violation: contract.toml [api.float_ok].\"{path}\" matches no public signature in crate (stale allow-list entry)"
            ),
            Self::InvalidContract { detail } => {
                write!(f, "rule L-6 violation: invalid contract.toml: {detail}")
            }
        }
    }
}

/// Scan `<crate_dir>/src/lib.rs` and all reachable `pub` submodules, returning
/// every public signature sorted deterministically by `(path, file, line)`.
///
/// Private and `pub(crate)` / `pub(super)` / `pub(in ...)` modules and items,
/// as well as `#[cfg(test)]` blocks, are skipped.
#[must_use]
pub fn public_signatures(crate_dir: impl AsRef<Path>) -> Vec<Sig> {
    let root = crate_dir.as_ref();
    let lib_rs = root.join("src").join("lib.rs");
    if !lib_rs.is_file() {
        return Vec::new();
    }
    let mut sigs = Vec::new();
    let mut visited = BTreeSet::new();
    scan_module_file(root, &lib_rs, &[], None, &mut visited, &mut sigs);
    sigs.sort();
    sigs
}

/// Check `sigs` against `contract_toml` under Rule L-6, returning all violations.
///
/// - Crates explicitly declaring `layer = 0` or `layer = 1` in `contract.toml` are
///   exempt from bare-float rejection (L-6 starts above layer 1).
/// - `[api.float_ok]` entries are validated for non-empty reasons and non-staleness.
/// - Items under a `qty` constructor module (`qty` / `qty::*`) are exempt.
pub fn check_no_bare_float(sigs: &[Sig], contract_toml: &str) -> Result<(), Vec<L6Violation>> {
    let mut violations = Vec::new();
    let mut layer: Option<i64> = None;
    let mut allow_entries: BTreeMap<String, String> = BTreeMap::new();

    if !contract_toml.trim().is_empty() {
        match toml::parse(contract_toml.as_bytes()) {
            Ok(root) => {
                let layer_val = root
                    .get("crate")
                    .and_then(|v| v.as_table())
                    .and_then(|t| t.get("layer"))
                    .or_else(|| root.get("layer"));
                if let Some(lv) = layer_val {
                    if let Some(n) = lv.as_int() {
                        layer = Some(n);
                    } else {
                        violations.push(L6Violation::InvalidContract {
                            detail: "`layer` must be an integer".to_owned(),
                        });
                    }
                }
                if let Some(api_tbl) = root.get("api").and_then(|v| v.as_table())
                    && let Some(fok) = api_tbl.get("float_ok")
                {
                    match fok.as_table() {
                        Some(tbl) => {
                            for (k, v) in tbl.iter() {
                                match v.value.as_str() {
                                    Some(reason) => {
                                        if reason.trim().is_empty() {
                                            violations.push(L6Violation::EmptyAllowReason {
                                                path: k.clone(),
                                            });
                                        }
                                        allow_entries.insert(k.clone(), reason.to_owned());
                                    }
                                    None => {
                                        violations.push(L6Violation::InvalidContract {
                                            detail: format!(
                                                "[api.float_ok].\"{k}\" must be a reason string"
                                            ),
                                        });
                                    }
                                }
                            }
                        }
                        None => {
                            violations.push(L6Violation::InvalidContract {
                                detail: "[api.float_ok] must be a table".to_owned(),
                            });
                        }
                    }
                }
            }
            Err(err) => {
                violations.push(L6Violation::InvalidContract {
                    detail: err.to_string(),
                });
                return Err(violations);
            }
        }
    }

    // Track which `[api.float_ok]` keys actually match a scanned public signature so stale
    // entries are caught immediately.
    let mut matched_allow: BTreeSet<String> = BTreeSet::new();
    for allow_key in allow_entries.keys() {
        if sigs.iter().any(|s| allow_key_matches(allow_key, &s.path)) {
            matched_allow.insert(allow_key.clone());
        } else {
            violations.push(L6Violation::StaleAllowEntry {
                path: allow_key.clone(),
            });
        }
    }

    // Layers 0 and 1 define the quantity vocabulary and Lie-group coordinates; L-6 applies
    // strictly above layer 1 (or when no layer is specified, as in synthetic fixtures).
    let enforce_bare_floats = layer.is_none_or(|l| l > 1);
    if enforce_bare_floats {
        for sig in sigs {
            if is_qty_module_path(&sig.path) {
                continue;
            }
            if allow_entries
                .keys()
                .any(|k| allow_key_matches(k, &sig.path))
            {
                continue;
            }
            for param in &sig.params {
                if let Some(bare) = first_bare_float(&param.ty) {
                    violations.push(L6Violation::BareFloat {
                        path: sig.path.clone(),
                        kind: sig.kind,
                        slot: format!("parameter `{}`", param.name),
                        bare_type: bare,
                        type_text: param.ty.clone(),
                        file: sig.file.clone(),
                        line: sig.line,
                    });
                }
            }
            if let Some(ret_ty) = &sig.ret
                && let Some(bare) = first_bare_float(ret_ty)
            {
                let slot = match sig.kind {
                    SigKind::Fn | SigKind::Method | SigKind::TraitMethod => "return type",
                    SigKind::StructField | SigKind::EnumField => "field type",
                    SigKind::TypeAlias => "aliased type",
                    SigKind::Const => "const type",
                    SigKind::Static => "static type",
                };
                violations.push(L6Violation::BareFloat {
                    path: sig.path.clone(),
                    kind: sig.kind,
                    slot: slot.to_owned(),
                    bare_type: bare,
                    type_text: ret_ty.clone(),
                    file: sig.file.clone(),
                    line: sig.line,
                });
            }
        }
    }

    if violations.is_empty() {
        Ok(())
    } else {
        Err(violations)
    }
}

/// Assert that `sigs` satisfy Rule L-6 under `contract_toml`, failing with a detailed
/// report naming every offending signature, parameter, and `rule L-6` on failure.
pub fn assert_no_bare_float(sigs: &[Sig], contract_toml: &str) {
    let violations = match check_no_bare_float(sigs, contract_toml) {
        Ok(()) => Vec::new(),
        Err(vs) => vs,
    };
    if !violations.is_empty() {
        let mut msg = String::from("Rule L-6 public-API bare-float check failed:\n");
        for v in &violations {
            msg.push_str("  - ");
            msg.push_str(&v.to_string());
            msg.push('\n');
        }
        assert!(violations.is_empty(), "{msg}");
    }
}

/// Return `Some("f64")` or `Some("f32")` if `ty` contains a standalone `f64` or `f32`
/// identifier token anywhere (including inside generics, slices, arrays, tuples, or `impl Trait`).
#[must_use]
pub fn first_bare_float(ty: &str) -> Option<&'static str> {
    let bytes = ty.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            match &ty[start..i] {
                "f64" => return Some("f64"),
                "f32" => return Some("f32"),
                _ => {}
            }
        } else {
            i += 1;
        }
    }
    None
}

fn is_qty_module_path(path: &str) -> bool {
    path == "qty" || path.starts_with("qty::") || path.contains("::qty::")
}

fn allow_key_matches(allow_key: &str, item_path: &str) -> bool {
    if item_path == allow_key {
        return true;
    }
    item_path
        .strip_prefix(allow_key)
        .is_some_and(|rest| rest.starts_with("::"))
}

// ============================================================================
// Pure-std Rust tokenizer and lightweight item scanner
// ============================================================================

#[derive(Debug, Clone, PartialEq, Eq)]
enum TokKind {
    Ident(String),
    Lifetime(String),
    Literal(String),
    Punct(char),
}

#[derive(Debug, Clone)]
struct Tok {
    kind: TokKind,
    line: usize,
}

impl Tok {
    fn is_ident(&self, kw: &str) -> bool {
        matches!(&self.kind, TokKind::Ident(s) if s == kw)
    }

    fn is_punct(&self, ch: char) -> bool {
        matches!(self.kind, TokKind::Punct(c) if c == ch)
    }

    fn as_ident(&self) -> Option<&str> {
        match &self.kind {
            TokKind::Ident(s) => Some(s.as_str()),
            _ => None,
        }
    }
}

/// Tokens for source-level convention checks, with one-based line numbers.
/// Keep quoted examples opaque. Comments, raw identifiers and token
/// boundaries follow the public signature scanner.
pub fn rust_code_tokens(src: &str) -> impl Iterator<Item = (usize, String)> {
    lex_rust(src).into_iter().map(|token| {
        let word = match token.kind {
            TokKind::Ident(s) | TokKind::Lifetime(s) => s,
            TokKind::Punct(c) => c.to_string(),
            TokKind::Literal(s) if s.bytes().all(|c| c.is_ascii_digit()) => s,
            TokKind::Literal(_) => "<literal>".to_owned(),
        };
        (token.line, word)
    })
}

fn lex_rust(src: &str) -> Vec<Tok> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut out = Vec::new();
    let mut i = 0usize;
    let mut line = 1usize;

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }

        // Line comment `// ...`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }

        // Nested block comment `/* ... */`
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            let mut depth = 1usize;
            while i < len && depth > 0 {
                if bytes[i] == b'\n' {
                    line += 1;
                    i += 1;
                } else if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                } else if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            continue;
        }

        // Raw string literal `r"..."`, `r#"..."#`, `br#"..."#`, `cr#"..."#`
        if let Some((end_idx, new_line, text)) = try_lex_raw_string(src, i, line) {
            out.push(Tok {
                kind: TokKind::Literal(text),
                line,
            });
            i = end_idx;
            line = new_line;
            continue;
        }

        // Byte/C string literal `b"..."`, `c"..."`
        if (b == b'b' || b == b'c') && i + 1 < len && bytes[i + 1] == b'"' {
            let start_line = line;
            let (end_idx, new_line, text) = lex_quoted_string(src, i + 1, line);
            out.push(Tok {
                kind: TokKind::Literal(text),
                line: start_line,
            });
            i = end_idx;
            line = new_line;
            continue;
        }

        // Byte char literal `b'x'`
        if b == b'b' && i + 1 < len && bytes[i + 1] == b'\'' {
            let start_line = line;
            let (end_idx, new_line) = lex_char_literal(bytes, i + 1, line);
            out.push(Tok {
                kind: TokKind::Literal(src[i..end_idx].to_owned()),
                line: start_line,
            });
            i = end_idx;
            line = new_line;
            continue;
        }

        // Standard string literal `"..."`
        if b == b'"' {
            let start_line = line;
            let (end_idx, new_line, text) = lex_quoted_string(src, i, line);
            out.push(Tok {
                kind: TokKind::Literal(text),
                line: start_line,
            });
            i = end_idx;
            line = new_line;
            continue;
        }

        // Lifetime `'ident` vs char literal `'c'` / `'\n'`
        if b == b'\'' {
            let start_line = line;
            if is_char_literal_start(bytes, i) {
                let (end_idx, new_line) = lex_char_literal(bytes, i, line);
                out.push(Tok {
                    kind: TokKind::Literal(src[i..end_idx].to_owned()),
                    line: start_line,
                });
                i = end_idx;
                line = new_line;
                continue;
            }
            if i + 1 < len && (bytes[i + 1].is_ascii_alphabetic() || bytes[i + 1] == b'_') {
                let start = i;
                i += 2;
                while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                    i += 1;
                }
                out.push(Tok {
                    kind: TokKind::Lifetime(src[start..i].to_owned()),
                    line: start_line,
                });
                continue;
            }
            out.push(Tok {
                kind: TokKind::Punct('\''),
                line: start_line,
            });
            i += 1;
            continue;
        }

        // Raw identifier `r#ident`
        if b == b'r'
            && i + 2 < len
            && bytes[i + 1] == b'#'
            && (bytes[i + 2].is_ascii_alphabetic() || bytes[i + 2] == b'_')
        {
            let start = i + 2;
            i += 3;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(Tok {
                kind: TokKind::Ident(src[start..i].to_owned()),
                line,
            });
            continue;
        }

        // Identifier or keyword
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(Tok {
                kind: TokKind::Ident(src[start..i].to_owned()),
                line,
            });
            continue;
        }

        // Numeric literal
        if b.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
            }
            out.push(Tok {
                kind: TokKind::Literal(src[start..i].to_owned()),
                line,
            });
            continue;
        }

        // Non-ASCII UTF-8 bytes inside source (advance full char)
        if !b.is_ascii() {
            if let Some(ch) = src[i..].chars().next() {
                i += ch.len_utf8();
            } else {
                i += 1;
            }
            continue;
        }

        out.push(Tok {
            kind: TokKind::Punct(char::from(b)),
            line,
        });
        i += 1;
    }

    out
}

fn try_lex_raw_string(src: &str, start: usize, mut line: usize) -> Option<(usize, usize, String)> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = start;
    if bytes.get(i) == Some(&b'b') || bytes.get(i) == Some(&b'c') {
        i += 1;
    }
    if bytes.get(i) != Some(&b'r') {
        return None;
    }
    i += 1;
    let mut hashes = 0usize;
    while i < len && bytes[i] == b'#' {
        hashes += 1;
        i += 1;
    }
    if bytes.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let content_start = i;
    while i < len {
        if bytes[i] == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if bytes[i] == b'"' {
            let mut matched = 0usize;
            while matched < hashes && i + 1 + matched < len && bytes[i + 1 + matched] == b'#' {
                matched += 1;
            }
            if matched == hashes {
                let content = src[content_start..i].to_owned();
                return Some((i + 1 + hashes, line, content));
            }
        }
        i += 1;
    }
    Some((len, line, src[content_start..].to_owned()))
}

fn lex_quoted_string(src: &str, quote_pos: usize, mut line: usize) -> (usize, usize, String) {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = quote_pos + 1;
    let mut text = String::new();
    while i < len {
        let b = bytes[i];
        if b == b'\\' && i + 1 < len {
            let next = bytes[i + 1];
            if next == b'\n' {
                line += 1;
            } else {
                text.push(char::from(next));
            }
            i += 2;
            continue;
        }
        if b == b'"' {
            return (i + 1, line, text);
        }
        if b == b'\n' {
            line += 1;
        }
        if let Some(ch) = src[i..].chars().next() {
            text.push(ch);
            i += ch.len_utf8();
        } else {
            i += 1;
        }
    }
    (len, line, text)
}

fn is_char_literal_start(bytes: &[u8], i: usize) -> bool {
    let len = bytes.len();
    if i + 2 >= len {
        return false;
    }
    if bytes[i + 1] == b'\\' {
        // Escaped char literal like `'\n'`, `'\x7f'`, `'\u{1234}'`
        let mut j = i + 2;
        while j < len && j < i + 16 {
            if bytes[j] == b'\'' {
                return true;
            }
            if bytes[j] == b'\n' {
                return false;
            }
            j += 1;
        }
        false
    } else {
        // Single-character literal `'a'` (avoid lifetime `'a` which has no closing `'`)
        let mut j = i + 1;
        // Skip one UTF-8 codepoint
        if bytes[j] < 0x80 {
            j += 1;
        } else {
            j += 1;
            while j < len && (bytes[j] & 0xC0) == 0x80 {
                j += 1;
            }
        }
        j < len && bytes[j] == b'\''
    }
}

fn lex_char_literal(bytes: &[u8], quote_pos: usize, mut line: usize) -> (usize, usize) {
    let len = bytes.len();
    let mut i = quote_pos + 1;
    while i < len {
        if bytes[i] == b'\\' && i + 1 < len {
            if bytes[i + 1] == b'\n' {
                line += 1;
            }
            i += 2;
            continue;
        }
        if bytes[i] == b'\'' {
            return (i + 1, line);
        }
        if bytes[i] == b'\n' {
            line += 1;
        }
        i += 1;
    }
    (len, line)
}

// ============================================================================
// Module & Item Scanner
// ============================================================================

fn scan_module_file(
    crate_root: &Path,
    file_path: &Path,
    mod_path: &[String],
    filter: Option<&BTreeSet<String>>,
    visited: &mut BTreeSet<(PathBuf, Vec<String>)>,
    out: &mut Vec<Sig>,
) {
    let canonical = fs::canonicalize(file_path).unwrap_or_else(|_| file_path.to_path_buf());
    if filter.is_none() && !visited.insert((canonical, mod_path.to_vec())) {
        return;
    }
    let Ok(src) = fs::read_to_string(file_path) else {
        return;
    };
    let rel_file = file_path
        .strip_prefix(crate_root)
        .unwrap_or(file_path)
        .to_string_lossy()
        .replace('\\', "/");
    let toks = lex_rust(&src);
    scan_module_tokens(
        crate_root,
        file_path,
        &rel_file,
        &toks,
        0,
        toks.len(),
        mod_path,
        filter,
        visited,
        out,
    );
}

#[derive(Debug, Default)]
struct ItemAttrs {
    cfg_test: bool,
    path_override: Option<String>,
}

#[derive(Debug, Clone)]
enum ReexportSet {
    All,
    Named(BTreeSet<String>),
}

impl ReexportSet {
    fn merge_all(&mut self) {
        *self = Self::All;
    }

    fn merge_name(&mut self, name: String) {
        if let Self::Named(set) = self {
            set.insert(name);
        }
    }
}

fn filter_allows(filter: Option<&BTreeSet<String>>, name: &str) -> bool {
    filter.is_none_or(|set| set.contains(name))
}

#[allow(clippy::too_many_arguments)]
fn scan_module_tokens(
    crate_root: &Path,
    current_file: &Path,
    rel_file: &str,
    toks: &[Tok],
    start: usize,
    end: usize,
    mod_path: &[String],
    filter: Option<&BTreeSet<String>>,
    visited: &mut BTreeSet<(PathBuf, Vec<String>)>,
    out: &mut Vec<Sig>,
) {
    let mut i = start;
    let mut attrs = ItemAttrs::default();
    let mut private_file_mods: BTreeMap<String, PathBuf> = BTreeMap::new();
    let mut private_inline_mods: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    let mut reexports: BTreeMap<String, ReexportSet> = BTreeMap::new();

    while i < end {
        // Parse outer/inner attributes `#[...]` or `#![...]`
        if toks[i].is_punct('#') {
            let is_inner = i + 1 < end && toks[i + 1].is_punct('!');
            let bracket_pos = if is_inner { i + 2 } else { i + 1 };
            if bracket_pos < end && toks[bracket_pos].is_punct('[') {
                let close = find_matching(toks, bracket_pos, end, '[', ']');
                if !is_inner {
                    inspect_attr(&toks[bracket_pos + 1..close], &mut attrs);
                }
                i = (close + 1).min(end);
                continue;
            }
        }

        let item_attrs = std::mem::take(&mut attrs);

        // Parse visibility (`pub`, `pub(crate)`, `pub(super)`, `pub(in ...)`, or private).
        let (is_public, after_vis) = parse_visibility(toks, i, end);
        let j = skip_fn_qualifiers(toks, after_vis, end);

        if j >= end {
            break;
        }

        // Skip entire `#[cfg(test)]` item cleanly.
        if item_attrs.cfg_test {
            i = skip_item(toks, j, end);
            continue;
        }

        // `pub use sub::{A, B};` / `pub use sub::Item;` / `pub use sub::*;`
        if toks[j].is_ident("use") {
            let next_i = skip_item(toks, j, end);
            if is_public && filter.is_none() {
                let stmt_end = if next_i > j && toks[next_i - 1].is_punct(';') {
                    next_i - 1
                } else {
                    next_i
                };
                parse_pub_use_reexport(&toks[j + 1..stmt_end], &mut reexports);
            }
            i = next_i;
            continue;
        }

        // `mod name;` or `mod name { ... }`
        if toks[j].is_ident("mod") {
            if let Some(name) = toks.get(j + 1).and_then(Tok::as_ident) {
                let mut next_path = mod_path.to_vec();
                next_path.push(name.to_owned());
                let after_name = j + 2;
                if after_name < end && toks[after_name].is_punct(';') {
                    if let Some(sub_file) = resolve_submodule_file(
                        current_file,
                        name,
                        item_attrs.path_override.as_deref(),
                    ) {
                        if is_public {
                            if filter_allows(filter, name) {
                                scan_module_file(
                                    crate_root, &sub_file, &next_path, None, visited, out,
                                );
                            }
                        } else {
                            private_file_mods.insert(name.to_owned(), sub_file);
                        }
                    }
                    i = after_name + 1;
                    continue;
                }
                if after_name < end && toks[after_name].is_punct('{') {
                    let close = find_matching(toks, after_name, end, '{', '}');
                    if is_public {
                        if filter_allows(filter, name) {
                            scan_module_tokens(
                                crate_root,
                                current_file,
                                rel_file,
                                toks,
                                after_name + 1,
                                close,
                                &next_path,
                                None,
                                visited,
                                out,
                            );
                        }
                    } else {
                        private_inline_mods.insert(name.to_owned(), (after_name + 1, close));
                    }
                    i = (close + 1).min(end);
                    continue;
                }
            }
            i = skip_item(toks, j, end);
            continue;
        }

        // `fn name ...`
        if toks[j].is_ident("fn") {
            let item_name = toks.get(j + 1).and_then(Tok::as_ident).unwrap_or("");
            let (sig_opt, next_i) =
                parse_fn_item(toks, j, end, mod_path, None, SigKind::Fn, rel_file);
            if is_public
                && filter_allows(filter, item_name)
                && let Some(sig) = sig_opt
            {
                out.push(sig);
            }
            i = next_i;
            continue;
        }

        // `struct Name ...`
        if toks[j].is_ident("struct") {
            let item_name = toks.get(j + 1).and_then(Tok::as_ident).unwrap_or("");
            let emit = is_public && filter_allows(filter, item_name);
            let next_i = parse_struct_item(toks, j, end, mod_path, emit, rel_file, out);
            i = next_i;
            continue;
        }

        // `enum Name ...`
        if toks[j].is_ident("enum") {
            let item_name = toks.get(j + 1).and_then(Tok::as_ident).unwrap_or("");
            let emit = is_public && filter_allows(filter, item_name);
            let next_i = parse_enum_item(toks, j, end, mod_path, emit, rel_file, out);
            i = next_i;
            continue;
        }

        // `trait Name ...`
        if toks[j].is_ident("trait") {
            let item_name = toks.get(j + 1).and_then(Tok::as_ident).unwrap_or("");
            let emit = is_public && filter_allows(filter, item_name);
            let next_i = parse_trait_item(toks, j, end, mod_path, emit, rel_file, out);
            i = next_i;
            continue;
        }

        // `type Alias = Target;`
        if toks[j].is_ident("type") {
            let item_name = toks.get(j + 1).and_then(Tok::as_ident).unwrap_or("");
            let (sig_opt, next_i) = parse_type_alias(toks, j, end, mod_path, rel_file);
            if is_public
                && filter_allows(filter, item_name)
                && let Some(sig) = sig_opt
            {
                out.push(sig);
            }
            i = next_i;
            continue;
        }

        // `const NAME: Ty = ...;` or `static [mut] NAME: Ty = ...;`
        if toks[j].is_ident("const") || toks[j].is_ident("static") {
            let kind = if toks[j].is_ident("const") {
                SigKind::Const
            } else {
                SigKind::Static
            };
            let name_idx = if toks.get(j + 1).is_some_and(|t| t.is_ident("mut")) {
                j + 2
            } else {
                j + 1
            };
            let item_name = toks.get(name_idx).and_then(Tok::as_ident).unwrap_or("");
            let (sig_opt, next_i) = parse_const_or_static(toks, j, end, mod_path, kind, rel_file);
            if is_public
                && filter_allows(filter, item_name)
                && let Some(sig) = sig_opt
            {
                out.push(sig);
            }
            i = next_i;
            continue;
        }

        // `impl<...> Target { ... }` (inherent impls only; trait impls are skipped)
        if toks[j].is_ident("impl") {
            i = parse_impl_block(toks, j, end, mod_path, filter, rel_file, out);
            continue;
        }

        // Any other item (`extern crate`, macro invocation, etc.)
        i = skip_item(toks, j, end);
    }

    // Follow `pub use <private_submod>::...` re-exports into the current public module path.
    for (sub_name, reexport_set) in reexports {
        let sub_filter = match &reexport_set {
            ReexportSet::All => None,
            ReexportSet::Named(names) => Some(names),
        };
        if let Some(sub_file) = private_file_mods.get(&sub_name) {
            scan_module_file(crate_root, sub_file, mod_path, sub_filter, visited, out);
        } else if let Some(&(sub_start, sub_end)) = private_inline_mods.get(&sub_name) {
            scan_module_tokens(
                crate_root,
                current_file,
                rel_file,
                toks,
                sub_start,
                sub_end,
                mod_path,
                sub_filter,
                visited,
                out,
            );
        }
    }
}

fn parse_pub_use_reexport(toks: &[Tok], out: &mut BTreeMap<String, ReexportSet>) {
    let mut i = 0usize;
    if i + 2 < toks.len()
        && toks[i].is_ident("self")
        && toks[i + 1].is_punct(':')
        && toks[i + 2].is_punct(':')
    {
        i += 3;
    }
    let Some(sub_mod) = toks.get(i).and_then(Tok::as_ident) else {
        return;
    };
    if matches!(sub_mod, "crate" | "super" | "std" | "core" | "alloc") {
        return;
    }
    if i + 2 >= toks.len() || !toks[i + 1].is_punct(':') || !toks[i + 2].is_punct(':') {
        return;
    }
    let rest = &toks[i + 3..];
    if rest.is_empty() {
        return;
    }
    let entry = out
        .entry(sub_mod.to_owned())
        .or_insert_with(|| ReexportSet::Named(BTreeSet::new()));
    if rest[0].is_punct('*') {
        entry.merge_all();
    } else if rest[0].is_punct('{') {
        let close = find_matching(rest, 0, rest.len(), '{', '}');
        for part in split_top_level_commas(&rest[1..close]) {
            if let Some(first) = part.first() {
                if first.is_punct('*') {
                    entry.merge_all();
                } else if let Some(name) = first.as_ident()
                    && name != "self"
                {
                    entry.merge_name(name.to_owned());
                }
            }
        }
    } else if let Some(name) = rest[0].as_ident() {
        entry.merge_name(name.to_owned());
    }
}

fn inspect_attr(inner: &[Tok], attrs: &mut ItemAttrs) {
    if inner.len() >= 3
        && inner[0].is_ident("cfg")
        && inner[1].is_punct('(')
        && inner.iter().any(|t| t.is_ident("test"))
    {
        // Only treat `#[cfg(test)]` (not `#[cfg(not(test))]`) as a test-only item.
        if !inner.iter().any(|t| t.is_ident("not")) {
            attrs.cfg_test = true;
        }
    }
    if inner.len() >= 3
        && inner[0].is_ident("path")
        && inner[1].is_punct('=')
        && let TokKind::Literal(s) = &inner[2].kind
    {
        attrs.path_override = Some(s.clone());
    }
}

/// A name that Rust source binds to a number written out in place.
#[derive(Clone, Debug, PartialEq)]
pub struct NumberBinding {
    pub name: String,
    pub value: f64,
    /// 1-based line of the name.
    pub line: usize,
}

/// Every `name = 1e-3`, `name: f64 = 1e-3` and `name: 1e-3` in `src`, outside comments and strings.
/// A quotient of two numbers, such as `1.0 / 1000.0`, counts as one number. A number inside a longer
/// expression does not count.
#[must_use]
pub fn number_bindings(src: &str) -> Vec<NumberBinding> {
    let toks = lex_rust(src);
    let mut out = Vec::new();
    for (i, tok) in toks.iter().enumerate() {
        let Some(name) = tok.as_ident() else {
            continue;
        };
        // The type in `name: f64 = 1e-3` is not a second name; the end of the path `a::b` is one.
        let is_type = i >= 2 && toks[i - 1].is_punct(':') && !toks[i - 2].is_punct(':');
        if is_type {
            continue;
        }
        if let Some(value) = bound_number(&toks[i + 1..]) {
            out.push(NumberBinding {
                name: name.to_owned(),
                value,
                line: tok.line,
            });
        }
    }
    out
}

fn bound_number(after: &[Tok]) -> Option<f64> {
    let (first, rest) = after.split_first()?;
    if first.is_punct('=') {
        return whole_number(rest);
    }
    if !first.is_punct(':') || rest.first().is_some_and(|t| t.is_punct(':')) {
        return None;
    }
    whole_number(rest).or_else(|| {
        let end = rest
            .iter()
            .position(|t| matches!(t.kind, TokKind::Punct('=' | ',' | '{' | '}' | '(' | ')')))?;
        rest[end]
            .is_punct('=')
            .then(|| whole_number(&rest[end + 1..]))
            .flatten()
    })
}

/// A number, or a quotient of two, that is the whole expression at the start of `toks`.
fn whole_number(toks: &[Tok]) -> Option<f64> {
    let (mut value, mut rest) = number(toks)?;
    if rest.first().is_some_and(|t| t.is_punct('/')) {
        let (divisor, after) = number(&rest[1..])?;
        value /= divisor;
        rest = after;
    }
    rest.first()
        .is_none_or(|t| matches!(t.kind, TokKind::Punct(';' | ',' | ')' | '}' | ']')))
        .then_some(value)
}

/// The lexer splits `1.5e-3_f64` at the dot and at the sign; this puts one number together again.
fn number(toks: &[Tok]) -> Option<(f64, &[Tok])> {
    let digits = |t: Option<&Tok>| match t.map(|t| &t.kind) {
        Some(TokKind::Literal(s)) if s.starts_with(|c: char| c.is_ascii_digit()) => {
            Some(s.replace('_', ""))
        }
        _ => None,
    };
    let mut text = digits(toks.first())?;
    if text.starts_with("0x") || text.starts_with("0b") || text.starts_with("0o") {
        return None;
    }
    let mut used = 1;
    if toks.get(used).is_some_and(|t| t.is_punct('.')) {
        used += 1;
        if let Some(fraction) = digits(toks.get(used)) {
            text = format!("{text}.{fraction}");
            used += 1;
        }
    }
    if text.ends_with(['e', 'E'])
        && let Some(TokKind::Punct(sign @ ('+' | '-'))) = toks.get(used).map(|t| &t.kind)
        && let Some(exponent) = digits(toks.get(used + 1))
    {
        text = format!("{text}{sign}{exponent}");
        used += 2;
    }
    let bare = ["f64", "f32", "u64", "i64", "u32", "i32", "usize"]
        .iter()
        .find_map(|suffix| text.strip_suffix(suffix))
        .unwrap_or(&text);
    Some((bare.parse().ok()?, &toks[used..]))
}

/// Source declarations that can be checked without building a scratch tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceItem {
    /// An exported declaration or named re-export, through public modules.
    Public,
    /// A non-ignored `#[test]` function in the specified target and module.
    Test,
}

/// Look up an exact module path relative to a crate or integration-test root.
/// This is a source check for literal declarations. It neither expands macros
/// nor substitutes for compiler resolution of imports in the real tree.
#[must_use]
pub fn declares_item(file: &Path, path: &[&str], kind: SourceItem) -> bool {
    let Some(dir) = file.parent() else {
        return false;
    };
    if path.iter().any(|part| {
        part.is_empty() || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    }) {
        return false;
    }
    fs::read_to_string(file).is_ok_and(|src| module_declares(&lex_rust(&src), dir, path, kind))
}

fn module_declares(toks: &[Tok], dir: &Path, path: &[&str], kind: SourceItem) -> bool {
    let Some((&name, rest)) = path.split_first() else {
        return false;
    };
    let end = toks.len();
    let mut i = 0;
    while i < end {
        let mut test = false;
        let mut ignored = false;
        let mut test_only = false;
        let mut attrs = ItemAttrs::default();
        while i < end && toks[i].is_punct('#') {
            let inner = toks.get(i + 1).is_some_and(|t| t.is_punct('!'));
            let open = i + 1 + usize::from(inner);
            if open >= end || !toks[open].is_punct('[') {
                return false;
            }
            let close = find_matching(toks, open, end, '[', ']');
            if !inner {
                let attr = &toks[open + 1..close];
                test |= matches!(attr, [t] if t.is_ident("test"));
                ignored |= attr.first().is_some_and(|t| t.is_ident("ignore"));
                test_only |= matches!(attr, [cfg, open, arg, close] if cfg.is_ident("cfg")
                    && open.is_punct('(') && arg.is_ident("test") && close.is_punct(')'));
                inspect_attr(attr, &mut attrs);
            }
            i = (close + 1).min(end);
        }
        let (public, pos) = parse_visibility(toks, i, end);
        let j = skip_fn_qualifiers(toks, pos, end);
        if j >= end {
            break;
        }
        i = skip_item(toks, j, end);
        if kind == SourceItem::Public && (!public || test_only) {
            continue;
        }
        let item = &toks[j..i];
        // In a grouped use, only terminal names count. "A as B" exposes B.
        if rest.is_empty() && kind == SourceItem::Public && item[0].is_ident("use") {
            if item[1..].windows(2).any(|pair| {
                pair[0].is_ident(name) && matches!(pair[1].kind, TokKind::Punct(',' | '}' | ';'))
            }) {
                return true;
            }
            continue;
        }
        if !item.get(1).is_some_and(|t| t.is_ident(name)) {
            continue;
        }
        if rest.is_empty() {
            let matches_kind = match kind {
                SourceItem::Public => matches!(
                    item[0].as_ident(),
                    Some(
                        "struct"
                            | "enum"
                            | "trait"
                            | "type"
                            | "fn"
                            | "mod"
                            | "union"
                            | "const"
                            | "static"
                    )
                ),
                SourceItem::Test => {
                    test && !ignored
                        && item[0].is_ident("fn")
                        && item.get(2).is_some_and(|t| t.is_punct('('))
                        && item.get(3).is_some_and(|t| t.is_punct(')'))
                        && item.last().is_some_and(|t| t.is_punct('}'))
                }
            };
            if matches_kind {
                return true;
            }
            continue;
        }
        if !item[0].is_ident("mod") || item.len() < 3 {
            continue;
        }
        let child = dir.join(name);
        if item[2].is_punct('{') && item.last().is_some_and(|t| t.is_punct('}')) {
            if module_declares(&item[3..item.len() - 1], &child, rest, kind) {
                return true;
            }
        } else if item[2].is_punct(';') {
            let file = if let Some(custom) = attrs.path_override {
                if Path::new(&custom)
                    .components()
                    .any(|c| !matches!(c, std::path::Component::Normal(_)))
                {
                    continue;
                }
                dir.join(custom)
            } else {
                let direct = child.with_extension("rs");
                if direct.is_file() {
                    direct
                } else {
                    child.join("mod.rs")
                }
            };
            if fs::read_to_string(file)
                .is_ok_and(|src| module_declares(&lex_rust(&src), &child, rest, kind))
            {
                return true;
            }
        }
    }
    false
}

/// Parse Rust visibility starting at `pos`.
/// Returns `(is_unrestricted_pub, next_index)`.
fn parse_visibility(toks: &[Tok], pos: usize, end: usize) -> (bool, usize) {
    if pos >= end || !toks[pos].is_ident("pub") {
        return (false, pos);
    }
    if pos + 1 < end && toks[pos + 1].is_punct('(') {
        let close = find_matching(toks, pos + 1, end, '(', ')');
        // `pub(crate)`, `pub(super)`, `pub(self)`, `pub(in ...)` are restricted, not public API.
        return (false, (close + 1).min(end));
    }
    (true, pos + 1)
}

fn skip_fn_qualifiers(toks: &[Tok], mut pos: usize, end: usize) -> usize {
    while pos < end {
        if toks[pos].is_ident("async")
            || toks[pos].is_ident("unsafe")
            || toks[pos].is_ident("default")
        {
            pos += 1;
            continue;
        }
        // `const fn` / `const unsafe fn` (do NOT consume `const` before `const NAME: Ty`)
        if toks[pos].is_ident("const")
            && pos + 1 < end
            && (toks[pos + 1].is_ident("fn")
                || toks[pos + 1].is_ident("unsafe")
                || toks[pos + 1].is_ident("extern"))
        {
            pos += 1;
            continue;
        }
        if toks[pos].is_ident("extern") {
            pos += 1;
            if pos < end && matches!(toks[pos].kind, TokKind::Literal(_)) {
                pos += 1;
            }
            continue;
        }
        break;
    }
    pos
}

fn resolve_submodule_file(
    current_file: &Path,
    mod_name: &str,
    path_override: Option<&str>,
) -> Option<PathBuf> {
    let parent = current_file.parent()?;
    if let Some(custom) = path_override {
        let p = parent.join(custom);
        if p.is_file() {
            return Some(p);
        }
    }
    let file_name = current_file.file_name().and_then(|s| s.to_str())?;
    let search_dir = if file_name == "lib.rs" || file_name == "mod.rs" || file_name == "main.rs" {
        parent.to_path_buf()
    } else {
        let stem = current_file.file_stem().and_then(|s| s.to_str())?;
        parent.join(stem)
    };
    let direct = search_dir.join(format!("{mod_name}.rs"));
    if direct.is_file() {
        return Some(direct);
    }
    let nested = search_dir.join(mod_name).join("mod.rs");
    if nested.is_file() {
        return Some(nested);
    }
    None
}

fn join_path(mod_path: &[String], owner: Option<&str>, item: &str) -> String {
    let mut parts: Vec<&str> = mod_path.iter().map(String::as_str).collect();
    if let Some(o) = owner {
        parts.push(o);
    }
    parts.push(item);
    parts.join("::")
}

fn parse_fn_item(
    toks: &[Tok],
    fn_pos: usize,
    end: usize,
    mod_path: &[String],
    owner: Option<&str>,
    kind: SigKind,
    rel_file: &str,
) -> (Option<Sig>, usize) {
    let line = toks[fn_pos].line;
    let Some(name) = toks.get(fn_pos + 1).and_then(Tok::as_ident) else {
        return (None, skip_item(toks, fn_pos, end));
    };
    let mut i = fn_pos + 2;
    if i < end && toks[i].is_punct('<') {
        i = skip_angle_group(toks, i, end);
    }
    if i >= end || !toks[i].is_punct('(') {
        return (None, skip_item(toks, fn_pos, end));
    }
    let close_paren = find_matching(toks, i, end, '(', ')');
    let params = parse_fn_params(&toks[i + 1..close_paren]);
    i = (close_paren + 1).min(end);

    // Optional return type `-> ...` up to `{`, `;`, or `where`
    let mut ret = None;
    if i + 1 < end && toks[i].is_punct('-') && toks[i + 1].is_punct('>') {
        let ret_start = i + 2;
        let ret_end = find_type_end(toks, ret_start, end, &['{', ';'], true);
        let ret_text = format_tokens(&toks[ret_start..ret_end]);
        if !ret_text.is_empty() {
            ret = Some(ret_text);
        }
        i = ret_end;
    }

    // Advance past optional `where` clause and body `{ ... }` or `;`
    let next_i = skip_item(toks, i, end);
    let sig = Sig {
        path: join_path(mod_path, owner, name),
        kind,
        params,
        ret,
        file: rel_file.to_owned(),
        line,
    };
    (Some(sig), next_i)
}

fn parse_fn_params(toks: &[Tok]) -> Vec<ParamSig> {
    let mut params = Vec::new();
    for slice in split_top_level_commas(toks) {
        let trimmed = strip_leading_attrs(slice);
        if trimmed.is_empty() {
            continue;
        }
        // Skip `self`, `&self`, `&mut self`, `&'a mut self`, `mut self` receivers unless typed.
        let colon_pos = find_top_level_single_colon(trimmed);
        let Some(colon) = colon_pos else {
            continue;
        };
        let pat_str = format_tokens(&trimmed[..colon]);
        let ty_str = format_tokens(&trimmed[colon + 1..]);
        if pat_str == "self" || pat_str == "mut self" {
            continue;
        }
        let clean_name = pat_str.trim_start_matches("mut ").trim().to_owned();
        if !ty_str.is_empty() {
            params.push(ParamSig {
                name: if clean_name.is_empty() {
                    "_".to_owned()
                } else {
                    clean_name
                },
                ty: ty_str,
            });
        }
    }
    params
}

fn parse_struct_item(
    toks: &[Tok],
    pos: usize,
    end: usize,
    mod_path: &[String],
    is_public: bool,
    rel_file: &str,
    out: &mut Vec<Sig>,
) -> usize {
    let Some(struct_name) = toks.get(pos + 1).and_then(Tok::as_ident) else {
        return skip_item(toks, pos, end);
    };
    let mut i = pos + 2;
    if i < end && toks[i].is_punct('<') {
        i = skip_angle_group(toks, i, end);
    }
    // Skip optional `where ...` before `{`
    while i < end && !toks[i].is_punct('{') && !toks[i].is_punct('(') && !toks[i].is_punct(';') {
        i += 1;
    }
    if i >= end {
        return end;
    }
    if toks[i].is_punct(';') {
        return i + 1;
    }
    if toks[i].is_punct('(') {
        let close = find_matching(toks, i, end, '(', ')');
        if is_public {
            for (idx, field_slice) in split_top_level_commas(&toks[i + 1..close])
                .into_iter()
                .enumerate()
            {
                let f = strip_leading_attrs(field_slice);
                let (field_pub, after_vis) = parse_visibility(f, 0, f.len());
                if field_pub && after_vis < f.len() {
                    let ty = format_tokens(&f[after_vis..]);
                    if !ty.is_empty() {
                        out.push(Sig {
                            path: join_path(mod_path, Some(struct_name), &idx.to_string()),
                            kind: SigKind::StructField,
                            params: Vec::new(),
                            ret: Some(ty),
                            file: rel_file.to_owned(),
                            line: f[after_vis].line,
                        });
                    }
                }
            }
        }
        return skip_item(toks, (close + 1).min(end), end);
    }
    if toks[i].is_punct('{') {
        let close = find_matching(toks, i, end, '{', '}');
        if is_public {
            for field_slice in split_top_level_commas(&toks[i + 1..close]) {
                let f = strip_leading_attrs(field_slice);
                let (field_pub, after_vis) = parse_visibility(f, 0, f.len());
                if !field_pub || after_vis >= f.len() {
                    continue;
                }
                if let Some(colon) = find_top_level_single_colon(&f[after_vis..]) {
                    let name = format_tokens(&f[after_vis..after_vis + colon]);
                    let ty = format_tokens(&f[after_vis + colon + 1..]);
                    if !name.is_empty() && !ty.is_empty() {
                        out.push(Sig {
                            path: join_path(mod_path, Some(struct_name), &name),
                            kind: SigKind::StructField,
                            params: Vec::new(),
                            ret: Some(ty),
                            file: rel_file.to_owned(),
                            line: f[after_vis].line,
                        });
                    }
                }
            }
        }
        return (close + 1).min(end);
    }
    skip_item(toks, i, end)
}

fn parse_enum_item(
    toks: &[Tok],
    pos: usize,
    end: usize,
    mod_path: &[String],
    is_public: bool,
    rel_file: &str,
    out: &mut Vec<Sig>,
) -> usize {
    let Some(enum_name) = toks.get(pos + 1).and_then(Tok::as_ident) else {
        return skip_item(toks, pos, end);
    };
    let mut i = pos + 2;
    while i < end && !toks[i].is_punct('{') && !toks[i].is_punct(';') {
        if toks[i].is_punct('<') {
            i = skip_angle_group(toks, i, end);
        } else {
            i += 1;
        }
    }
    if i >= end || !toks[i].is_punct('{') {
        return (i + 1).min(end);
    }
    let close = find_matching(toks, i, end, '{', '}');
    if is_public {
        for var_slice in split_top_level_commas(&toks[i + 1..close]) {
            let v = strip_leading_attrs(var_slice);
            let Some(var_name) = v.first().and_then(Tok::as_ident) else {
                continue;
            };
            if v.len() < 2 {
                continue;
            }
            let owner = format!("{enum_name}::{var_name}");
            if v[1].is_punct('(') {
                let vc = find_matching(v, 1, v.len(), '(', ')');
                for (idx, field_slice) in split_top_level_commas(&v[2..vc]).into_iter().enumerate()
                {
                    let f = strip_leading_attrs(field_slice);
                    let ty = format_tokens(f);
                    if !ty.is_empty() && !f.is_empty() {
                        out.push(Sig {
                            path: join_path(mod_path, Some(&owner), &idx.to_string()),
                            kind: SigKind::EnumField,
                            params: Vec::new(),
                            ret: Some(ty),
                            file: rel_file.to_owned(),
                            line: f[0].line,
                        });
                    }
                }
            } else if v[1].is_punct('{') {
                let vc = find_matching(v, 1, v.len(), '{', '}');
                for field_slice in split_top_level_commas(&v[2..vc]) {
                    let f = strip_leading_attrs(field_slice);
                    if let Some(colon) = find_top_level_single_colon(f) {
                        let name = format_tokens(&f[..colon]);
                        let ty = format_tokens(&f[colon + 1..]);
                        if !name.is_empty() && !ty.is_empty() && !f.is_empty() {
                            out.push(Sig {
                                path: join_path(mod_path, Some(&owner), &name),
                                kind: SigKind::EnumField,
                                params: Vec::new(),
                                ret: Some(ty),
                                file: rel_file.to_owned(),
                                line: f[0].line,
                            });
                        }
                    }
                }
            }
        }
    }
    (close + 1).min(end)
}

fn parse_trait_item(
    toks: &[Tok],
    pos: usize,
    end: usize,
    mod_path: &[String],
    is_public: bool,
    rel_file: &str,
    out: &mut Vec<Sig>,
) -> usize {
    let Some(trait_name) = toks.get(pos + 1).and_then(Tok::as_ident) else {
        return skip_item(toks, pos, end);
    };
    let mut i = pos + 2;
    while i < end && !toks[i].is_punct('{') && !toks[i].is_punct(';') {
        if toks[i].is_punct('<') {
            i = skip_angle_group(toks, i, end);
        } else {
            i += 1;
        }
    }
    if i >= end || !toks[i].is_punct('{') {
        return (i + 1).min(end);
    }
    let close = find_matching(toks, i, end, '{', '}');
    if is_public {
        let mut k = i + 1;
        let mut attrs = ItemAttrs::default();
        while k < close {
            if toks[k].is_punct('#') {
                let is_inner = k + 1 < close && toks[k + 1].is_punct('!');
                let bp = if is_inner { k + 2 } else { k + 1 };
                if bp < close && toks[bp].is_punct('[') {
                    let bc = find_matching(toks, bp, close, '[', ']');
                    if !is_inner {
                        inspect_attr(&toks[bp + 1..bc], &mut attrs);
                    }
                    k = (bc + 1).min(close);
                    continue;
                }
            }
            let item_attrs = std::mem::take(&mut attrs);
            let (_, after_vis) = parse_visibility(toks, k, close);
            let j = skip_fn_qualifiers(toks, after_vis, close);
            if j >= close {
                break;
            }
            if item_attrs.cfg_test {
                k = skip_item(toks, j, close);
                continue;
            }
            if toks[j].is_ident("fn") {
                let (sig_opt, next_k) = parse_fn_item(
                    toks,
                    j,
                    close,
                    mod_path,
                    Some(trait_name),
                    SigKind::TraitMethod,
                    rel_file,
                );
                if let Some(sig) = sig_opt {
                    out.push(sig);
                }
                k = next_k;
            } else {
                k = skip_item(toks, j, close);
            }
        }
    }
    (close + 1).min(end)
}

fn parse_type_alias(
    toks: &[Tok],
    pos: usize,
    end: usize,
    mod_path: &[String],
    rel_file: &str,
) -> (Option<Sig>, usize) {
    let line = toks[pos].line;
    let Some(name) = toks.get(pos + 1).and_then(Tok::as_ident) else {
        return (None, skip_item(toks, pos, end));
    };
    let mut i = pos + 2;
    if i < end && toks[i].is_punct('<') {
        i = skip_angle_group(toks, i, end);
    }
    while i < end && !toks[i].is_punct('=') && !toks[i].is_punct(';') {
        i += 1;
    }
    if i >= end || !toks[i].is_punct('=') {
        return (None, (i + 1).min(end));
    }
    let rhs_start = i + 1;
    let rhs_end = find_type_end(toks, rhs_start, end, &[';'], false);
    let rhs = format_tokens(&toks[rhs_start..rhs_end]);
    let next_i = (rhs_end + 1).min(end);
    if rhs.is_empty() {
        return (None, next_i);
    }
    (
        Some(Sig {
            path: join_path(mod_path, None, name),
            kind: SigKind::TypeAlias,
            params: Vec::new(),
            ret: Some(rhs),
            file: rel_file.to_owned(),
            line,
        }),
        next_i,
    )
}

fn parse_const_or_static(
    toks: &[Tok],
    pos: usize,
    end: usize,
    mod_path: &[String],
    kind: SigKind,
    rel_file: &str,
) -> (Option<Sig>, usize) {
    let line = toks[pos].line;
    let mut i = pos + 1;
    if i < end && toks[i].is_ident("mut") {
        i += 1;
    }
    let Some(name) = toks.get(i).and_then(Tok::as_ident) else {
        return (None, skip_item(toks, pos, end));
    };
    i += 1;
    if i >= end || !toks[i].is_punct(':') {
        return (None, skip_item(toks, pos, end));
    }
    let ty_start = i + 1;
    let ty_end = find_type_end(toks, ty_start, end, &['=', ';'], false);
    let ty = format_tokens(&toks[ty_start..ty_end]);
    let next_i = skip_item(toks, ty_end, end);
    if ty.is_empty() {
        return (None, next_i);
    }
    (
        Some(Sig {
            path: join_path(mod_path, None, name),
            kind,
            params: Vec::new(),
            ret: Some(ty),
            file: rel_file.to_owned(),
            line,
        }),
        next_i,
    )
}

fn parse_impl_block(
    toks: &[Tok],
    pos: usize,
    end: usize,
    mod_path: &[String],
    filter: Option<&BTreeSet<String>>,
    rel_file: &str,
    out: &mut Vec<Sig>,
) -> usize {
    let mut i = pos + 1;
    if i < end && toks[i].is_punct('<') {
        i = skip_angle_group(toks, i, end);
    }
    let header_start = i;
    while i < end && !toks[i].is_punct('{') && !toks[i].is_punct(';') {
        if toks[i].is_punct('<') {
            i = skip_angle_group(toks, i, end);
        } else {
            i += 1;
        }
    }
    if i >= end || !toks[i].is_punct('{') {
        return (i + 1).min(end);
    }
    let header = &toks[header_start..i];
    let close = find_matching(toks, i, end, '{', '}');

    // Trait impl (`impl Trait for Target`) has top-level `for` in header; skip it.
    let is_trait_impl = has_top_level_keyword(header, "for");
    if is_trait_impl {
        return (close + 1).min(end);
    }

    let owner_name = extract_impl_target_name(header);
    if let Some(owner) = &owner_name {
        if !filter_allows(filter, owner) {
            return (close + 1).min(end);
        }
    } else if filter.is_some() {
        return (close + 1).min(end);
    }
    let mut k = i + 1;
    let mut attrs = ItemAttrs::default();
    while k < close {
        if toks[k].is_punct('#') {
            let is_inner = k + 1 < close && toks[k + 1].is_punct('!');
            let bp = if is_inner { k + 2 } else { k + 1 };
            if bp < close && toks[bp].is_punct('[') {
                let bc = find_matching(toks, bp, close, '[', ']');
                if !is_inner {
                    inspect_attr(&toks[bp + 1..bc], &mut attrs);
                }
                k = (bc + 1).min(close);
                continue;
            }
        }
        let item_attrs = std::mem::take(&mut attrs);
        let (is_pub, after_vis) = parse_visibility(toks, k, close);
        let j = skip_fn_qualifiers(toks, after_vis, close);
        if j >= close {
            break;
        }
        if item_attrs.cfg_test {
            k = skip_item(toks, j, close);
            continue;
        }
        if toks[j].is_ident("fn") {
            let (sig_opt, next_k) = parse_fn_item(
                toks,
                j,
                close,
                mod_path,
                owner_name.as_deref(),
                SigKind::Method,
                rel_file,
            );
            if is_pub && let Some(sig) = sig_opt {
                out.push(sig);
            }
            k = next_k;
        } else if toks[j].is_ident("const") {
            let (sig_opt, next_k) = parse_const_or_static(
                toks,
                j,
                close,
                &match &owner_name {
                    Some(o) => {
                        let mut p = mod_path.to_vec();
                        p.push(o.clone());
                        p
                    }
                    None => mod_path.to_vec(),
                },
                SigKind::Const,
                rel_file,
            );
            if is_pub && let Some(sig) = sig_opt {
                out.push(sig);
            }
            k = next_k;
        } else {
            k = skip_item(toks, j, close);
        }
    }

    (close + 1).min(end)
}

fn has_top_level_keyword(toks: &[Tok], kw: &str) -> bool {
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < toks.len() {
        if toks[i].is_punct('(') || toks[i].is_punct('[') || toks[i].is_punct('{') {
            depth += 1;
        } else if toks[i].is_punct(')') || toks[i].is_punct(']') || toks[i].is_punct('}') {
            depth = depth.saturating_sub(1);
        } else if toks[i].is_punct('<') {
            i = skip_angle_group(toks, i, toks.len());
            continue;
        } else if depth == 0 && toks[i].is_ident(kw) {
            return true;
        } else if depth == 0 && toks[i].is_ident("where") {
            break;
        }
        i += 1;
    }
    false
}

fn extract_impl_target_name(header: &[Tok]) -> Option<String> {
    // Extract the final path segment before `<` or `where`.
    let mut last_ident: Option<String> = None;
    let mut i = 0usize;
    while i < header.len() {
        if header[i].is_ident("where") || header[i].is_punct('<') {
            break;
        }
        if let Some(id) = header[i].as_ident() {
            last_ident = Some(id.to_owned());
        }
        i += 1;
    }
    last_ident
}

fn find_matching(toks: &[Tok], open_pos: usize, end: usize, open: char, close: char) -> usize {
    let mut depth = 0usize;
    let mut i = open_pos;
    while i < end {
        if toks[i].is_punct(open) {
            depth += 1;
        } else if toks[i].is_punct(close) {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i;
            }
        }
        i += 1;
    }
    end
}

fn skip_angle_group(toks: &[Tok], open_pos: usize, end: usize) -> usize {
    let mut angle = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut i = open_pos;
    while i < end {
        if toks[i].is_punct('(') {
            paren += 1;
        } else if toks[i].is_punct(')') {
            paren = paren.saturating_sub(1);
        } else if toks[i].is_punct('[') {
            bracket += 1;
        } else if toks[i].is_punct(']') {
            bracket = bracket.saturating_sub(1);
        } else if paren == 0 && bracket == 0 {
            // Do not treat `->` inside `Fn(A) -> B` as closing `>`
            if toks[i].is_punct('-') && i + 1 < end && toks[i + 1].is_punct('>') {
                i += 2;
                continue;
            }
            if toks[i].is_punct('<') {
                angle += 1;
            } else if toks[i].is_punct('>') {
                angle = angle.saturating_sub(1);
                if angle == 0 {
                    return i + 1;
                }
            }
        }
        i += 1;
    }
    end
}

fn find_type_end(
    toks: &[Tok],
    start: usize,
    end: usize,
    stop_chars: &[char],
    stop_on_where: bool,
) -> usize {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut angle = 0usize;
    let mut brace = 0usize;
    let mut i = start;
    while i < end {
        if paren == 0 && bracket == 0 && angle == 0 && brace == 0 {
            if stop_on_where && toks[i].is_ident("where") {
                return i;
            }
            if let TokKind::Punct(c) = toks[i].kind
                && stop_chars.contains(&c)
            {
                return i;
            }
        }
        if toks[i].is_punct('-') && i + 1 < end && toks[i + 1].is_punct('>') {
            i += 2;
            continue;
        }
        match toks[i].kind {
            TokKind::Punct('(') => paren += 1,
            TokKind::Punct(')') => paren = paren.saturating_sub(1),
            TokKind::Punct('[') => bracket += 1,
            TokKind::Punct(']') => bracket = bracket.saturating_sub(1),
            TokKind::Punct('{') => brace += 1,
            TokKind::Punct('}') => brace = brace.saturating_sub(1),
            TokKind::Punct('<') if paren == 0 && bracket == 0 && brace == 0 => angle += 1,
            TokKind::Punct('>') if paren == 0 && bracket == 0 && brace == 0 => {
                angle = angle.saturating_sub(1);
            }
            _ => {}
        }
        i += 1;
    }
    end
}

fn skip_item(toks: &[Tok], mut pos: usize, end: usize) -> usize {
    while pos < end {
        if toks[pos].is_punct(';') {
            return pos + 1;
        }
        if toks[pos].is_punct('{') {
            let close = find_matching(toks, pos, end, '{', '}');
            return (close + 1).min(end);
        }
        if toks[pos].is_punct('(') {
            let close = find_matching(toks, pos, end, '(', ')');
            pos = (close + 1).min(end);
            continue;
        }
        if toks[pos].is_punct('[') {
            let close = find_matching(toks, pos, end, '[', ']');
            pos = (close + 1).min(end);
            continue;
        }
        pos += 1;
    }
    end
}

fn split_top_level_commas(toks: &[Tok]) -> Vec<&[Tok]> {
    let mut parts = Vec::new();
    let mut start = 0usize;
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut angle = 0usize;
    let mut i = 0usize;
    while i < toks.len() {
        if toks[i].is_punct('-') && i + 1 < toks.len() && toks[i + 1].is_punct('>') {
            i += 2;
            continue;
        }
        match toks[i].kind {
            TokKind::Punct('(') => paren += 1,
            TokKind::Punct(')') => paren = paren.saturating_sub(1),
            TokKind::Punct('[') => bracket += 1,
            TokKind::Punct(']') => bracket = bracket.saturating_sub(1),
            TokKind::Punct('{') => brace += 1,
            TokKind::Punct('}') => brace = brace.saturating_sub(1),
            TokKind::Punct('<') if paren == 0 && bracket == 0 && brace == 0 => angle += 1,
            TokKind::Punct('>') if paren == 0 && bracket == 0 && brace == 0 => {
                angle = angle.saturating_sub(1);
            }
            TokKind::Punct(',') if paren == 0 && bracket == 0 && brace == 0 && angle == 0 => {
                parts.push(&toks[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    if start < toks.len() {
        parts.push(&toks[start..]);
    }
    parts
}

fn strip_leading_attrs(mut slice: &[Tok]) -> &[Tok] {
    while !slice.is_empty() && slice[0].is_punct('#') {
        if slice.len() >= 2 && slice[1].is_punct('[') {
            let close = find_matching(slice, 1, slice.len(), '[', ']');
            let next = (close + 1).min(slice.len());
            slice = &slice[next..];
        } else {
            break;
        }
    }
    slice
}

fn find_top_level_single_colon(toks: &[Tok]) -> Option<usize> {
    let mut paren = 0usize;
    let mut bracket = 0usize;
    let mut brace = 0usize;
    let mut i = 0usize;
    while i < toks.len() {
        match toks[i].kind {
            TokKind::Punct('(') => paren += 1,
            TokKind::Punct(')') => paren = paren.saturating_sub(1),
            TokKind::Punct('[') => bracket += 1,
            TokKind::Punct(']') => bracket = bracket.saturating_sub(1),
            TokKind::Punct('{') => brace += 1,
            TokKind::Punct('}') => brace = brace.saturating_sub(1),
            TokKind::Punct(':') if paren == 0 && bracket == 0 && brace == 0 => {
                // Skip path separator `::`
                if i + 1 < toks.len() && toks[i + 1].is_punct(':') {
                    i += 2;
                    continue;
                }
                return Some(i);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn format_tokens(toks: &[Tok]) -> String {
    let mut out = String::new();
    for (idx, tok) in toks.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|p| toks.get(p));
        let needs_space = match (prev.map(|t| &t.kind), &tok.kind) {
            (None, _) => false,
            (
                Some(TokKind::Ident(_) | TokKind::Lifetime(_) | TokKind::Literal(_)),
                TokKind::Ident(_) | TokKind::Lifetime(_) | TokKind::Literal(_),
            ) => true,
            (Some(TokKind::Punct(',' | ';')), _) => true,
            (Some(TokKind::Punct('=')), _) | (_, TokKind::Punct('=')) => true,
            (Some(TokKind::Punct('>')), TokKind::Ident(_) | TokKind::Punct('&' | '[' | '(')) => {
                // Space after `->`
                idx >= 2 && toks[idx - 2].is_punct('-')
            }
            (_, TokKind::Punct('-')) if idx + 1 < toks.len() && toks[idx + 1].is_punct('>') => true,
            (Some(TokKind::Ident(kw)), TokKind::Punct('&' | '[' | '(' | '*'))
                if kw == "mut" || kw == "impl" || kw == "dyn" =>
            {
                true
            }
            (Some(TokKind::Punct('&')), TokKind::Ident(kw)) if kw == "mut" => false,
            _ => false,
        };
        if needs_space {
            out.push(' ');
        }
        match &tok.kind {
            TokKind::Ident(s) | TokKind::Lifetime(s) | TokKind::Literal(s) => out.push_str(s),
            TokKind::Punct(c) => out.push(*c),
        }
    }
    out
}

// ============================================================================
// Rule L-7: Counting EvidenceSink and hot-loop chunking assertion
// ============================================================================

/// One recorded invocation observed by [`CountingEvidenceSink`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedEvidenceCall {
    pub kind: EvidenceKind,
    pub payload_bytes: usize,
    pub id: EvidenceId,
}

/// Real [`EvidenceSink`] implementation for L-7 hot-loop tests (`N34-05`).
///
/// Computes the genuine content-derived [`EvidenceId`] for every record handed to it
/// while counting exact calls and payload bytes (not a store mock).
#[derive(Debug, Default)]
pub struct CountingEvidenceSink {
    calls: Mutex<Vec<RecordedEvidenceCall>>,
}

impl CountingEvidenceSink {
    /// Construct an empty counting sink.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Total number of [`EvidenceSink::record`] calls observed.
    #[must_use]
    pub fn call_count(&self) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }

    /// Exact sum of `item.payload.len()` across all observed calls.
    #[must_use]
    pub fn total_bytes(&self) -> usize {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|c| c.payload_bytes)
            .sum()
    }

    /// Snapshot of every recorded call in invocation order.
    #[must_use]
    pub fn calls(&self) -> Vec<RecordedEvidenceCall> {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Clear recorded calls and byte counts between test phases.
    pub fn reset(&self) {
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }
}

impl EvidenceSink for CountingEvidenceSink {
    #[allow(clippy::result_large_err)]
    fn record(&self, item: EvidenceRecord<'_>) -> Result<EvidenceId, Refusal> {
        let id = item.evidence_id();
        let entry = RecordedEvidenceCall {
            kind: item.kind,
            payload_bytes: item.payload.len(),
            id,
        };
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(entry);
        Ok(id)
    }
}

/// Verify Rule L-7 hot-loop discipline over `K` simulation steps with chunk size `chunk_steps`.
///
/// `calls_after_each_step[s - 1]` holds `sink.call_count()` immediately after step `s` (`1..=K`).
/// Passes iff zero sink calls occur between chunk boundaries (`s % chunk_steps != 0`) and at
/// most one sink call occurs at each chunk boundary (`s % chunk_steps == 0`).
pub fn check_chunked_sink_usage(
    calls_after_each_step: &[usize],
    chunk_steps: usize,
) -> Result<(), String> {
    if chunk_steps == 0 {
        return Err("rule L-7: chunk_steps must be >= 1".to_owned());
    }
    let mut prev = 0usize;
    for (idx, &observed) in calls_after_each_step.iter().enumerate() {
        let step = idx + 1;
        if observed < prev {
            return Err(format!(
                "rule L-7: non-monotonic sink call count at step {step} ({observed} < {prev})"
            ));
        }
        let delta = observed - prev;
        if step % chunk_steps != 0 && delta > 0 {
            return Err(format!(
                "rule L-7 violation: hot loop emitted {delta} evidence sink call(s) on interior step {step} (chunk size {chunk_steps}); total calls after {} steps = {}",
                calls_after_each_step.len(),
                calls_after_each_step.last().copied().unwrap_or(0)
            ));
        }
        if step % chunk_steps == 0 && delta > 1 {
            return Err(format!(
                "rule L-7 violation: hot loop emitted {delta} evidence sink calls at chunk boundary step {step} (expected <= 1 per chunk)"
            ));
        }
        prev = observed;
    }
    Ok(())
}

/// Assert Rule L-7 hot-loop chunking discipline, failing with a message naming `rule L-7`.
pub fn assert_chunked_sink_usage(calls_after_each_step: &[usize], chunk_steps: usize) {
    let result = check_chunked_sink_usage(calls_after_each_step, chunk_steps);
    assert!(result.is_ok(), "{}", result.err().unwrap_or_default());
}

#[cfg(test)]
mod tests {
    use std::env;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::*;
    use crate::evidence::{ClaimKind, DetClass, EvidenceClass};
    use crate::id::hash_blob;

    static SEQ: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn number_bindings_reads_every_spelling_of_one_number() {
        for source in [
            "const ALPHA: f64 = 1e-3;",
            "let alpha = 0.001;",
            "let alpha: f64 = 1.0e-3_f64;",
            "static ALPHA: f64 = 0.001_000;",
            "Config { alpha: 0.001 }",
            "Config { alpha: 1e-3f64, beta: 2.0 }",
            "self.alpha = 1.0 / 1000.0;",
            "let alpha: Option<Level> = 1E-3;",
            "levels::alpha = 1. / 1000.;",
        ] {
            let found = number_bindings(source);
            let alpha: Vec<_> = found
                .iter()
                .filter(|b| b.name.eq_ignore_ascii_case("alpha"))
                .collect();
            assert_eq!(alpha.len(), 1, "{source}: {found:?}");
            assert_eq!(alpha[0].value.to_bits(), 1e-3_f64.to_bits(), "{source}");
            assert!(found.iter().all(|b| b.name != "f64"), "{source}: {found:?}");
        }
    }

    #[test]
    fn number_bindings_skips_what_binds_no_number() {
        for source in [
            "// const ALPHA: f64 = 1e-3;",
            "/* let alpha = 1e-3; */",
            "let text = \"const ALPHA: f64 = 1e-3;\";",
            "if alpha == 1e-3 {}",
            "if alpha <= 1e-3 {}",
            "let alpha = 1e-3 * scale;",
            "let alpha = level(1e-3);",
            "match alpha { alpha => 1e-3 }",
            "fn f(alpha: f64, tail: f64) -> f64 { tail }",
            "for alpha in 0..1 {}",
            "let alpha = 0..5;",
        ] {
            let found = number_bindings(source);
            assert!(
                found.iter().all(|b| !b.name.eq_ignore_ascii_case("alpha")),
                "{source}: {found:?}"
            );
        }
        let lines = number_bindings("let a = 1;\n// b = 2\nlet c: u32 = 3;\n");
        assert_eq!(
            lines.iter().map(|b| (&*b.name, b.line)).collect::<Vec<_>>(),
            [("a", 1), ("c", 3)]
        );
    }

    fn synthetic_crate(label: &str, files: &[(&str, &str)]) -> PathBuf {
        let base = env::var_os("BIG_SCRATCH")
            .or_else(|| env::var_os("TMPDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = base
            .join("frob-AzureCarp")
            .join(format!("l6_l7-{label}-{nanos}-{seq}"));
        for (rel, body) in files {
            let p = root.join(rel);
            if let Some(parent) = p.parent() {
                fs::create_dir_all(parent).expect("create synthetic crate dir");
            }
            fs::write(&p, body).expect("write synthetic source");
        }
        root
    }

    #[test]
    fn scan_finds_pub_fn_param_and_return() {
        let dir = synthetic_crate(
            "pub_fn",
            &[(
                "src/lib.rs",
                r#"
pub fn set_gain(k: f64) {}
pub fn read_temp() -> f32 { 0.0 }
"#,
            )],
        );
        let sigs = public_signatures(&dir);
        assert_eq!(sigs.len(), 2);

        let err = check_no_bare_float(&sigs, "[crate]\nlayer = 3\n")
            .expect_err("bare f64 param and f32 return must fail L-6");
        let rendered: Vec<String> = err.iter().map(ToString::to_string).collect();
        assert!(
            rendered.iter().any(|s| s.contains("set_gain")
                && s.contains("parameter `k`")
                && s.contains("f64")
                && s.contains("rule L-6")),
            "expected set_gain param violation naming k and rule L-6, got: {rendered:?}"
        );
        assert!(
            rendered.iter().any(|s| s.contains("read_temp")
                && s.contains("return type")
                && s.contains("f32")
                && s.contains("rule L-6")),
            "expected read_temp return violation naming f32 and rule L-6, got: {rendered:?}"
        );
    }

    #[test]
    fn scan_ignores_private_and_pub_crate() {
        let dir = synthetic_crate(
            "priv_pub_crate",
            &[(
                "src/lib.rs",
                r#"
fn private_helper(x: f64) -> f64 { x }
pub(crate) fn internal_gain(k: f64) -> f32 { k as f32 }
pub(super) struct InternalBuf { pub raw: f64 }
pub struct PublicSafe {
    pub count: u32,
    private_cache: f64,
    pub(crate) crate_cache: f32,
}
impl PublicSafe {
    fn priv_method(&self, x: f64) -> f64 { x }
    pub(crate) fn crate_method(&self, x: f32) -> f32 { x }
    pub fn count(&self) -> u32 { self.count }
}
"#,
            )],
        );
        let sigs = public_signatures(&dir);
        assert!(
            sigs.iter().all(|s| s.path == "PublicSafe::count"),
            "only PublicSafe::count field and method should be scanned, got: {sigs:?}"
        );
        check_no_bare_float(&sigs, "[crate]\nlayer = 3\n")
            .expect("private and pub(crate) floats must be ignored");
    }

    #[test]
    fn scan_finds_pub_struct_field() {
        let dir = synthetic_crate(
            "struct_field",
            &[(
                "src/lib.rs",
                r#"
pub struct Spring {
    pub stiffness: f64,
    damping_private: f64,
}
pub struct TupleWrap(pub f32, f64);
"#,
            )],
        );
        let sigs = public_signatures(&dir);
        let err = check_no_bare_float(&sigs, "[crate]\nlayer = 2\n")
            .expect_err("pub struct fields with bare floats must fail");
        let rendered: Vec<String> = err.iter().map(ToString::to_string).collect();
        assert_eq!(
            err.len(),
            2,
            "expected exactly 2 pub field violations: {rendered:?}"
        );
        assert!(
            rendered
                .iter()
                .any(|s| s.contains("Spring::stiffness") && s.contains("f64"))
        );
        assert!(
            rendered
                .iter()
                .any(|s| s.contains("TupleWrap::0") && s.contains("f32"))
        );
    }

    #[test]
    fn scan_finds_pub_trait_method() {
        let dir = synthetic_crate(
            "trait_method",
            &[(
                "src/lib.rs",
                r#"
pub trait Gain {
    fn k(&self) -> f64;
}
trait PrivateTrait {
    fn hidden(&self) -> f64;
}
"#,
            )],
        );
        let sigs = public_signatures(&dir);
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].path, "Gain::k");
        assert_eq!(sigs[0].kind, SigKind::TraitMethod);
        let err = check_no_bare_float(&sigs, "[crate]\nlayer = 3\n")
            .expect_err("pub trait method returning f64 must be reported");
        assert!(err[0].to_string().contains("Gain::k"));
        assert!(err[0].to_string().contains("rule L-6"));
    }

    #[test]
    fn pub_type_alias_of_f64_is_reported() {
        let dir = synthetic_crate(
            "type_alias",
            &[(
                "src/lib.rs",
                r#"
pub type RawTorque = f64;
type PrivateScalar = f64;
pub(crate) type CrateScalar = f32;
"#,
            )],
        );
        let sigs = public_signatures(&dir);
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].path, "RawTorque");
        assert_eq!(sigs[0].kind, SigKind::TypeAlias);
        let err = check_no_bare_float(&sigs, "[crate]\nlayer = 3\n")
            .expect_err("pub type alias of f64 must be reported");
        assert!(err[0].to_string().contains("RawTorque"));
    }

    #[test]
    fn scan_follows_pub_modules_only() {
        let dir = synthetic_crate(
            "pub_mods_only",
            &[
                (
                    "src/lib.rs",
                    r#"
pub mod visible;
mod hidden;
pub(crate) mod internal;
"#,
                ),
                ("src/visible.rs", "pub fn ok_len(n: u32) -> u32 { n }\n"),
                ("src/hidden.rs", "pub fn leak_a(x: f64) -> f64 { x }\n"),
                ("src/internal.rs", "pub fn leak_b(x: f32) -> f32 { x }\n"),
            ],
        );
        let sigs = public_signatures(&dir);
        assert_eq!(sigs.len(), 1);
        assert_eq!(sigs[0].path, "visible::ok_len");
        check_no_bare_float(&sigs, "[crate]\nlayer = 3\n")
            .expect("private and pub(crate) modules must not be traversed");
    }

    #[test]
    fn scan_handles_generics_and_references() {
        let dir = synthetic_crate(
            "generics_refs",
            &[(
                "src/lib.rs",
                r#"
pub fn take_slice(xs: &[f64]) {}
pub fn maybe_val(v: Option<f64>) {}
pub fn stream_vals() -> impl Iterator<Item = f32> { std::iter::empty() }
"#,
            )],
        );
        let sigs = public_signatures(&dir);
        let err = check_no_bare_float(&sigs, "[crate]\nlayer = 3\n")
            .expect_err("generic and reference forms of f64/f32 must all be reported");
        let rendered: Vec<String> = err.iter().map(ToString::to_string).collect();
        assert_eq!(err.len(), 3, "expected 3 findings, got: {rendered:?}");
        assert!(
            rendered
                .iter()
                .any(|s| s.contains("take_slice") && s.contains("&[f64]"))
        );
        assert!(
            rendered
                .iter()
                .any(|s| s.contains("maybe_val") && s.contains("Option<f64>"))
        );
        assert!(
            rendered
                .iter()
                .any(|s| s.contains("stream_vals") && s.contains("f32"))
        );
    }

    #[test]
    fn allow_list_requires_reason() {
        let dir = synthetic_crate(
            "allow_reason",
            &[("src/lib.rs", "pub fn raw_buf(xs: &[f32]) {}\n")],
        );
        let sigs = public_signatures(&dir);
        let bad_contract = r#"
[crate]
layer = 3

[api.float_ok]
"raw_buf" = "   "
"#;
        let err = check_no_bare_float(&sigs, bad_contract)
            .expect_err("empty [api.float_ok] reason must fail");
        assert!(
            err.iter()
                .any(|v| matches!(v, L6Violation::EmptyAllowReason { path } if path == "raw_buf")),
            "expected EmptyAllowReason for raw_buf, got: {err:?}"
        );

        let good_contract = r#"
[crate]
layer = 3

[api.float_ok]
"raw_buf" = "Raw device buffer slice with dimension stored in buffer schema"
"#;
        check_no_bare_float(&sigs, good_contract)
            .expect("documented [api.float_ok] entry must pass");
    }

    #[test]
    fn stale_allow_entry_fails() {
        let dir = synthetic_crate(
            "stale_allow",
            &[("src/lib.rs", "pub fn current_api(n: u64) -> u64 { n }\n")],
        );
        let sigs = public_signatures(&dir);
        let stale_contract = r#"
[crate]
layer = 3

[api.float_ok]
"removed::old_raw_fn" = "Previously exempted raw float function"
"#;
        let err = check_no_bare_float(&sigs, stale_contract)
            .expect_err("stale [api.float_ok] entry must fail");
        assert!(
            err.iter().any(|v| matches!(
                v,
                L6Violation::StaleAllowEntry { path } if path == "removed::old_raw_fn"
            )),
            "expected StaleAllowEntry for removed::old_raw_fn, got: {err:?}"
        );
    }

    #[test]
    fn qty_types_pass() {
        let dir = synthetic_crate(
            "qty_pass",
            &[(
                "src/lib.rs",
                r#"
pub fn step_length(l: qty::Length, tf: Transform<A, B>, r: Ratio, count: u32) -> qty::Stiffness {
    let _ = (l, tf, r, count);
    todo!()
}
pub mod qty {
    pub fn from_raw(raw: f64) -> f64 { raw }
}
"#,
            )],
        );
        let sigs = public_signatures(&dir);
        assert!(sigs.iter().any(|s| s.path == "step_length"));
        check_no_bare_float(&sigs, "[crate]\nlayer = 3\n")
            .expect("qty types, Transform, Ratio, u32, and qty constructor module must pass");
    }

    #[test]
    fn counting_sink_counts() {
        let sink = CountingEvidenceSink::new();
        assert_eq!(sink.call_count(), 0);
        assert_eq!(sink.total_bytes(), 0);

        let inputs = [hash_blob(b"seed-input")];
        let rec1 = EvidenceRecord::new(
            EvidenceKind::ChunkRange,
            ClaimKind::KnownAnswer,
            EvidenceClass::Tested,
            DetClass::D0Exact,
            &inputs,
            1,
            b"chunk-payload-alpha",
        );
        let rec2 = EvidenceRecord::new(
            EvidenceKind::ChunkRange,
            ClaimKind::KnownAnswer,
            EvidenceClass::Tested,
            DetClass::D0Exact,
            &inputs,
            2,
            b"chunk-payload-beta-1234",
        );

        let id1 = sink.record(rec1).expect("record 1");
        let id2 = sink.record(rec2).expect("record 2");

        // Returns real content-derived identifiers matching EvidenceRecord::evidence_id().
        assert_eq!(id1, rec1.evidence_id());
        assert_eq!(id2, rec2.evidence_id());
        assert_ne!(id1, id2);
        assert_eq!(sink.call_count(), 2);
        assert_eq!(
            sink.total_bytes(),
            b"chunk-payload-alpha".len() + b"chunk-payload-beta-1234".len()
        );
        let calls = sink.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].id, id1);
        assert_eq!(calls[1].payload_bytes, b"chunk-payload-beta-1234".len());

        sink.reset();
        assert_eq!(sink.call_count(), 0);
        assert_eq!(sink.total_bytes(), 0);
    }

    #[test]
    fn per_step_sink_call_is_caught() {
        // Synthetic stepping loop over 4 worlds with chunks of 64 steps, run for K = 64 and K = 128.
        const WORLDS: usize = 4;
        const CHUNK_STEPS: usize = 64;
        let input_digest = [hash_blob(b"synthetic-4-worlds")];

        let run_loop = |steps: usize, emit_per_step: bool| -> (CountingEvidenceSink, Vec<usize>) {
            let sink = CountingEvidenceSink::new();
            let mut counts_after_step = Vec::with_capacity(steps);
            let mut chunk_acc: u64 = 0;

            for step in 1..=steps {
                for w in 0..WORLDS {
                    chunk_acc = chunk_acc.wrapping_add((step * (w + 1)) as u64);
                }
                if emit_per_step {
                    let payload = chunk_acc.to_le_bytes();
                    let rec = EvidenceRecord::new(
                        EvidenceKind::ChunkRange,
                        ClaimKind::KnownAnswer,
                        EvidenceClass::Tested,
                        DetClass::D0Exact,
                        &input_digest,
                        step as u64,
                        &payload,
                    );
                    let _ = sink.record(rec).expect("per-step record");
                } else if step % CHUNK_STEPS == 0 {
                    let payload = chunk_acc.to_le_bytes();
                    let rec = EvidenceRecord::new(
                        EvidenceKind::ChunkRange,
                        ClaimKind::KnownAnswer,
                        EvidenceClass::Tested,
                        DetClass::D0Exact,
                        &input_digest,
                        (step / CHUNK_STEPS) as u64,
                        &payload,
                    );
                    let _ = sink.record(rec).expect("per-chunk record");
                }
                counts_after_step.push(sink.call_count());
            }
            (sink, counts_after_step)
        };

        // Chunked variant: 1 call at K = 64, 2 calls at K = 128, zero calls between boundaries.
        let (chunked_64, trace_64) = run_loop(64, false);
        assert_eq!(chunked_64.call_count(), 1);
        assert_chunked_sink_usage(&trace_64, CHUNK_STEPS);

        let (chunked_128, trace_128) = run_loop(128, false);
        assert_eq!(chunked_128.call_count(), 2);
        assert_chunked_sink_usage(&trace_128, CHUNK_STEPS);

        // Planted per-step variant: 64 and 128 calls -> caught, naming rule L-7.
        let (per_step_64, bad_trace_64) = run_loop(64, true);
        assert_eq!(per_step_64.call_count(), 64);
        let err64 = check_chunked_sink_usage(&bad_trace_64, CHUNK_STEPS)
            .expect_err("per-step sink calls at K=64 must fail L-7");
        assert!(
            err64.contains("rule L-7"),
            "error must name rule L-7: {err64}"
        );

        let (per_step_128, bad_trace_128) = run_loop(128, true);
        assert_eq!(per_step_128.call_count(), 128);
        let err128 = check_chunked_sink_usage(&bad_trace_128, CHUNK_STEPS)
            .expect_err("per-step sink calls at K=128 must fail L-7");
        assert!(
            err128.contains("rule L-7"),
            "error must name rule L-7: {err128}"
        );
    }
}
