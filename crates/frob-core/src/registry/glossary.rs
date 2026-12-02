#![deny(unsafe_code)]

//! Glossary term registry loader (`registries/glossary.toml`, `NAB-01`, Appendix A).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7);
//! pure `std` over `crate::registry::toml`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::Path;

use crate::registry::toml::{self, Fields, Spanned, TomlError, Value};

/// Required top-level `schema` value of `registries/glossary.toml`.
pub const GLOSSARY_SCHEMA: &str = "frob.glossary/1";
/// Maximum permitted Unicode scalar count of a term's `meaning` field.
pub const MAX_MEANING_CHARS: usize = 320;
/// Exact ordered property names of one `[[term]]` record (matches `glossary.schema.json`).
pub const TERM_FIELDS: &[&str] = &[
    "id",
    "term",
    "printed_term",
    "sense",
    "code",
    "kind",
    "meaning",
    "defined_in",
    "constructs",
    "aliases",
    "owner_crate",
    "design_values",
    "structural",
    "see",
];

/// Closed kind taxonomy of a glossary term (`NAB-01` step 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TermKind {
    Concept,
    Subsystem,
    Label,
    Binary,
    Class,
    Quantity,
    Record,
}

impl TermKind {
    #[must_use]
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "concept" => Some(Self::Concept),
            "subsystem" => Some(Self::Subsystem),
            "label" => Some(Self::Label),
            "binary" => Some(Self::Binary),
            "class" => Some(Self::Class),
            "quantity" => Some(Self::Quantity),
            "record" => Some(Self::Record),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Concept => "concept",
            Self::Subsystem => "subsystem",
            Self::Label => "label",
            Self::Binary => "binary",
            Self::Class => "class",
            Self::Quantity => "quantity",
            Self::Record => "record",
        }
    }
}

/// One validated `[[term]]` record from `registries/glossary.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Term {
    pub id: String,
    pub term: String,
    /// Optional rendered Term column for multi-name rows (round-4 review note #1).
    pub printed_term: String,
    pub sense: String,
    pub code: bool,
    pub kind: TermKind,
    pub meaning: String,
    pub defined_in: Vec<String>,
    pub constructs: Vec<String>,
    pub aliases: Vec<String>,
    pub owner_crate: String,
    pub design_values: bool,
    pub structural: bool,
    pub see: String,
}

/// Typed error code emitted by the glossary loader (`NAB-01` step 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlossaryErrorCode {
    Io,
    Schema,
    DuplicateId,
    DuplicateTermSense,
    MissingSense,
    Unsorted,
    NoDefinition,
    MeaningTooLong,
    NumberUnlabelled,
    SeeUnresolved,
}

impl GlossaryErrorCode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Io => "gloss.io",
            Self::Schema => "gloss.schema",
            Self::DuplicateId => "gloss.duplicate-id",
            Self::DuplicateTermSense => "gloss.duplicate-term-sense",
            Self::MissingSense => "gloss.missing-sense",
            Self::Unsorted => "gloss.unsorted",
            Self::NoDefinition => "gloss.no-definition",
            Self::MeaningTooLong => "gloss.meaning-too-long",
            Self::NumberUnlabelled => "gloss.number-unlabelled",
            Self::SeeUnresolved => "gloss.see-unresolved",
        }
    }
}

/// Typed error returned by [`load`], [`parse_bytes`], and [`parse_str`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistryError {
    pub code: GlossaryErrorCode,
    pub path: String,
    pub detail: String,
}

impl RegistryError {
    fn new(code: GlossaryErrorCode, path: &str, detail: impl Into<String>) -> Self {
        Self {
            code,
            path: path.to_owned(),
            detail: detail.into(),
        }
    }

    fn schema(path: &str, detail: impl Into<String>) -> Self {
        Self::new(GlossaryErrorCode::Schema, path, detail)
    }

    #[must_use]
    pub const fn code_str(&self) -> &'static str {
        self.code.as_str()
    }
}

impl fmt::Display for RegistryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}: {}", self.code.as_str(), self.path, self.detail)
    }
}

impl std::error::Error for RegistryError {}

/// Loaded, validated, canonically ordered glossary registry (`frob.glossary/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glossary {
    terms: Vec<Term>,
    by_id: BTreeMap<String, usize>,
    by_name: BTreeMap<String, Vec<usize>>,
}

impl Glossary {
    /// Look up records by `term` or any `aliases` entry (case-insensitive, backticks ignored).
    ///
    /// Returning more than one hit signals a multi-sense term whose caller must specify a sense.
    #[must_use]
    pub fn lookup(&self, query: &str) -> Vec<&Term> {
        let key = normalize_name(query);
        self.by_name
            .get(&key)
            .map(|idxs| idxs.iter().map(|&i| &self.terms[i]).collect())
            .unwrap_or_default()
    }

    /// Look up one record by its exact unique slug `id`.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Term> {
        self.by_id.get(id).map(|&i| &self.terms[i])
    }

    /// Iterate over all records in canonical order.
    pub fn iter(&self) -> std::slice::Iter<'_, Term> {
        self.terms.iter()
    }

    /// Number of term records loaded.
    #[must_use]
    pub fn len(&self) -> usize {
        self.terms.len()
    }

    /// True when the glossary contains zero term records.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// Canonical sort key (`NAB-01` step 2): `term` with backticks stripped, lower-cased,
/// compared by Unicode code point, breaking ties by lower-cased `sense`.
#[must_use]
pub fn sort_key(term: &str, sense: &str) -> (String, String) {
    (normalize_name(term), sense.trim().to_lowercase())
}

fn normalize_name(s: &str) -> String {
    s.trim().replace('`', "").to_lowercase()
}

fn is_valid_slug(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn parse_str_array(
    items: Option<Vec<Spanned<Value>>>,
    field: &str,
    path: &str,
) -> Result<Vec<String>, RegistryError> {
    let Some(items) = items else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(s) = item.value.as_str() else {
            return Err(RegistryError::schema(
                path,
                format!(
                    "{}:{}: `{field}` array elements must be strings",
                    item.line, item.column
                ),
            ));
        };
        if s.trim().is_empty() {
            return Err(RegistryError::schema(
                path,
                format!(
                    "{}:{}: `{field}` array elements must be non-empty",
                    item.line, item.column
                ),
            ));
        }
        out.push(s.to_owned());
    }
    Ok(out)
}

fn contains_latex(s: &str) -> bool {
    const MARKERS: &[&str] = &[
        "\\frac", "\\sum", "\\int", "\\alpha", "\\beta", "\\gamma", "\\mathbb", "\\mathbf",
        "\\mathrm", "\\left", "\\right", "\\cdot", "\\times", "\\leq", "\\geq",
    ];
    if MARKERS.iter().any(|m| s.contains(m)) {
        return true;
    }
    // Reject inline `$...$` LaTeX math spans.
    let mut dollars = s.match_indices('$').map(|(i, _)| i);
    matches!((dollars.next(), dollars.next()), (Some(_), Some(_)))
}

fn has_fact_or_target_label(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|tok| tok == "FACT" || tok == "TARGET")
}

/// Detect standalone numeric literals in prose (e.g. `8 m`, `0.05`, `10^6`, `1,000`),
/// while ignoring code/reference identifiers such as `§25.3`, `C-17`, `D0`, `M2`, or `f32`.
fn contains_unlabelled_number(meaning: &str) -> bool {
    if has_fact_or_target_label(meaning) {
        return false;
    }
    let chars: Vec<char> = meaning.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_ascii_digit() {
            let prev = if i > 0 { Some(chars[i - 1]) } else { None };
            let prev2 = if i > 1 { Some(chars[i - 2]) } else { None };
            let attached_to_ident = match prev {
                Some(c) if c.is_ascii_alphabetic() || c == '_' || c == '§' => true,
                Some('-') if prev2.is_some_and(|c| c.is_ascii_alphabetic()) => true,
                Some('.') if prev2.is_some_and(|c| c.is_ascii_digit()) => true,
                _ => false,
            };
            if !attached_to_ident {
                return true;
            }
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                i += 1;
            }
        } else {
            i += 1;
        }
    }
    false
}

/// Load and validate `registries/glossary.toml` from `path`.
pub fn load(path: &Path) -> Result<Glossary, RegistryError> {
    let display = path.display().to_string();
    let bytes = fs::read(path)
        .map_err(|e| RegistryError::new(GlossaryErrorCode::Io, &display, format!("read: {e}")))?;
    parse_bytes(&bytes, &display)
}

/// Parse and validate `frob.glossary/1` from UTF-8 TOML text.
pub fn parse_str(input: &str, file: &str) -> Result<Glossary, RegistryError> {
    parse_bytes(input.as_bytes(), file)
}

/// Parse and validate `frob.glossary/1` from raw bytes.
pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Glossary, RegistryError> {
    let root =
        toml::parse(bytes).map_err(|e: TomlError| RegistryError::schema(file, e.to_string()))?;
    let mut rf = Fields::new(root, "root");
    let schema = rf
        .require_str("schema")
        .map_err(|e| RegistryError::schema(file, e.to_string()))?;
    let term_items = rf
        .opt_array("term")
        .map_err(|e| RegistryError::schema(file, e.to_string()))?;
    rf.finish()
        .map_err(|e| RegistryError::schema(file, e.to_string()))?;

    if schema != GLOSSARY_SCHEMA {
        return Err(RegistryError::schema(
            file,
            format!("expected schema `{GLOSSARY_SCHEMA}`, got `{schema}`"),
        ));
    }

    let raw_terms = term_items.unwrap_or_default();
    let mut terms = Vec::with_capacity(raw_terms.len());
    let mut by_id: BTreeMap<String, usize> = BTreeMap::new();
    let mut term_indices: BTreeMap<String, Vec<usize>> = BTreeMap::new();

    for (idx, item) in raw_terms.into_iter().enumerate() {
        let Value::Table(tbl) = item.value else {
            return Err(RegistryError::schema(
                file,
                format!(
                    "{}:{}: `[[term]]` entry must be a table",
                    item.line, item.column
                ),
            ));
        };
        let label = format!("term[{idx}]");
        let mut f = Fields::new(tbl, label);
        let id = f
            .require_str("id")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;
        let term = f
            .require_str("term")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;
        let printed_term = f
            .opt_str("printed_term")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let sense = f
            .opt_str("sense")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let code = f
            .opt_bool("code")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?
            .unwrap_or(false);
        let kind_str = f
            .require_str("kind")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;
        let meaning = f
            .require_str("meaning")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;
        let defined_in_raw = f
            .opt_array("defined_in")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;
        let constructs_raw = f
            .opt_array("constructs")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;
        let aliases_raw = f
            .opt_array("aliases")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;
        let owner_crate = f
            .opt_str("owner_crate")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        let design_values = f
            .opt_bool("design_values")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?
            .unwrap_or(false);
        let structural = f
            .opt_bool("structural")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?
            .unwrap_or(false);
        let see = f
            .opt_str("see")
            .map_err(|e| RegistryError::schema(file, e.to_string()))?
            .unwrap_or_default();
        f.finish()
            .map_err(|e| RegistryError::schema(file, e.to_string()))?;

        let defined_in = parse_str_array(defined_in_raw, "defined_in", file)?;
        let constructs = parse_str_array(constructs_raw, "constructs", file)?;
        let aliases = parse_str_array(aliases_raw, "aliases", file)?;

        if !is_valid_slug(&id) {
            return Err(RegistryError::schema(
                file,
                format!("term[{idx}]: invalid slug id `{id}`"),
            ));
        }
        if term.trim().is_empty() {
            return Err(RegistryError::schema(
                file,
                format!("term `{id}`: `term` must be non-empty"),
            ));
        }
        let Some(kind) = TermKind::parse(&kind_str) else {
            return Err(RegistryError::schema(
                file,
                format!("term `{id}`: unknown kind `{kind_str}`"),
            ));
        };
        if meaning.trim().is_empty() {
            return Err(RegistryError::schema(
                file,
                format!("term `{id}`: `meaning` must be non-empty"),
            ));
        }
        if meaning.chars().count() > MAX_MEANING_CHARS {
            return Err(RegistryError::new(
                GlossaryErrorCode::MeaningTooLong,
                file,
                format!(
                    "term `{id}`: meaning length {} exceeds {MAX_MEANING_CHARS} characters",
                    meaning.chars().count()
                ),
            ));
        }
        if contains_latex(&meaning) {
            return Err(RegistryError::schema(
                file,
                format!("term `{id}`: meaning must use Unicode math, not LaTeX"),
            ));
        }
        if !structural && defined_in.is_empty() && constructs.is_empty() {
            return Err(RegistryError::new(
                GlossaryErrorCode::NoDefinition,
                file,
                format!(
                    "term `{id}`: `defined_in` and `constructs` are both empty and `structural` is false"
                ),
            ));
        }
        if !design_values && contains_unlabelled_number(&meaning) {
            return Err(RegistryError::new(
                GlossaryErrorCode::NumberUnlabelled,
                file,
                format!(
                    "term `{id}`: meaning quotes a number without `design_values = true` (or FACT/TARGET)"
                ),
            ));
        }
        if by_id.insert(id.clone(), idx).is_some() {
            return Err(RegistryError::new(
                GlossaryErrorCode::DuplicateId,
                file,
                format!("duplicate term id `{id}`"),
            ));
        }

        let norm = normalize_name(&term);
        term_indices.entry(norm).or_default().push(idx);
        terms.push(Term {
            id,
            term,
            printed_term,
            sense,
            code,
            kind,
            meaning,
            defined_in,
            constructs,
            aliases,
            owner_crate,
            design_values,
            structural,
            see,
        });
    }

    // Rule 1 & Rule 2: repeated term requires non-empty distinct sense; (term, sense) unique.
    for (norm_term, idxs) in &term_indices {
        if idxs.len() > 1 {
            let mut seen_senses = BTreeSet::new();
            for &i in idxs {
                let t = &terms[i];
                let ns = t.sense.trim().to_lowercase();
                if ns.is_empty() {
                    return Err(RegistryError::new(
                        GlossaryErrorCode::MissingSense,
                        file,
                        format!(
                            "term `{}` (`{}`) repeats without a non-empty `sense`",
                            t.term, t.id
                        ),
                    ));
                }
                if !seen_senses.insert(ns) {
                    return Err(RegistryError::new(
                        GlossaryErrorCode::DuplicateTermSense,
                        file,
                        format!(
                            "duplicate (term, sense) (`{norm_term}`, `{}`) on `{}`",
                            t.sense, t.id
                        ),
                    ));
                }
            }
        }
    }

    // Step 2: canonical alphabetical order (backticks ignored, case-folded, tie by sense).
    for pair in terms.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if sort_key(&a.term, &a.sense) > sort_key(&b.term, &b.sense) {
            return Err(RegistryError::new(
                GlossaryErrorCode::Unsorted,
                file,
                format!(
                    "glossary is out of order: `{}` (`{}`) appears before `{}` (`{}`)",
                    a.term, a.id, b.term, b.id
                ),
            ));
        }
    }

    // Step 3: non-empty `see` must resolve to an `id` in the file.
    for t in &terms {
        if !t.see.is_empty() && !by_id.contains_key(&t.see) {
            return Err(RegistryError::new(
                GlossaryErrorCode::SeeUnresolved,
                file,
                format!("term `{}` has unresolved `see = \"{}\"`", t.id, t.see),
            ));
        }
    }

    // Build deterministic lookup index over `term`, `aliases`, and optional `printed_term`.
    let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, t) in terms.iter().enumerate() {
        let mut keys = BTreeSet::new();
        keys.insert(normalize_name(&t.term));
        if !t.printed_term.trim().is_empty() {
            keys.insert(normalize_name(&t.printed_term));
        }
        for alias in &t.aliases {
            keys.insert(normalize_name(alias));
        }
        for k in keys {
            by_name.entry(k).or_default().push(idx);
        }
    }

    Ok(Glossary {
        terms,
        by_id,
        by_name,
    })
}
