#![deny(unsafe_code)]

//! Origin labels (`synthetic` and `development-oracle`) carried through the claim product,
//! fixture kind-header reader, Step-7 gate-recorder hook `origin_labels_admissible`, and
//! workspace fixture/report lints (`N38b-07`, `INV-GAUNT-04`, `GATE-GAUNT-01`, `GATE-GAUNT-05`).
//!
//! Determinism class D0; zero `unsafe`; prints nothing to stdout/stderr (rule L-7).

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::evidence::{
    ClaimKind, ClaimProduct, ConditionFlag, DetClass, FlagSet, InputRef, RealityScope, Scope,
    TierMeet,
};
use frob_core::id::{Blake3, hash_blob};
use frob_core::json::{self, Json, Limits};

use crate::parity::ParityStatus;
use crate::reasons::HarnessReason;
use crate::register::record::{RecordHookContext, RecordHookRefusal};
use crate::register::{Claim, Status};
use crate::tiers::{GauntletReceipt, Measured, Outcome, read_and_verify_receipt};

/// Canonical name under which [`origin_labels_admissible`] is registered in
/// [`crate::register::record::CHECKS`].
pub const ORIGIN_HOOK_NAME: &str = "origin_labels_admissible";

/// Closed kind header required at the start of every fixture file (`N38b-07`, `INV-GAUNT-04`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixtureKind {
    /// Synthetic fixture constructed to have a known answer or test scenario.
    Synthetic,
    /// Pinned external or analytical oracle capture (requires pin, date, and capture script).
    Oracle {
        pin: String,
        date: String,
        capture: String,
    },
    /// Recorded real-world or published measurement fixture.
    Recorded,
}

impl FixtureKind {
    /// Canonical lowercase kind name.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Synthetic => "synthetic",
            Self::Oracle { .. } => "oracle",
            Self::Recorded => "recorded",
        }
    }
}

/// Parsed fixture header metadata (`N38b-07`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FixtureHeader {
    pub kind: FixtureKind,
    /// Preserves privacy mark when a fixture is derived from a private scene.
    pub private_scene: bool,
}

/// Loaded fixture file paired with its BLAKE3 content digest and leaf [`ClaimProduct`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedFixture {
    pub path: PathBuf,
    pub header: FixtureHeader,
    pub digest: Blake3,
    pub product: ClaimProduct,
    pub raw: Vec<u8>,
}

impl LoadedFixture {
    /// Whether this fixture carries `ConditionFlag::OriginSynthetic`.
    #[must_use]
    pub fn is_synthetic(&self) -> bool {
        self.product.is_synthetic()
    }

    /// Whether this fixture inherits a private-scene mark.
    #[must_use]
    pub const fn is_private(&self) -> bool {
        self.header.private_scene
    }

    /// Build a tier [`Outcome::Pass`] preserving `synthetic: true` whenever the loaded fixture
    /// carries `origin-synthetic`.
    #[must_use]
    pub fn pass_outcome(&self, measured: Measured, determinism: Option<DetClass>) -> Outcome {
        Outcome::Pass {
            measured: Some(measured),
            determinism,
            synthetic: self.is_synthetic(),
        }
    }

    /// Build a tier [`Outcome::Fail`] preserving `synthetic: true` whenever the loaded fixture
    /// carries `origin-synthetic`.
    #[must_use]
    pub fn fail_outcome(
        &self,
        first_diff: impl Into<String>,
        measured: Option<Measured>,
        determinism: Option<DetClass>,
    ) -> Outcome {
        Outcome::Fail {
            first_diff: first_diff.into(),
            measured,
            determinism,
            synthetic: self.is_synthetic(),
        }
    }
}

/// Structured error returned when a fixture cannot be loaded or lacks a valid kind header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FixtureError {
    Io {
        path: PathBuf,
        message: String,
    },
    MissingHeader {
        path: PathBuf,
    },
    InvalidOracleHeader {
        path: PathBuf,
        missing: Vec<&'static str>,
    },
    InvalidHeader {
        path: PathBuf,
        detail: String,
    },
}

impl fmt::Display for FixtureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, message } => {
                write!(f, "failed reading fixture `{}`: {message}", path.display())
            }
            Self::MissingHeader { path } => write!(
                f,
                "fixture `{}` lacks a required kind header (`synthetic`, `oracle`, or `recorded`)",
                path.display()
            ),
            Self::InvalidOracleHeader { path, missing } => write!(
                f,
                "oracle fixture `{}` is missing required header field(s): {}",
                path.display(),
                missing.join(", ")
            ),
            Self::InvalidHeader { path, detail } => {
                write!(
                    f,
                    "invalid fixture header in `{}`: {detail}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for FixtureError {}

/// Parse the required kind header (`synthetic`, `oracle`, or `recorded`) from fixture bytes.
///
/// Accepts comment-line headers (`# synthetic`, `# oracle`, `# recorded`, `# fixture: <kind>`),
/// Markdown HTML comment headers (`<!-- fixture: <kind> -->`, `<!-- <kind> -->`), JSON
/// `"fixture_kind"` or `"kind"` objects, TOML `kind = "<kind>"`, and `PIN.txt` (`kind: <kind>`).
pub fn parse_fixture_header(bytes: &[u8], path: &Path) -> Result<FixtureHeader, FixtureError> {
    let text = std::str::from_utf8(bytes).map_err(|_| FixtureError::MissingHeader {
        path: path.to_path_buf(),
    })?;
    let trimmed = text.trim_start_matches('\u{feff}').trim_start();
    if trimmed.is_empty() {
        return Err(FixtureError::MissingHeader {
            path: path.to_path_buf(),
        });
    }

    // 1. JSON fixture with a top-level kind header.
    if trimmed.starts_with('{') {
        return parse_json_fixture_header(bytes, path);
    }

    // 2. Text / TOML / Markdown / PIN.txt header scan over the leading header block.
    let private_scene = detect_private_mark(trimmed);
    let mut detected_kind: Option<&'static str> = None;

    for raw_line in trimmed.lines().take(24) {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(k) = parse_header_kind_line(line) {
            detected_kind = Some(k);
            break;
        }
        // Stop scanning once we enter a TOML subtable after failing to see a header.
        if line.starts_with('[') {
            break;
        }
    }

    let Some(kind_str) = detected_kind else {
        return Err(FixtureError::MissingHeader {
            path: path.to_path_buf(),
        });
    };

    let kind = match kind_str {
        "synthetic" => FixtureKind::Synthetic,
        "recorded" => FixtureKind::Recorded,
        "oracle" => parse_oracle_metadata(trimmed, path)?,
        other => {
            return Err(FixtureError::InvalidHeader {
                path: path.to_path_buf(),
                detail: format!("unknown fixture kind `{other}`"),
            });
        }
    };

    Ok(FixtureHeader {
        kind,
        private_scene,
    })
}

fn parse_json_fixture_header(bytes: &[u8], path: &Path) -> Result<FixtureHeader, FixtureError> {
    let admitted =
        json::admit(bytes, &Limits::default()).map_err(|_| FixtureError::MissingHeader {
            path: path.to_path_buf(),
        })?;
    let root = admitted.value();
    let kind_str = if let Some(k) = root.get("fixture_kind") {
        k.as_str().ok_or_else(|| FixtureError::InvalidHeader {
            path: path.to_path_buf(),
            detail: "JSON fixture_kind must be a string".to_owned(),
        })?
    } else if root.get("synthetic").and_then(|v| v.as_bool()) == Some(true) {
        "synthetic"
    } else if let Some(k) = root
        .get("kind")
        .and_then(|v| v.as_str())
        .filter(|k| matches!(*k, "synthetic" | "oracle" | "recorded"))
    {
        // Mission and character fixtures use the TOML spelling. A domain
        // discriminator such as "envelope" is still a missing header.
        k
    } else {
        return Err(FixtureError::MissingHeader {
            path: path.to_path_buf(),
        });
    };
    let private_scene = root
        .get("private")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
        || root
            .get("private_scene")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
    let kind = match kind_str {
        "synthetic" => FixtureKind::Synthetic,
        "recorded" => FixtureKind::Recorded,
        "oracle" => {
            let pin = json_first_str(root, &["pin", "commit", "version"]);
            let date = json_first_str(root, &["date", "captured", "captured_on"]);
            let capture = json_first_str(root, &["capture", "capture_script", "script", "command"]);
            let mut missing = Vec::new();
            if pin.is_none() {
                missing.push("pin");
            }
            if date.is_none() {
                missing.push("date");
            }
            if capture.is_none() {
                missing.push("capture");
            }
            if !missing.is_empty() {
                return Err(FixtureError::InvalidOracleHeader {
                    path: path.to_path_buf(),
                    missing,
                });
            }
            FixtureKind::Oracle {
                pin: pin.unwrap_or_default(),
                date: date.unwrap_or_default(),
                capture: capture.unwrap_or_default(),
            }
        }
        other => {
            return Err(FixtureError::InvalidHeader {
                path: path.to_path_buf(),
                detail: format!("unknown JSON fixture_kind `{other}`"),
            });
        }
    };
    Ok(FixtureHeader {
        kind,
        private_scene,
    })
}

fn json_first_str(root: &Json<'_>, keys: &[&str]) -> Option<String> {
    for &k in keys {
        if let Some(v) = root.get(k) {
            if let Some(s) = v.as_str() {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.to_owned());
                }
            } else if let Some(s) = v.get("path").and_then(|p| p.as_str()) {
                let t = s.trim();
                if !t.is_empty() {
                    return Some(t.to_owned());
                }
            }
        }
    }
    None
}

fn parse_header_kind_line(line: &str) -> Option<&'static str> {
    // Markdown HTML comment: `<!-- fixture: synthetic -->` or `<!-- synthetic -->`.
    if let Some(inner) = line
        .strip_prefix("<!--")
        .and_then(|s| s.strip_suffix("-->"))
    {
        return parse_kind_directive(inner.trim());
    }

    // Line comments: `# synthetic`, `# fixture: synthetic`, `// synthetic`, `// fixture: synthetic`.
    if let Some(rest) = line
        .strip_prefix('#')
        .or_else(|| line.strip_prefix("//"))
        .map(str::trim)
        && let Some(k) = parse_kind_directive(rest)
    {
        return Some(k);
    }

    // PIN.txt `oracle: <id>` header line (e.g. `tests/fixtures/oracle/fsim/PIN.txt`).
    if let Some(rest) = line.strip_prefix("oracle:")
        && !rest.trim().is_empty()
    {
        return Some("oracle");
    }

    // TOML / PIN.txt key-value: `kind = "oracle"` or `kind: oracle`.
    if let Some(rest) = line.strip_prefix("kind") {
        let rest = rest.trim_start();
        if let Some(val) = rest
            .strip_prefix('=')
            .or_else(|| rest.strip_prefix(':'))
            .map(str::trim)
        {
            let unquoted = val.trim_matches('"').trim_matches('\'').trim();
            return match_kind_token(unquoted);
        }
    }

    None
}

fn parse_kind_directive(raw: &str) -> Option<&'static str> {
    let stripped = raw
        .strip_prefix("fixture:")
        .or_else(|| raw.strip_prefix("fixture_kind:"))
        .or_else(|| raw.strip_prefix("kind:"))
        .or_else(|| raw.strip_prefix("fixture ="))
        .or_else(|| raw.strip_prefix("kind ="))
        .map(str::trim)
        .unwrap_or(raw);
    let token = stripped
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | ';' | ',' | '(' | ')'))
        .next()
        .unwrap_or("")
        .trim_matches('"')
        .trim_matches('\'');
    match_kind_token(token)
}

fn match_kind_token(tok: &str) -> Option<&'static str> {
    match tok.to_ascii_lowercase().as_str() {
        "synthetic" => Some("synthetic"),
        "oracle" => Some("oracle"),
        "recorded" => Some("recorded"),
        _ => None,
    }
}

fn detect_private_mark(text: &str) -> bool {
    for raw_line in text.lines().take(24) {
        let line = raw_line.trim();
        let low = line.to_ascii_lowercase();
        if low == "# private"
            || low.starts_with("# private:")
            || low.starts_with("# private ")
            || low == "<!-- private -->"
            || low.starts_with("private = true")
            || low.starts_with("private_scene = true")
            || low.starts_with("privacy = \"private\"")
        {
            return true;
        }
    }
    false
}

fn parse_oracle_metadata(text: &str, path: &Path) -> Result<FixtureKind, FixtureError> {
    let mut pin: Option<String> = None;
    let mut date: Option<String> = None;
    let mut capture: Option<String> = None;
    let is_pin_file = path.file_name().and_then(|n| n.to_str()) == Some("PIN.txt");

    for raw_line in text.lines().take(40) {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let body = line
            .strip_prefix('#')
            .or_else(|| line.strip_prefix("//"))
            .map(str::trim)
            .unwrap_or(line);
        if let Some((k, v)) = split_kv(body) {
            let val = extract_value(v);
            if val.is_empty() {
                continue;
            }
            match k {
                "pin" | "commit" | "version" => {
                    pin.get_or_insert(val);
                }
                "date" | "captured" | "captured_on" => {
                    date.get_or_insert(val);
                }
                "capture" | "capture_script" | "script" | "command" | "producer" => {
                    capture.get_or_insert(val);
                }
                _ => {}
            }
        }
        // Also support single-line `# oracle pin=... date=... capture=...` headers.
        if body.starts_with("oracle") {
            for tok in body.split_whitespace().skip(1) {
                if let Some((k, v)) = tok.split_once('=') {
                    let val = extract_value(v);
                    if val.is_empty() {
                        continue;
                    }
                    match k {
                        "pin" | "commit" => {
                            pin.get_or_insert(val);
                        }
                        "date" | "captured" => {
                            date.get_or_insert(val);
                        }
                        "capture" | "script" | "producer" => {
                            capture.get_or_insert(val);
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    // `PIN.txt` directory-pin files (e.g. `design_golden/PIN.txt`) identify their pin via
    // `commit` and `producer` without requiring a wall-clock capture date.
    if is_pin_file && date.is_none() && pin.is_some() && capture.is_some() {
        date = Some("pinned-commit".to_owned());
    }

    let mut missing = Vec::new();
    if pin.is_none() {
        missing.push("pin");
    }
    if date.is_none() {
        missing.push("date");
    }
    if capture.is_none() {
        missing.push("capture");
    }
    if !missing.is_empty() {
        return Err(FixtureError::InvalidOracleHeader {
            path: path.to_path_buf(),
            missing,
        });
    }

    Ok(FixtureKind::Oracle {
        pin: pin.unwrap_or_default(),
        date: date.unwrap_or_default(),
        capture: capture.unwrap_or_default(),
    })
}

fn split_kv(line: &str) -> Option<(&str, &str)> {
    let (k, v) = line.split_once('=').or_else(|| line.split_once(':'))?;
    let key = k.trim();
    if key.is_empty() || key.contains(char::is_whitespace) {
        return None;
    }
    Some((key, v.trim()))
}

fn extract_value(raw: &str) -> String {
    let t = raw.trim();
    // Handle inline TOML table `{ path = "...", sha256 = "..." }`.
    if let Some(inner) = t.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
        for part in inner.split(',') {
            if let Some((k, v)) = part.split_once('=')
                && k.trim() == "path"
            {
                return v.trim().trim_matches('"').trim_matches('\'').to_owned();
            }
        }
    }
    t.trim_matches('"').trim_matches('\'').trim().to_owned()
}

/// Load a fixture from in-memory bytes and construct its leaf [`ClaimProduct`].
///
/// Loading a `synthetic` fixture sets [`ConditionFlag::OriginSynthetic`]; a fixture without a
/// valid kind header does not load.
pub fn load_fixture_from_bytes(
    path: &Path,
    bytes: Vec<u8>,
    claim_kind: ClaimKind,
) -> Result<LoadedFixture, FixtureError> {
    let header = parse_fixture_header(&bytes, path)?;
    let digest = hash_blob(&bytes);
    let field_path = format!("/fixture/{}", path.display());
    let input = InputRef::new(digest, field_path);
    let product = match header.kind {
        FixtureKind::Synthetic => ClaimProduct::synthetic_leaf(
            claim_kind,
            input,
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            FlagSet::new(),
        ),
        FixtureKind::Oracle { .. } => ClaimProduct::estimated(
            ClaimKind::Parity,
            input,
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        ),
        FixtureKind::Recorded => ClaimProduct::estimated(
            claim_kind,
            input,
            Scope::default(),
            TierMeet::Referee,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        ),
    };
    Ok(LoadedFixture {
        path: path.to_path_buf(),
        header,
        digest,
        product,
        raw: bytes,
    })
}

/// Load a fixture file from disk with default [`ClaimKind::KnownAnswer`].
pub fn load_fixture(path: &Path) -> Result<LoadedFixture, FixtureError> {
    load_fixture_with_claim(path, ClaimKind::KnownAnswer)
}

/// Load a fixture file from disk with an explicit [`ClaimKind`].
pub fn load_fixture_with_claim(
    path: &Path,
    claim_kind: ClaimKind,
) -> Result<LoadedFixture, FixtureError> {
    let bytes = fs::read(path).map_err(|e| FixtureError::Io {
        path: path.to_path_buf(),
        message: e.to_string(),
    })?;
    load_fixture_from_bytes(path, bytes, claim_kind)
}

/// Construct a leaf [`ClaimProduct`] for a stand-in device or stand-in reality simulator
/// (`N38b-07`, `INV-GAUNT-04`). Always carries [`ConditionFlag::OriginSynthetic`].
#[must_use]
pub fn stand_in_leaf(name: &str, claim_kind: ClaimKind, payload: &[u8]) -> ClaimProduct {
    let digest = hash_blob(payload);
    ClaimProduct::stand_in_leaf(
        claim_kind,
        InputRef::new(digest, format!("/stand-in/{name}")),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    )
}

/// Construct a leaf [`ClaimProduct`] returned by the development-oracle adapter
/// (`N38b-07`, `INV-GAUNT-04`). Always carries [`ConditionFlag::OriginDevelopmentOracle`].
#[must_use]
pub fn development_oracle_leaf(
    oracle_id: &str,
    pin: &str,
    claim_kind: ClaimKind,
    payload: &[u8],
) -> ClaimProduct {
    let digest = hash_blob(payload);
    ClaimProduct::development_oracle_leaf(
        claim_kind,
        InputRef::new(digest, format!("/development-oracle/{oracle_id}@{pin}")),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    )
}

// ============================================================================
// Step-7 gate-recorder hook (`origin_labels_admissible`)
// ============================================================================

/// Recompute the origin [`FlagSet`] implied by a [`GauntletReceipt`]'s entries.
#[must_use]
pub fn recompute_receipt_origin_flags(receipt: &GauntletReceipt) -> FlagSet {
    let mut flags = FlagSet::new();
    for entry in &receipt.entries {
        if entry.synthetic {
            flags.insert(ConditionFlag::OriginSynthetic);
        }
        if let Some(parity) = entry.measured.as_ref().and_then(|m| m.parity.as_ref()) {
            match parity.status() {
                ParityStatus::Synthetic => flags.insert(ConditionFlag::OriginSynthetic),
                ParityStatus::DevelopmentOracle => {
                    flags.insert(ConditionFlag::OriginDevelopmentOracle);
                }
                ParityStatus::Oracle | ParityStatus::PublishedAnchor => {}
            }
        }
    }
    flags
}

/// Extract the presented `"origin"` array from canonical receipt JSON bytes.
///
/// Returns `None` if the JSON omits `"origin"`, or `Some(labels)` with the presented strings.
#[must_use]
pub fn extract_presented_origin_labels(raw_bytes: &[u8]) -> Option<Vec<String>> {
    let admitted = json::admit(raw_bytes, &Limits::default()).ok()?;
    let arr = admitted.value().get("origin")?.as_array()?;
    let mut labels = Vec::with_capacity(arr.len());
    for item in arr {
        labels.push(item.as_str()?.to_owned());
    }
    Some(labels)
}

fn flag_set_from_origin_strings<'a>(labels: impl IntoIterator<Item = &'a str>) -> FlagSet {
    let mut flags = FlagSet::new();
    for lbl in labels {
        match lbl {
            "synthetic" => flags.insert(ConditionFlag::OriginSynthetic),
            "development-oracle" => flags.insert(ConditionFlag::OriginDevelopmentOracle),
            _ => {}
        }
    }
    flags
}

fn check_presented_against_recomputed(
    subject: &str,
    recomputed: &FlagSet,
    presented: &[String],
) -> Result<(), RecordHookRefusal> {
    let required = recomputed.origin_labels();
    let missing: Vec<&str> = required
        .iter()
        .copied()
        .filter(|req| !presented.iter().any(|p| p == req))
        .collect();
    if !missing.is_empty() {
        return Err(RecordHookRefusal::new(
            HarnessReason::OriginLabelMismatch,
            format!(
                "{subject}: recomputed claim product carries origin {:?}, but presented evidence block omits {:?}",
                required, missing
            ),
            "Cite the receipt as it was produced, with its origin labels; Re-run on the real tier",
        ));
    }
    Ok(())
}

/// Inspect a JSON evidence artifact cited in `resolved_evidence`: recomputes the combined
/// [`ClaimProduct`] from its `"inputs"` array (loading fixtures/receipts/origin leaves) and
/// compares against its presented `"evidence.origin"` / `"origin"` block.
fn inspect_evidence_json(
    repo_root: &Path,
    receipts_dir: &Path,
    subject: &str,
    raw_bytes: &[u8],
) -> Result<FlagSet, RecordHookRefusal> {
    let Ok(admitted) = json::admit(raw_bytes, &Limits::default()) else {
        return Ok(FlagSet::new());
    };
    let doc = admitted.value();

    // Extract presented origin labels from `evidence.origin` (envelope form) or top-level `origin`.
    let presented_arr = doc
        .get("evidence")
        .and_then(|e| e.get("origin"))
        .or_else(|| doc.get("origin"))
        .and_then(|v| v.as_array());
    let presented: Vec<String> = presented_arr
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str())
                .map(ToOwned::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut leaf_products: Vec<ClaimProduct> = Vec::new();
    if let Some(inputs) = doc.get("inputs").and_then(|v| v.as_array()) {
        for (idx, item) in inputs.iter().enumerate() {
            let input_id = format!("{subject}/inputs[{idx}]");
            if let Some(fix_rel) = item.get("fixture").and_then(|v| v.as_str()) {
                let loaded = load_fixture(&repo_root.join(fix_rel)).map_err(|e| {
                    RecordHookRefusal::new(
                        HarnessReason::OriginLabelMismatch,
                        format!("{input_id}: failed loading input fixture `{fix_rel}`: {e}"),
                        "Ensure every cited fixture exists and carries its kind header",
                    )
                })?;
                leaf_products.push(loaded.product);
            } else if let Some(rec_hex) = item.get("receipt").and_then(|v| v.as_str()) {
                let rec_flags = inspect_receipt_by_hash(repo_root, receipts_dir, rec_hex)?;
                let leaf = ClaimProduct::estimated(
                    ClaimKind::KnownAnswer,
                    InputRef::new(hash_blob(rec_hex.as_bytes()), format!("/receipt/{rec_hex}")),
                    Scope::default(),
                    TierMeet::Static,
                    DetClass::D0Exact,
                    RealityScope::NoClaim,
                    rec_flags,
                );
                leaf_products.push(leaf);
            } else if let Some(kind_str) = item.get("kind").and_then(|v| v.as_str()) {
                match kind_str {
                    "synthetic" | "stand-in" => {
                        leaf_products.push(stand_in_leaf(
                            &input_id,
                            ClaimKind::KnownAnswer,
                            input_id.as_bytes(),
                        ));
                    }
                    "development-oracle" => {
                        leaf_products.push(development_oracle_leaf(
                            "development-oracle",
                            "pinned",
                            ClaimKind::KnownAnswer,
                            input_id.as_bytes(),
                        ));
                    }
                    _ => {
                        leaf_products.push(ClaimProduct::estimated(
                            ClaimKind::KnownAnswer,
                            InputRef::new(hash_blob(input_id.as_bytes()), input_id),
                            Scope::default(),
                            TierMeet::Referee,
                            DetClass::D0Exact,
                            RealityScope::NoClaim,
                            FlagSet::new(),
                        ));
                    }
                }
            } else if let Some(orig_arr) = item.get("origin").and_then(|v| v.as_array()) {
                let flags =
                    flag_set_from_origin_strings(orig_arr.iter().filter_map(|v| v.as_str()));
                leaf_products.push(ClaimProduct::estimated(
                    ClaimKind::KnownAnswer,
                    InputRef::new(hash_blob(input_id.as_bytes()), input_id),
                    Scope::default(),
                    TierMeet::Static,
                    DetClass::D0Exact,
                    RealityScope::NoClaim,
                    flags,
                ));
            }
        }
    }

    let mut recomputed = FlagSet::new();
    if !leaf_products.is_empty() {
        let combined =
            ClaimProduct::combine(ClaimKind::KnownAnswer, &leaf_products).map_err(|e| {
                RecordHookRefusal::new(
                    HarnessReason::OriginLabelMismatch,
                    format!("{subject}: failed recomputing claim product from inputs: {e}"),
                    "Cite the receipt as it was produced, with its origin labels",
                )
            })?;
        recomputed = combined.conditions().clone();
    }

    check_presented_against_recomputed(subject, &recomputed, &presented)?;

    let presented_flags = flag_set_from_origin_strings(presented.iter().map(String::as_str));
    Ok(recomputed.union(&presented_flags))
}

fn inspect_receipt_by_hash(
    repo_root: &Path,
    receipts_dir: &Path,
    raw_ref: &str,
) -> Result<FlagSet, RecordHookRefusal> {
    let hex = raw_ref.trim().strip_prefix("b3:").unwrap_or(raw_ref.trim());
    if Blake3::from_hex(hex).is_err() {
        return Ok(FlagSet::new());
    }
    let name = format!("{hex}.json");
    let primary = receipts_dir.join(&name);
    let committed = repo_root.join("receipts/gates").join(&name);
    let path = if primary.is_file() {
        primary
    } else if committed.is_file() {
        committed
    } else {
        return Ok(FlagSet::new());
    };
    let raw_bytes = fs::read(&path).map_err(|e| {
        RecordHookRefusal::new(
            HarnessReason::OriginLabelMismatch,
            format!("failed reading cited receipt `{}`: {e}", path.display()),
            "Cite a valid receipt as produced",
        )
    })?;
    let Ok((receipt, _)) = read_and_verify_receipt(&path) else {
        return Ok(FlagSet::new());
    };
    let recomputed = recompute_receipt_origin_flags(&receipt);
    let presented = extract_presented_origin_labels(&raw_bytes).unwrap_or_default();
    check_presented_against_recomputed(&format!("cited receipt {hex}"), &recomputed, &presented)?;
    let presented_flags = flag_set_from_origin_strings(presented.iter().map(String::as_str));
    Ok(recomputed.union(&presented_flags))
}

/// Step-7 gate-recorder hook enforcing `INV-GAUNT-04` (`N38b-07`).
///
/// Recomputes the claim product origin flags of each cited receipt and resolved evidence item
/// from its entries/inputs and checks two rules:
/// 1. **No stripped labels (`origin-label-mismatch`, recorder form of `FROB-REF-819`):** if the
///    recomputed product carries `origin-synthetic` or `origin-development-oracle` and the
///    presented evidence block omits that label, refuse (exit 3, nothing written).
/// 2. **Origin admissibility (`origin-not-admissible`):** when the gate status is not `no-claim`,
///    `origin-development-oracle` supports no gate at all, and `origin-synthetic` cannot support
///    a gate whose claim kind is `reality`. Known-answer (and other non-reality) gates may cite
///    properly labeled synthetic evidence.
pub fn origin_labels_admissible(ctx: &RecordHookContext<'_>) -> Result<(), RecordHookRefusal> {
    let mut combined_flags = FlagSet::new();

    // 1. Check every receipt attached to this recording.
    for loaded in ctx.receipts {
        let recomputed = recompute_receipt_origin_flags(&loaded.receipt);
        let presented = extract_presented_origin_labels(&loaded.raw_bytes).unwrap_or_default();
        check_presented_against_recomputed(
            &format!("{} receipt {}", ctx.gate_id, loaded.hash),
            &recomputed,
            &presented,
        )?;
        combined_flags = combined_flags.union(&recomputed);
        let presented_flags = flag_set_from_origin_strings(presented.iter().map(String::as_str));
        combined_flags = combined_flags.union(&presented_flags);
    }

    // 2. Check every item cited in `resolved_evidence` (separately cited receipts, JSON evidence
    //    envelopes with `inputs`, or directly cited fixture paths).
    for item in ctx.resolved_evidence {
        let trimmed = item.trim();
        if trimmed.is_empty() {
            continue;
        }
        let hex = trimmed.strip_prefix("b3:").unwrap_or(trimmed);
        if Blake3::from_hex(hex).is_ok() {
            if !ctx.receipts.iter().any(|r| r.hash == hex) {
                let cited = inspect_receipt_by_hash(ctx.repo_root, ctx.receipts_dir, hex)?;
                combined_flags = combined_flags.union(&cited);
            }
            continue;
        }
        let candidate_path = ctx.repo_root.join(trimmed);
        if candidate_path.is_file() {
            let Ok(raw_bytes) = fs::read(&candidate_path) else {
                continue;
            };
            if candidate_path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("json"))
            {
                let ev_flags = inspect_evidence_json(
                    ctx.repo_root,
                    ctx.receipts_dir,
                    &format!("{} evidence `{trimmed}`", ctx.gate_id),
                    &raw_bytes,
                )?;
                combined_flags = combined_flags.union(&ev_flags);
            } else if let Ok(loaded) =
                load_fixture_from_bytes(&candidate_path, raw_bytes, ClaimKind::KnownAnswer)
            {
                combined_flags = combined_flags.union(loaded.product.conditions());
            }
        }
    }

    // 3. Enforce gate-level admissibility rules (NoClaim supplies no positive evidence).
    if ctx.part.status != Status::NoClaim {
        if combined_flags.is_development_oracle() {
            return Err(RecordHookRefusal::new(
                HarnessReason::OriginNotAdmissible,
                format!(
                    "{}: development-oracle evidence supports no gate (funds or kills a work package only)",
                    ctx.gate_id
                ),
                "Re-run on the CPU referee; Record a claim other than `reality`",
            ));
        }
        if combined_flags.is_synthetic() && ctx.gate.claim == Some(Claim::Reality) {
            return Err(RecordHookRefusal::new(
                HarnessReason::OriginNotAdmissible,
                format!(
                    "{}: claim=reality gate cannot be established by synthetic evidence",
                    ctx.gate_id
                ),
                "Re-run on the CPU referee; Record a claim other than `reality`",
            ));
        }
    }

    Ok(())
}

// ============================================================================
// Repository lints (`N38b-07`)
// ============================================================================

/// One violation reported by the `N38b-07` repository lints.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LintViolation {
    pub path: String,
    pub detail: String,
}

impl fmt::Display for LintViolation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.path, self.detail)
    }
}

/// Strict Gauntlet and verification fixture subtrees where every file must carry a kind header
/// (`synthetic`, `oracle` with pin/date/capture, or `recorded`) inline, via sibling `.sidecar.toml`,
/// or via a valid directory `PIN.txt`.
const STRICT_FIXTURE_SUBTREES: &[&str] = &[
    "fixtures/gauntlet",
    "fixtures/numerics",
    "fixtures/pilots",
    "fixtures/refusals",
    "fixtures/wm/nexar_12_scenarios",
    "crates/frob-conformance/fixtures",
    "tests/fixtures/oracle",
    "viewer/tests/fixtures",
];

/// Audit every fixture under the workspace's strict `fixtures/` and `corpora/` trees (`N38b-07`).
#[must_use]
pub fn lint_fixture_headers(root: &Path) -> Vec<LintViolation> {
    let mut violations = Vec::new();
    let mut checked: BTreeSet<PathBuf> = BTreeSet::new();

    // 1. Any file placed directly under `fixtures/` (catches top-level planted headerless fixtures).
    let top_fixtures = root.join("fixtures");
    if top_fixtures.is_dir()
        && let Ok(entries) = fs::read_dir(&top_fixtures)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                check_fixture_file(root, &p, &mut checked, &mut violations);
            }
        }
    }

    // 2. All files in strict fixture subtrees.
    for rel in STRICT_FIXTURE_SUBTREES {
        let dir = root.join(rel);
        if dir.is_dir() {
            walk_strict_dir(root, &dir, &mut checked, &mut violations);
        }
    }

    // 3. Pilot tool fixture directories (`tools/pilots/*/fixtures`).
    let tools_pilots = root.join("tools/pilots");
    if tools_pilots.is_dir()
        && let Ok(entries) = fs::read_dir(&tools_pilots)
    {
        for entry in entries.flatten() {
            let fix_dir = entry.path().join("fixtures");
            if fix_dir.is_dir() {
                walk_strict_dir(root, &fix_dir, &mut checked, &mut violations);
            }
        }
    }

    // 4. Conformance test fixtures (excluding hash-frozen `gate07/` and raw plan-extract TSVs
    //    `ev/`, `glossary/`, `sources/`).
    let conf_test_fixtures = root.join("crates/frob-conformance/tests/fixtures");
    if conf_test_fixtures.is_dir()
        && let Ok(entries) = fs::read_dir(&conf_test_fixtures)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if p.is_dir() {
                if matches!(name_str.as_ref(), "gate07" | "ev" | "glossary" | "sources") {
                    continue;
                }
                walk_strict_dir(root, &p, &mut checked, &mut violations);
            } else if p.is_file() && name_str.as_ref() != "firewall_table.md" {
                check_fixture_file(root, &p, &mut checked, &mut violations);
            }
        }
    }

    // 5. Any `corpora/` directory anywhere in the repo (skipping build/vcs dirs).
    walk_for_corpora(root, root, &mut checked, &mut violations);

    violations.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.detail.cmp(&b.detail)));
    violations
}

fn walk_for_corpora(
    root: &Path,
    dir: &Path,
    checked: &mut BTreeSet<PathBuf>,
    violations: &mut Vec<LintViolation>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if !p.is_dir() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if matches!(
            name,
            ".git" | "target" | ".beads" | "node_modules" | ".wrangler"
        ) {
            continue;
        }
        if name == "corpora" {
            walk_strict_dir(root, &p, checked, violations);
        } else {
            walk_for_corpora(root, &p, checked, violations);
        }
    }
}

fn walk_strict_dir(
    root: &Path,
    dir: &Path,
    checked: &mut BTreeSet<PathBuf>,
    violations: &mut Vec<LintViolation>,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            walk_strict_dir(root, &p, checked, violations);
        } else if p.is_file() {
            check_fixture_file(root, &p, checked, violations);
        }
    }
}

fn check_fixture_file(
    root: &Path,
    path: &Path,
    checked: &mut BTreeSet<PathBuf>,
    violations: &mut Vec<LintViolation>,
) {
    if !checked.insert(path.to_path_buf()) {
        return;
    }
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/");

    // Capture logs paired with an oracle fixture (e.g. `g1_fd_digest.capture.log`) inherit their
    // paired `.toml` oracle fixture header.
    if rel.ends_with(".capture.log")
        && let Some(stem) = rel.strip_suffix(".capture.log")
    {
        let paired = root.join(format!("{stem}.toml"));
        if paired.is_file()
            && let Ok(bytes) = fs::read(&paired)
            && parse_fixture_header(&bytes, &paired).is_ok()
        {
            return;
        }
    }

    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            violations.push(LintViolation {
                path: rel,
                detail: format!("failed to read fixture: {e}"),
            });
            return;
        }
    };

    if parse_fixture_header(&bytes, path).is_ok() {
        return;
    }

    // Allow sibling sidecar `<file>.sidecar.toml` or `<stem>.sidecar.toml` carrying a valid header.
    if has_valid_sidecar(path) {
        return;
    }

    // Allow directory-level `PIN.txt` carrying a valid header (e.g. canonical golden corpora).
    if let Some(parent) = path.parent() {
        let pin_path = parent.join("PIN.txt");
        if pin_path.is_file()
            && path != pin_path
            && let Ok(pin_bytes) = fs::read(&pin_path)
            && parse_fixture_header(&pin_bytes, &pin_path).is_ok()
        {
            return;
        }
    }

    let err = parse_fixture_header(&bytes, path).unwrap_err();
    violations.push(LintViolation {
        path: rel,
        detail: err.to_string(),
    });
}

fn has_valid_sidecar(path: &Path) -> bool {
    let mut candidates = Vec::new();
    let mut with_ext = path.as_os_str().to_os_string();
    with_ext.push(".sidecar.toml");
    candidates.push(PathBuf::from(with_ext));
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        && let Some(parent) = path.parent()
    {
        candidates.push(parent.join(format!("{stem}.sidecar.toml")));
    }
    for sidecar in candidates {
        if sidecar.is_file()
            && let Ok(bytes) = fs::read(&sidecar)
            && parse_fixture_header(&bytes, &sidecar).is_ok()
        {
            return true;
        }
    }
    false
}

/// Static source lint checking that no test or runner function loads a synthetic fixture
/// (`load_fixture` / `synthetic_leaf`) and emits an evidence line with `synthetic: false`
/// (excluding explicitly tagged `// origin-lint: negative-control` planted cases).
#[must_use]
pub fn lint_synthetic_evidence_source(source: &str, rel_path: &str) -> Vec<LintViolation> {
    let mut violations = Vec::new();
    let mut in_synthetic_fn = false;
    let mut brace_depth: i32 = 0;
    let mut skip_fn = false;

    for (idx, line) in source.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.contains("origin-lint: negative-control") {
            continue;
        }
        if trimmed.starts_with("fn ")
            || trimmed.starts_with("pub fn ")
            || trimmed.starts_with("pub(crate) fn ")
        {
            in_synthetic_fn = false;
            brace_depth = 0;
            skip_fn = trimmed.contains("fn lint_synthetic_evidence_source(");
        }
        if !skip_fn
            && !trimmed.starts_with("//")
            && (trimmed.contains("load_fixture(")
                || trimmed.contains("load_fixture_from_bytes(")
                || trimmed.contains("load_fixture_with_claim(")
                || trimmed.contains("synthetic_leaf("))
        {
            in_synthetic_fn = true;
        }
        if in_synthetic_fn
            && !skip_fn
            && !trimmed.starts_with("//")
            && (trimmed.contains("synthetic: false") || trimmed.contains("\"synthetic\": false"))
        {
            violations.push(LintViolation {
                path: format!("{rel_path}:{}", idx + 1),
                detail: "function loading a synthetic fixture emits an evidence line with `synthetic: false`".to_owned(),
            });
        }
        brace_depth += line.matches('{').count() as i32;
        brace_depth -= line.matches('}').count() as i32;
        if brace_depth <= 0 {
            in_synthetic_fn = false;
            skip_fn = false;
        }
    }
    violations
}

/// Scan `crates/frob-conformance/{src,tests}` with [`lint_synthetic_evidence_source`].
#[must_use]
pub fn lint_synthetic_evidence_lines(root: &Path) -> Vec<LintViolation> {
    let mut violations = Vec::new();
    for rel_dir in [
        "crates/frob-conformance/src",
        "crates/frob-conformance/tests",
    ] {
        let dir = root.join(rel_dir);
        if dir.is_dir() {
            walk_rust_files(root, &dir, &mut violations);
        }
    }
    violations.sort_by(|a, b| a.path.cmp(&b.path).then_with(|| a.detail.cmp(&b.detail)));
    violations
}

fn walk_rust_files(root: &Path, dir: &Path, violations: &mut Vec<LintViolation>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for p in paths {
        if p.is_dir() {
            walk_rust_files(root, &p, violations);
        } else if p.extension().and_then(|e| e.to_str()) == Some("rs")
            && let Ok(src) = fs::read_to_string(&p)
        {
            let rel = p
                .strip_prefix(root)
                .unwrap_or(&p)
                .to_string_lossy()
                .replace('\\', "/");
            violations.extend(lint_synthetic_evidence_source(&src, &rel));
        }
    }
}

/// Check that a report or envelope template source retains the `"origin"` field.
pub fn lint_report_template_text(text: &str, name: &str) -> Result<(), LintViolation> {
    if !text.contains("\"origin\"") && !text.contains("origin") {
        return Err(LintViolation {
            path: name.to_owned(),
            detail: "report/envelope template omits the `origin` field".to_owned(),
        });
    }
    Ok(())
}

/// Verify that every evidence/report template across `frob-core`, `frob-verbs`, and
/// `frob-conformance` preserves the origin field (`N38b-07`).
#[must_use]
pub fn lint_report_templates(root: &Path) -> Vec<LintViolation> {
    const TEMPLATES: &[(&str, &[&str])] = &[
        (
            "crates/frob-core/src/evidence.rs",
            &["\"origin\"", "origin_labels"],
        ),
        (
            "crates/frob-verbs/src/envelope/evidence.rs",
            &["\"origin\"", "origin_labels"],
        ),
        (
            "crates/frob-verbs/schemas/frob.envelope.1.json",
            &["\"origin\"", "\"development-oracle\"", "\"synthetic\""],
        ),
        (
            "crates/frob-conformance/src/tiers/receipt.rs",
            &["\"origin\"", "origin_labels", "synthetic"],
        ),
        (
            "crates/frob-conformance/src/register/record.rs",
            &["origin_labels_admissible", "synthetic"],
        ),
    ];

    let mut violations = Vec::new();
    for &(rel, markers) in TEMPLATES {
        let p = root.join(rel);
        let Ok(src) = fs::read_to_string(&p) else {
            violations.push(LintViolation {
                path: rel.to_owned(),
                detail: "required report/envelope template file is missing".to_owned(),
            });
            continue;
        };
        if let Err(v) = lint_report_template_text(&src, rel) {
            violations.push(v);
            continue;
        }
        for &marker in markers {
            if !src.contains(marker) {
                violations.push(LintViolation {
                    path: rel.to_owned(),
                    detail: format!(
                        "report/envelope template omits required origin marker `{marker}`"
                    ),
                });
            }
        }
    }
    violations
}
