#![deny(unsafe_code)]

//! Habitat invariant and proof-obligation ledger (`registries/invariants.toml`,
//! section `habitat`, schema `frob.invariants/1`, bead `N19c-27`).
//!
//! Determinism class D0, zero `unsafe`, prints nothing (rule L-7), strict TOML
//! parsing via `frob-core`.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::canon::{self, CanonError, Canonical, Value as CanonValue};
use frob_core::registry::toml::{self, Fields, Table, TomlError, Value};

/// Schema identifier of `registries/invariants.toml`.
pub const INVARIANTS_SCHEMA: &str = "frob.invariants/1";

/// Repository-relative path of the shared invariants ledger.
pub const INVARIANTS_PATH: &str = "registries/invariants.toml";

/// Environment variable overriding `registries/invariants.toml` for planted e2e checks.
pub const ENV_INVARIANTS_FILE: &str = "FROB_INVARIANTS_FILE";

/// Exact pinned Habitat invariant statements from `N19c-27` (§19.17).
pub const HABITAT_INVARIANT_STATEMENTS: [(&str, &str); 10] = [
    (
        "INV-HAB-01",
        "A `ScenePack` is immutable; any change produces a new `SceneId`",
    ),
    (
        "INV-HAB-02",
        "Physics, sensors and stills read only the collision field, the overlays and the maps. No code path carries visual-mesh data into a result",
    ),
    (
        "INV-HAB-03",
        "Per-world mutable scene state never affects another world, and never a later episode unless the task declares persistence for that world address",
    ),
    (
        "INV-HAB-04",
        "`unknown` is never changed to free or occupied without a recorded observation or a recorded, named assumption",
    ),
    (
        "INV-HAB-05",
        "No scene is dropped or resampled because of its feasibility tag; the counts in a manifest equal a recount",
    ),
    (
        "INV-HAB-06",
        "Every configuration in an inner cell of a clearance complex is free, and every free configuration lies in an outer cell",
    ),
    (
        "INV-HAB-07",
        "Film volume, cells plus reservoirs, is conserved to the stated residual",
    ),
    (
        "INV-HAB-08",
        "A retrofit evaluation leaves the policy identity unchanged",
    ),
    ("INV-HAB-09", "A scene group never straddles a split"),
    (
        "INV-HAB-10",
        "The same family, parameters, seed and compiler version give the same `SceneId` on every supported platform",
    ),
];

/// Exact pinned Habitat proof-obligation statements from `N19c-27` (§19.17).
pub const HABITAT_OBLIGATION_STATEMENTS: [(&str, &str); 7] = [
    (
        "PO-HAB-01",
        "The recorded brick bound holds: the device field differs from the source chart by at most the bound everywhere in the brick",
    ),
    (
        "PO-HAB-02",
        "Over a cell of a clearance complex, clearance varies from its centre value by at most e",
    ),
    (
        "PO-HAB-03",
        "A face-connected inner path is collision-free, and separation in the outer complex excludes every path",
    ),
    (
        "PO-HAB-04",
        "The film-thickness update is exact for a load constant over the step",
    ),
    (
        "PO-HAB-05",
        "The face-flux film update conserves total volume exactly in exact arithmetic",
    ),
    (
        "PO-HAB-06",
        "Each overlay primitive returns the exact distance outside its solid",
    ),
    (
        "PO-HAB-07",
        "An affine map that fixes four non-coplanar points is the identity, so four correspondences determine the registration",
    ),
];

/// Closed 7-element set of verification kinds (`N19c-27`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum VerificationKind {
    PropertyTest,
    Structural,
    Certificate,
    WrittenProof,
    Symbolic,
    IntervalEvaluation,
    Exhaustive,
}

impl VerificationKind {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "property-test" => Some(Self::PropertyTest),
            "structural" => Some(Self::Structural),
            "certificate" => Some(Self::Certificate),
            "written-proof" => Some(Self::WrittenProof),
            "symbolic" => Some(Self::Symbolic),
            "interval-evaluation" => Some(Self::IntervalEvaluation),
            "exhaustive" => Some(Self::Exhaustive),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PropertyTest => "property-test",
            Self::Structural => "structural",
            Self::Certificate => "certificate",
            Self::WrittenProof => "written-proof",
            Self::Symbolic => "symbolic",
            Self::IntervalEvaluation => "interval-evaluation",
            Self::Exhaustive => "exhaustive",
        }
    }

    /// True for formal/strong verification methods whose substitution by plain sampling
    /// constitutes a downgrade (`N19c-27` AC5).
    #[must_use]
    pub const fn is_strong_method(self) -> bool {
        matches!(
            self,
            Self::IntervalEvaluation | Self::Symbolic | Self::Certificate | Self::Exhaustive
        )
    }
}

impl fmt::Display for VerificationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Closed 2-element evidence class (`Certified` > `Tested`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EvidenceClass {
    Tested,
    Certified,
}

impl EvidenceClass {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "Tested" => Some(Self::Tested),
            "Certified" => Some(Self::Certified),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tested => "Tested",
            Self::Certified => "Certified",
        }
    }
}

impl fmt::Display for EvidenceClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Row binding status (`bound` or `pending`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowStatus {
    Bound,
    Pending,
}

impl RowStatus {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "bound" => Some(Self::Bound),
            "pending" => Some(Self::Pending),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Bound => "bound",
            Self::Pending => "pending",
        }
    }
}

impl fmt::Display for RowStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One row of section `habitat` in `registries/invariants.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvariantRow {
    pub id: String,
    pub statement: String,
    pub verification: Vec<VerificationKind>,
    pub class: EvidenceClass,
    pub test: Vec<String>,
    pub negative_control: Vec<String>,
    pub owner_bead: Vec<String>,
    pub first_milestone: String,
    pub status: RowStatus,
    pub artifact: Option<String>,
    pub card_status: Option<String>,
    pub observed_class: Option<EvidenceClass>,
    pub observed_verification: Option<Vec<VerificationKind>>,
}

impl InvariantRow {
    /// True when this row is a proof obligation (`PO-*`).
    #[must_use]
    pub fn is_proof_obligation(&self) -> bool {
        self.id.starts_with("PO-")
    }
}

/// Errors encountered while loading or parsing `registries/invariants.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InvariantsError {
    Io(String),
    Toml(String),
    Validation {
        row_id: Option<String>,
        field: Option<String>,
        message: String,
    },
}

impl InvariantsError {
    fn validation(row_id: Option<String>, field: Option<&str>, message: impl Into<String>) -> Self {
        Self::Validation {
            row_id,
            field: field.map(str::to_owned),
            message: message.into(),
        }
    }
}

impl fmt::Display for InvariantsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(msg) => write!(f, "invariants I/O error: {msg}"),
            Self::Toml(msg) => write!(f, "invariants TOML error: {msg}"),
            Self::Validation {
                row_id,
                field,
                message,
            } => match (row_id.as_deref(), field.as_deref()) {
                (Some(id), Some(fld)) => write!(f, "invariant `{id}` field `{fld}`: {message}"),
                (Some(id), None) => write!(f, "invariant `{id}`: {message}"),
                (None, Some(fld)) => write!(f, "invariants field `{fld}`: {message}"),
                (None, None) => write!(f, "invariants validation error: {message}"),
            },
        }
    }
}

impl std::error::Error for InvariantsError {}

impl From<TomlError> for InvariantsError {
    fn from(err: TomlError) -> Self {
        Self::Toml(err.to_string())
    }
}

/// Parsed invariants ledger (`registries/invariants.toml`, `frob.invariants/1`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvariantsRegistry {
    pub schema: String,
    pub habitat: Vec<InvariantRow>,
}

impl InvariantsRegistry {
    /// Parse `registries/invariants.toml` bytes. Other chapters' top-level sections
    /// (`spark`, `chronicle`, etc.) are accepted without interfering with `habitat`.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, InvariantsError> {
        let root = toml::parse(bytes)?;
        let mut fields = Fields::new(root, "invariants");

        let schema = fields.require_str("schema")?;
        if schema != INVARIANTS_SCHEMA {
            return Err(fields.fail(InvariantsError::validation(
                None,
                Some("schema"),
                format!("expected `{INVARIANTS_SCHEMA}`, got `{schema}`"),
            )));
        }

        let raw_habitat = fields.require_array("habitat")?;
        // Consume optional sibling chapter sections without failing `finish()`.
        let _ = fields.take("spark");
        let _ = fields.take("chronicle");
        fields.finish()?;

        let mut habitat = Vec::with_capacity(raw_habitat.len());
        let mut seen_ids = BTreeSet::new();
        for (idx, item) in raw_habitat.into_iter().enumerate() {
            let tbl = match item.value {
                Value::Table(t) => t,
                other => {
                    return Err(InvariantsError::validation(
                        None,
                        Some("habitat"),
                        format!(
                            "habitat[{idx}]:{}:{}: expected table, found {}",
                            item.line,
                            item.column,
                            other.type_name()
                        ),
                    ));
                }
            };
            let row = parse_habitat_row(tbl, idx)?;
            if !seen_ids.insert(row.id.clone()) {
                return Err(InvariantsError::validation(
                    Some(row.id.clone()),
                    Some("id"),
                    format!("duplicate identifier `{}`", row.id),
                ));
            }
            habitat.push(row);
        }

        Ok(Self { schema, habitat })
    }

    /// Load `registries/invariants.toml` from `repo_root`.
    pub fn load(repo_root: &Path) -> Result<Self, InvariantsError> {
        Self::from_path(&repo_root.join(INVARIANTS_PATH))
    }

    /// Load an invariants ledger from an explicit path.
    pub fn from_path(path: &Path) -> Result<Self, InvariantsError> {
        let bytes = fs::read(path).map_err(|e| {
            InvariantsError::Io(format!("failed to read `{}`: {e}", path.display()))
        })?;
        Self::from_bytes(&bytes)
    }

    /// Look up a Habitat row by identifier.
    #[must_use]
    pub fn habitat_row(&self, id: &str) -> Option<&InvariantRow> {
        self.habitat.iter().find(|r| r.id == id)
    }
}

/// Parse `"M0"`..`"M8"` into `0..=8`.
#[must_use]
pub fn parse_milestone_num(m: &str) -> Option<u8> {
    let b = m.as_bytes();
    if b.len() == 2 && b[0] == b'M' && (b'0'..=b'8').contains(&b[1]) {
        Some(b[1] - b'0')
    } else {
        None
    }
}

fn is_valid_habitat_id(id: &str) -> bool {
    let rest = id
        .strip_prefix("INV-HAB-")
        .or_else(|| id.strip_prefix("PO-HAB-"));
    let Some(num) = rest else {
        return false;
    };
    num.len() == 2 && num.bytes().all(|b| b.is_ascii_digit())
}

fn is_safe_rel_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('\\')
        && !path.contains("..")
        && !path.contains(':')
}

fn parse_verification_list(
    fields: &mut Fields,
    key: &str,
    row_id: &str,
    required: bool,
) -> Result<Option<Vec<VerificationKind>>, InvariantsError> {
    let Some(sp) = fields.take(key) else {
        if required {
            return Err(fields.fail(InvariantsError::validation(
                Some(row_id.to_owned()),
                Some(key),
                format!("missing required field `{key}`"),
            )));
        }
        return Ok(None);
    };
    let mut kinds = Vec::new();
    match sp.value {
        Value::Str(s) => {
            let Some(k) = VerificationKind::parse(&s) else {
                return Err(fields.fail(InvariantsError::validation(
                    Some(row_id.to_owned()),
                    Some(key),
                    format!("unknown verification kind `{s}`"),
                )));
            };
            kinds.push(k);
        }
        Value::Array(items) => {
            if items.is_empty() {
                return Err(fields.fail(InvariantsError::validation(
                    Some(row_id.to_owned()),
                    Some(key),
                    format!("`{key}` array must not be empty"),
                )));
            }
            for (i, item) in items.into_iter().enumerate() {
                match item.value {
                    Value::Str(s) => {
                        let Some(k) = VerificationKind::parse(&s) else {
                            return Err(fields.fail(InvariantsError::validation(
                                Some(row_id.to_owned()),
                                Some(key),
                                format!("`{key}[{i}]` unknown verification kind `{s}`"),
                            )));
                        };
                        kinds.push(k);
                    }
                    other => {
                        return Err(fields.fail(InvariantsError::validation(
                            Some(row_id.to_owned()),
                            Some(key),
                            format!("`{key}[{i}]` expected string, found {}", other.type_name()),
                        )));
                    }
                }
            }
        }
        other => {
            return Err(fields.fail(InvariantsError::validation(
                Some(row_id.to_owned()),
                Some(key),
                format!(
                    "`{key}` expected string or array of verification kinds, found {}",
                    other.type_name()
                ),
            )));
        }
    }
    Ok(Some(kinds))
}

fn parse_str_list(
    fields: &mut Fields,
    key: &str,
    row_id: &str,
    allow_empty: bool,
) -> Result<Vec<String>, InvariantsError> {
    let raw = match fields.require_array(key) {
        Ok(arr) => arr,
        Err(err) => {
            return Err(InvariantsError::validation(
                Some(row_id.to_owned()),
                Some(key),
                err.to_string(),
            ));
        }
    };
    if !allow_empty && raw.is_empty() {
        return Err(fields.fail(InvariantsError::validation(
            Some(row_id.to_owned()),
            Some(key),
            format!("`{key}` must contain at least one entry"),
        )));
    }
    let mut out = Vec::with_capacity(raw.len());
    for (i, item) in raw.into_iter().enumerate() {
        match item.value {
            Value::Str(s) if !s.trim().is_empty() => out.push(s),
            Value::Str(_) => {
                return Err(fields.fail(InvariantsError::validation(
                    Some(row_id.to_owned()),
                    Some(key),
                    format!("`{key}[{i}]` must be non-empty"),
                )));
            }
            other => {
                return Err(fields.fail(InvariantsError::validation(
                    Some(row_id.to_owned()),
                    Some(key),
                    format!("`{key}[{i}]` expected string, found {}", other.type_name()),
                )));
            }
        }
    }
    Ok(out)
}

fn require_non_empty_str(
    fields: &mut Fields,
    key: &str,
    row_id: &str,
) -> Result<String, InvariantsError> {
    let val = match fields.require_str(key) {
        Ok(s) => s,
        Err(err) => {
            return Err(InvariantsError::validation(
                Some(row_id.to_owned()),
                Some(key),
                err.to_string(),
            ));
        }
    };
    if val.trim().is_empty() {
        return Err(fields.fail(InvariantsError::validation(
            Some(row_id.to_owned()),
            Some(key),
            format!("`{key}` must be non-empty"),
        )));
    }
    Ok(val)
}

fn parse_habitat_row(tbl: Table, idx: usize) -> Result<InvariantRow, InvariantsError> {
    let ctx = format!("habitat[{idx}]");
    let mut f = Fields::new(tbl, &ctx);

    let id = require_non_empty_str(&mut f, "id", &ctx)?;
    if !is_valid_habitat_id(&id) {
        return Err(f.fail(InvariantsError::validation(
            Some(id.clone()),
            Some("id"),
            format!("expected `INV-HAB-NN` or `PO-HAB-NN`, got `{id}`"),
        )));
    }
    let statement = require_non_empty_str(&mut f, "statement", &id)?;
    let verification = parse_verification_list(&mut f, "verification", &id, true)?
        .expect("required verification list");

    let class_raw = require_non_empty_str(&mut f, "class", &id)?;
    let Some(class) = EvidenceClass::parse(&class_raw) else {
        return Err(f.fail(InvariantsError::validation(
            Some(id.clone()),
            Some("class"),
            format!("expected `Certified` or `Tested`, got `{class_raw}`"),
        )));
    };

    let test = parse_str_list(&mut f, "test", &id, true)?;
    // Allow parsing empty `negative_control` here so `audit_habitat` can explicitly
    // report the row-without-control audit violation rather than hiding it as a syntax error.
    let negative_control = parse_str_list(&mut f, "negative_control", &id, true)?;
    let owner_bead = parse_str_list(&mut f, "owner_bead", &id, false)?;

    let first_milestone = require_non_empty_str(&mut f, "first_milestone", &id)?;
    if parse_milestone_num(&first_milestone).is_none() {
        return Err(f.fail(InvariantsError::validation(
            Some(id.clone()),
            Some("first_milestone"),
            format!("expected milestone `M0`..`M8`, got `{first_milestone}`"),
        )));
    }

    let status_raw = require_non_empty_str(&mut f, "status", &id)?;
    let Some(status) = RowStatus::parse(&status_raw) else {
        return Err(f.fail(InvariantsError::validation(
            Some(id.clone()),
            Some("status"),
            format!("expected `bound` or `pending`, got `{status_raw}`"),
        )));
    };

    let artifact = f.opt_str("artifact")?;
    if let Some(ref art) = artifact
        && !art.starts_with("bundle:")
        && !is_safe_rel_path(art)
    {
        return Err(f.fail(InvariantsError::validation(
            Some(id.clone()),
            Some("artifact"),
            format!("artifact `{art}` must be a repo-relative path or `bundle:<id>`"),
        )));
    }

    let card_status = f.opt_str("card_status")?;
    let observed_class = match f.opt_str("observed_class")? {
        Some(raw) => match EvidenceClass::parse(&raw) {
            Some(c) => Some(c),
            None => {
                return Err(f.fail(InvariantsError::validation(
                    Some(id.clone()),
                    Some("observed_class"),
                    format!("expected `Certified` or `Tested`, got `{raw}`"),
                )));
            }
        },
        None => None,
    };
    let observed_verification =
        parse_verification_list(&mut f, "observed_verification", &id, false)?;
    f.finish()?;

    Ok(InvariantRow {
        id,
        statement,
        verification,
        class,
        test,
        negative_control,
        owner_bead,
        first_milestone,
        status,
        artifact,
        card_status,
        observed_class,
        observed_verification,
    })
}

/// Verify that `reg.habitat` contains the exact 17 identifiers (`INV-HAB-01..10`,
/// `PO-HAB-01..07`) with statements byte-equal to `N19c-27`'s tables.
pub fn verify_habitat_table_completeness(reg: &InvariantsRegistry) -> Result<(), Vec<String>> {
    let mut errors = Vec::new();
    let mut expected: Vec<(&str, &str)> = Vec::with_capacity(17);
    expected.extend_from_slice(&HABITAT_INVARIANT_STATEMENTS);
    expected.extend_from_slice(&HABITAT_OBLIGATION_STATEMENTS);

    let expected_ids: BTreeSet<&str> = expected.iter().map(|(id, _)| *id).collect();
    for row in &reg.habitat {
        if !expected_ids.contains(row.id.as_str()) {
            errors.push(format!("unexpected Habitat row `{}`", row.id));
        }
    }
    for (id, stmt) in expected {
        match reg.habitat_row(id) {
            None => errors.push(format!("missing required Habitat row `{id}`")),
            Some(row) => {
                if row.statement != stmt {
                    errors.push(format!(
                        "row `{id}` statement differs from N19c-27 table:\n  expected: {stmt}\n  actual:   {}",
                        row.statement
                    ));
                }
            }
        }
    }

    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors)
    }
}

/// Per-row audit verdict for `habitat_invariants_bound` (`N19c-27`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditRowVerdict {
    pub id: String,
    pub status: RowStatus,
    pub first_milestone: String,
    pub class: EvidenceClass,
    pub verification: Vec<VerificationKind>,
    pub tests_found: Vec<String>,
    pub tests_missing: Vec<String>,
    pub negative_controls: Vec<String>,
    pub artifact: Option<String>,
    pub artifact_ok: bool,
    pub pending: bool,
    pub pending_past_milestone: bool,
    pub downgrade: Option<String>,
    pub card_pending: bool,
    pub passed: bool,
    pub failure_reason: Option<String>,
}

/// Aggregate audit report for `registries/invariants.toml` section `habitat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HabitatAuditReport {
    pub schema: String,
    pub registry_path: String,
    pub registry_digest: String,
    pub milestone_exit: Option<String>,
    pub rows: Vec<AuditRowVerdict>,
    pub bound_count: usize,
    pub pending_count: usize,
    pub downgraded_count: usize,
    pub failed_count: usize,
    pub card_pending_count: usize,
    pub ok: bool,
}

impl HabitatAuditReport {
    /// Render canonical D0 JSON via `frob_core::canon`.
    pub fn to_canonical_json(&self) -> Result<String, CanonError> {
        let bytes = canon::to_canonical(self)?;
        Ok(bytes.as_str().to_owned())
    }
}

impl Canonical for HabitatAuditReport {
    fn write(&self, w: CanonValue<'_>) -> Result<(), CanonError> {
        w.object(|o| {
            o.object("counts", |co| {
                co.int53("bound", self.bound_count as i64)?;
                co.int53("card_pending", self.card_pending_count as i64)?;
                co.int53("downgraded", self.downgraded_count as i64)?;
                co.int53("failed", self.failed_count as i64)?;
                co.int53("pending", self.pending_count as i64)?;
                co.int53("total", self.rows.len() as i64)?;
                Ok(())
            })?;
            o.str(
                "milestone_exit",
                self.milestone_exit.as_deref().unwrap_or("none"),
            )?;
            o.bool("ok", self.ok)?;
            o.str("registry_digest", &self.registry_digest)?;
            o.str("registry_path", &self.registry_path)?;
            o.array("rows", |arr| {
                for r in &self.rows {
                    arr.push_object(|ro| {
                        ro.str("artifact", r.artifact.as_deref().unwrap_or("none"))?;
                        ro.bool("artifact_ok", r.artifact_ok)?;
                        ro.bool("card_pending", r.card_pending)?;
                        ro.str("class", r.class.as_str())?;
                        ro.str("downgrade", r.downgrade.as_deref().unwrap_or("none"))?;
                        ro.str(
                            "failure_reason",
                            r.failure_reason.as_deref().unwrap_or("none"),
                        )?;
                        ro.str("first_milestone", &r.first_milestone)?;
                        ro.str("id", &r.id)?;
                        ro.array("negative_controls", |na| {
                            for nc in &r.negative_controls {
                                na.push_str(nc);
                            }
                            Ok(())
                        })?;
                        ro.bool("passed", r.passed)?;
                        ro.bool("pending", r.pending)?;
                        ro.bool("pending_past_milestone", r.pending_past_milestone)?;
                        ro.str("status", r.status.as_str())?;
                        ro.array("tests_found", |ta| {
                            for t in &r.tests_found {
                                ta.push_str(t);
                            }
                            Ok(())
                        })?;
                        ro.array("tests_missing", |ta| {
                            for t in &r.tests_missing {
                                ta.push_str(t);
                            }
                            Ok(())
                        })?;
                        ro.array("verification", |va| {
                            for v in &r.verification {
                                va.push_str(v.as_str());
                            }
                            Ok(())
                        })?;
                        Ok(())
                    })?;
                }
                Ok(())
            })?;
            o.str("schema", &self.schema)?;
            Ok(())
        })
    }
}

/// Audit every Habitat row against `workspace_tests` and `repo_root`.
///
/// `milestone_exit`: when `Some(m)` (e.g. `Some(2)` at M2 exit), any `pending` row whose
/// `first_milestone <= m` fails the audit. When `None` (pre-M2), pending rows with
/// `first_milestone >= M2` pass as pending.
#[must_use]
pub fn audit_habitat(
    reg: &InvariantsRegistry,
    registry_path: &str,
    registry_digest: &str,
    workspace_tests: &BTreeSet<String>,
    repo_root: &Path,
    milestone_exit: Option<u8>,
) -> HabitatAuditReport {
    let mut rows = Vec::with_capacity(reg.habitat.len());
    let mut bound_count = 0usize;
    let mut pending_count = 0usize;
    let mut downgraded_count = 0usize;
    let mut failed_count = 0usize;
    let mut card_pending_count = 0usize;

    for row in &reg.habitat {
        let mut reasons: Vec<String> = Vec::new();
        let mut tests_found = Vec::new();
        let mut tests_missing = Vec::new();

        for sym in &row.test {
            let short = sym.rsplit("::").next().unwrap_or(sym);
            if workspace_tests.contains(sym) || workspace_tests.contains(short) {
                tests_found.push(sym.clone());
            } else {
                tests_missing.push(sym.clone());
            }
        }

        // AC3: every row MUST name at least one negative control.
        if row.negative_control.is_empty() {
            reasons.push(format!(
                "row `{}` has no negative_control entry (an invariant without a control fails)",
                row.id
            ));
        }

        // Theorem card status note (not a failure).
        let card_pending = row.card_status.as_deref() == Some("card-pending");
        if card_pending {
            card_pending_count += 1;
        }
        let is_not_decidable = row
            .card_status
            .as_deref()
            .is_some_and(|s| s.starts_with("not-decidable:"));

        // Downgrade check (AC5): weaker class or weaker verification method than required.
        let mut downgrade_notes = Vec::new();
        if let Some(obs_class) = row.observed_class
            && obs_class < row.class
            && !is_not_decidable
        {
            downgrade_notes.push(format!(
                "class downgraded: observed `{obs_class}` < required `{}`",
                row.class
            ));
        }
        if let Some(ref obs_ver) = row.observed_verification {
            for req_kind in &row.verification {
                if req_kind.is_strong_method() && !obs_ver.contains(req_kind) {
                    downgrade_notes.push(format!(
                        "verification downgraded: missing required `{req_kind}` (observed {obs_ver:?})"
                    ));
                }
            }
        }
        let downgrade = if downgrade_notes.is_empty() {
            None
        } else {
            downgraded_count += 1;
            Some(downgrade_notes.join("; "))
        };

        let mut pending = false;
        let mut pending_past_milestone = false;
        let mut artifact_ok = true;

        match row.status {
            RowStatus::Pending => {
                pending = true;
                pending_count += 1;
                if let (Some(exit_m), Some(row_m)) =
                    (milestone_exit, parse_milestone_num(&row.first_milestone))
                    && row_m <= exit_m
                {
                    pending_past_milestone = true;
                    reasons.push(format!(
                        "row `{}` is still `pending` at milestone M{exit_m} exit (first_milestone = {})",
                        row.id, row.first_milestone
                    ));
                }
            }
            RowStatus::Bound => {
                bound_count += 1;
                if row.test.is_empty() && row.artifact.is_none() {
                    reasons.push(format!(
                        "bound row `{}` names neither a test symbol nor an artifact",
                        row.id
                    ));
                }
                if !tests_missing.is_empty() {
                    reasons.push(format!(
                        "bound row `{}` references missing workspace test(s): {}",
                        row.id,
                        tests_missing.join(", ")
                    ));
                }
                if row.is_proof_obligation() {
                    match &row.artifact {
                        None => {
                            artifact_ok = false;
                            reasons.push(format!(
                                "bound proof obligation `{}` is missing required `artifact` path",
                                row.id
                            ));
                        }
                        Some(art) if art.starts_with("bundle:") => {
                            // Certificate bundle reference; non-empty id after `bundle:`.
                            let bid = art.trim_start_matches("bundle:").trim();
                            if bid.is_empty() {
                                artifact_ok = false;
                                reasons.push(format!(
                                    "bound proof obligation `{}` has empty bundle identity",
                                    row.id
                                ));
                            }
                        }
                        Some(art) => {
                            if !repo_root.join(art).is_file() {
                                artifact_ok = false;
                                reasons.push(format!(
                                    "bound proof obligation `{}` artifact `{art}` does not exist under repo root",
                                    row.id
                                ));
                            }
                        }
                    }
                }
            }
        }

        let passed = reasons.is_empty();
        if !passed {
            failed_count += 1;
        }
        let failure_reason = if reasons.is_empty() {
            None
        } else {
            Some(reasons.join("; "))
        };

        rows.push(AuditRowVerdict {
            id: row.id.clone(),
            status: row.status,
            first_milestone: row.first_milestone.clone(),
            class: row.class,
            verification: row.verification.clone(),
            tests_found,
            tests_missing,
            negative_controls: row.negative_control.clone(),
            artifact: row.artifact.clone(),
            artifact_ok,
            pending,
            pending_past_milestone,
            downgrade,
            card_pending,
            passed,
            failure_reason,
        });
    }

    HabitatAuditReport {
        schema: reg.schema.clone(),
        registry_path: registry_path.to_owned(),
        registry_digest: registry_digest.to_owned(),
        milestone_exit: milestone_exit.map(|m| format!("M{m}")),
        rows,
        bound_count,
        pending_count,
        downgraded_count,
        failed_count,
        card_pending_count,
        ok: failed_count == 0,
    }
}

/// Discover test function symbols across `crates/` without invoking nested `cargo` compiles.
/// Scans `*.rs` files for `#[test]` attributes followed by `fn <ident>`, skipping hidden/dot
/// directories (`.git`, `.rch-tmp`, ...), `target/`, and `std::env::temp_dir()` when it resolves
/// to a proper subdirectory of `crates/`.
#[must_use]
pub fn discover_workspace_test_symbols(repo_root: &Path) -> BTreeSet<String> {
    let temp_dir = std::env::temp_dir();
    discover_workspace_test_symbols_excluding(repo_root, Some(&temp_dir))
}

/// Like [`discover_workspace_test_symbols`], additionally skipping `extra_temp_dir` whenever
/// it resolves to a proper subdirectory of `<repo_root>/crates`.
#[must_use]
pub fn discover_workspace_test_symbols_excluding(
    repo_root: &Path,
    extra_temp_dir: Option<&Path>,
) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let crates_dir = repo_root.join("crates");
    if !crates_dir.is_dir() {
        return out;
    }
    let canon_crates = fs::canonicalize(&crates_dir).unwrap_or_else(|_| crates_dir.clone());
    let skip_subdir = extra_temp_dir.and_then(|td| {
        let canon_td = fs::canonicalize(td).unwrap_or_else(|_| td.to_path_buf());
        if canon_td.starts_with(&canon_crates) && canon_td != canon_crates {
            Some(canon_td)
        } else {
            None
        }
    });
    let mut files = Vec::new();
    collect_rs_files(&crates_dir, skip_subdir.as_deref(), &mut files);
    for path in files {
        let Ok(txt) = fs::read_to_string(&path) else {
            continue;
        };
        let mut saw_test_attr = false;
        for line in txt.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with("#[test]") || trimmed.contains("::test]") {
                saw_test_attr = true;
                continue;
            }
            if saw_test_attr {
                if trimmed.is_empty() || trimmed.starts_with("#[") || trimmed.starts_with("//") {
                    continue;
                }
                if let Some(name) = extract_fn_ident(trimmed) {
                    out.insert(name);
                }
                saw_test_attr = false;
            }
        }
    }
    out
}

fn collect_rs_files(dir: &Path, skip_subdir: Option<&Path>, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if path.is_dir() {
            if name.starts_with('.') || name == "target" {
                continue;
            }
            if let Some(skip) = skip_subdir
                && (path == skip || fs::canonicalize(&path).map(|c| c == skip).unwrap_or(false))
            {
                continue;
            }
            collect_rs_files(&path, skip_subdir, out);
        } else if path.is_file() && name.ends_with(".rs") {
            out.push(path);
        }
    }
}

fn extract_fn_ident(trimmed: &str) -> Option<String> {
    let rest = trimmed
        .strip_prefix("pub async fn ")
        .or_else(|| trimmed.strip_prefix("async fn "))
        .or_else(|| trimmed.strip_prefix("pub fn "))
        .or_else(|| trimmed.strip_prefix("fn "))?;
    let end = rest
        .bytes()
        .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
        .count();
    if end == 0 {
        None
    } else {
        Some(rest[..end].to_owned())
    }
}
