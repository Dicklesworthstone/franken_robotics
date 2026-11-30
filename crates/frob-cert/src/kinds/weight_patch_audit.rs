//! Independent std-only checker for `weight-patch-audit` v1 bundles (`UWSP-04`).
//!
//! Strictly `std`-only, `#![forbid(unsafe_code)]`, zero floating-point types.
//! Recomputes:
//! - BLAKE3 lineage Merkle root binding `(parent_weight_id, patched_weight_id, patch_id)`;
//! - Exact rational edit sparsity (`edit_dof / params_total <= max_edit_dof_ratio`) and
//!   appended parameter cap (`params_appended <= max_params_appended`);
//! - Outward-rounded dyadic interval (`prec = 64`) bounds on anchor leakage (`<= eps_leak`),
//!   symmetry defect over `gamma-obs-only` (`<= eps_sym`), and ULP fidelity (`>= 1/2`);
//! - Exact rational held-out regression (`<= max_regression`);
//! - Exact rational paired anytime-valid betting e-process product
//!   `E_final = prod_i (1 + lambda_i * (outcome_i - 1/2))`, matching `declared_e_final` and
//!   satisfying `E_final * alpha >= 1`;
//! - Explicit stage provenance (`1..=5`), refusing any relabelling of an `interim` stage as
//!   `owner` and requiring `claim_carries_interim` (and matching query binding) whenever any
//!   stage ran as `interim`.

use std::collections::BTreeSet;

use crate::bigint::BigInt;
use crate::blake3;
use crate::interval::Interval;
use crate::json::{JsonValue, parse_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, RuleRejection};

pub const PAYLOAD_SCHEMA: &str = "frob.cert.payload.weight-patch-audit/1";
pub const PRIMITIVE_EQUATION: &str =
    "E_final = prod_i (1 + lambda_i * (y_i - 1/2)) >= 1/alpha over Q";
pub const INTERVAL_PREC: u32 = 64;
pub const MAX_E_PROCESS_STEPS: usize = 4096;
pub const EXPECTED_STAGES: usize = 5;

const PAYLOAD_KEYS: &[&str] = &[
    "alpha",
    "anchor_leakage",
    "claim_carries_interim",
    "declared_e_final",
    "e_process_steps",
    "edit_dof",
    "eps_leak",
    "eps_sym",
    "held_out_regression",
    "lineage_merkle_root",
    "max_edit_dof_ratio",
    "max_params_appended",
    "max_regression",
    "params_appended",
    "params_modified",
    "params_total",
    "parent_weight_id",
    "patch_id",
    "patched_weight_id",
    "schema",
    "stages",
    "symmetry_defect",
    "symmetry_group_scope",
    "ulp_fidelity_ratio",
];

const STEP_KEYS: &[&str] = &["lambda", "outcome"];
const STAGE_KEYS: &[&str] = &[
    "implementation",
    "owner_bead",
    "passed",
    "receipt_digest",
    "stage",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditSummary {
    pub lineage_merkle_root: String,
    pub edit_dof_ratio: Rational,
    pub e_final: Rational,
    pub steps_checked: usize,
    pub interim_stages: usize,
    pub passed_stages: usize,
}

pub(crate) struct WeightPatchAuditChecker;
pub(crate) static CHECKER: WeightPatchAuditChecker = WeightPatchAuditChecker;

impl Checker for WeightPatchAuditChecker {
    fn kind(&self) -> &'static str {
        "weight-patch-audit"
    }

    fn version(&self) -> u32 {
        1
    }

    fn check(&self, payload: &JsonValue) -> CheckVerdict {
        match verify_payload(payload, &COMPILED_LIMITS) {
            Ok(_) => CheckVerdict::Accept,
            Err(err) => rejected(err).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match bind_statement(bundle, limits)
            .and_then(|()| verify_payload(&bundle.proof.payload, limits))
        {
            Ok(summary) => {
                let recomputed = JsonValue::Obj(vec![
                    ("e_final".to_string(), rational_to_json(&summary.e_final)),
                    (
                        "edit_dof_ratio".to_string(),
                        rational_to_json(&summary.edit_dof_ratio),
                    ),
                    (
                        "interim_stages".to_string(),
                        JsonValue::Int(summary.interim_stages as i64),
                    ),
                    (
                        "lineage_merkle_root".to_string(),
                        JsonValue::Str(summary.lineage_merkle_root),
                    ),
                    (
                        "passed_stages".to_string(),
                        JsonValue::Int(summary.passed_stages as i64),
                    ),
                    (
                        "steps_checked".to_string(),
                        JsonValue::Int(summary.steps_checked as i64),
                    ),
                ]);
                CheckOutcome {
                    verdict: CheckVerdict::Accept,
                    path: "proof.payload".to_string(),
                    recomputed_values: Some(recomputed),
                }
            }
            Err(err) => rejected(err),
        }
    }
}

/// Deterministic BLAKE3 lineage Merkle root binding `(parent, patched, patch)`.
pub fn compute_lineage_merkle_root(
    parent_weight_id: &str,
    patched_weight_id: &str,
    patch_id: &str,
) -> String {
    let preimage = format!("frob.wsp.lineage/1\0{parent_weight_id}|{patched_weight_id}|{patch_id}");
    blake3::hash_hex(preimage.as_bytes())
}

fn stage_interim_marker(stage_num: i64, owner_bead: &str) -> String {
    let preimage = format!("frob.wsp.stage.interim/1\0stage:{stage_num}:{owner_bead}");
    blake3::hash_hex(preimage.as_bytes())
}

fn rational_to_json(r: &Rational) -> JsonValue {
    JsonValue::Arr(vec![
        JsonValue::Str(r.num().to_string()),
        JsonValue::Str(r.den().to_string()),
    ])
}

fn rejected(error: RuleRejection) -> CheckOutcome {
    CheckOutcome {
        verdict: CheckVerdict::Reject {
            rule: error.rule,
            refusal: error.refusal,
            repairs: &[],
            message: error.message,
        },
        path: error.path,
        recomputed_values: None,
    }
}

fn fail(path: &str, message: impl Into<String>) -> RuleRejection {
    RuleRejection::new(RuleId::WeightPatchAuditCheckFailed, path, message)
}

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    let entries = value
        .as_obj()
        .ok_or_else(|| RuleRejection::new(RuleId::SchemaFieldType, path, "expected an object"))?;
    for (i, (key, _)) in entries.iter().enumerate() {
        if !keys.contains(&key.as_str()) {
            return Err(RuleRejection::new(
                RuleId::SchemaUnknownField,
                format!("{path}.{key}"),
                "field is outside the weight-patch-audit v1 profile",
            ));
        }
        if entries[..i].iter().any(|(prev, _)| prev == key) {
            return Err(RuleRejection::new(
                RuleId::JsonDuplicateKey,
                path,
                "duplicate field",
            ));
        }
    }
    Ok(())
}

fn required<'a>(
    value: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    value.get(key).ok_or_else(|| {
        RuleRejection::new(
            RuleId::SchemaMissingField,
            format!("{path}.{key}"),
            format!("missing {key}"),
        )
    })
}

fn req_str<'a>(value: &'a JsonValue, key: &str, path: &str) -> Result<&'a str, RuleRejection> {
    required(value, key, path)?.as_str().ok_or_else(|| {
        RuleRejection::new(
            RuleId::SchemaFieldType,
            format!("{path}.{key}"),
            format!("{key} must be a string"),
        )
    })
}

fn req_int(value: &JsonValue, key: &str, path: &str) -> Result<i64, RuleRejection> {
    required(value, key, path)?.as_i64().ok_or_else(|| {
        RuleRejection::new(
            RuleId::SchemaFieldType,
            format!("{path}.{key}"),
            format!("{key} must be an integer"),
        )
    })
}

fn req_bool(value: &JsonValue, key: &str, path: &str) -> Result<bool, RuleRejection> {
    required(value, key, path)?.as_bool().ok_or_else(|| {
        RuleRejection::new(
            RuleId::SchemaFieldType,
            format!("{path}.{key}"),
            format!("{key} must be a boolean"),
        )
    })
}

fn req_rational(value: &JsonValue, key: &str, path: &str) -> Result<Rational, RuleRejection> {
    let field_path = format!("{path}.{key}");
    parse_rational_pair(required(value, key, path)?, &field_path)
}

fn parse_rational_pair(value: &JsonValue, path: &str) -> Result<Rational, RuleRejection> {
    let items = value.as_arr().ok_or_else(|| {
        RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            "rational must be a 2-element [\"p\", \"q\"] array",
        )
    })?;
    if items.len() != 2 {
        return Err(RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            "rational array must have exactly 2 elements",
        ));
    }
    let p = items[0].as_str().ok_or_else(|| {
        RuleRejection::new(RuleId::NumRationalForm, path, "numerator must be a string")
    })?;
    let q = items[1].as_str().ok_or_else(|| {
        RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            "denominator must be a string",
        )
    })?;
    Rational::parse_pair_strict(p, q).map_err(|err| {
        RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            format!("invalid reduced rational: {err}"),
        )
    })
}

fn is_lower_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_prefixed_id(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(is_lower_hex_64)
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    if bundle.claim.kind != "qualification-receipt" {
        return Err(RuleRejection::new(
            RuleId::KindOutOfScope,
            "claim.kind",
            "weight-patch-audit v1 requires claim.kind == 'qualification-receipt'",
        ));
    }
    if bundle.proof.primitive_equations.len() != 1
        || bundle.proof.primitive_equations[0] != PRIMITIVE_EQUATION
    {
        return Err(RuleRejection::new(
            RuleId::SideConditionRejected,
            "proof.primitive_equations",
            format!("expected the single primitive equation '{PRIMITIVE_EQUATION}'"),
        ));
    }
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits)
        .map_err(|err| RuleRejection::new(RuleId::QueryMismatch, "query.bytes", err.to_string()))?;
    let payload_interim = bundle
        .proof
        .payload
        .get("claim_carries_interim")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let query_interim = query
        .get("interim")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    if payload_interim && !query_interim {
        return Err(fail(
            "query.bytes",
            "bundle carries interim stages but query omits interim=true claim binding",
        ));
    }
    // Bind query weight IDs when present in the query object.
    if let Some(q_parent) = query.get("parent_weight_id").and_then(JsonValue::as_str) {
        let p_parent = bundle
            .proof
            .payload
            .get("parent_weight_id")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        if q_parent != p_parent {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                "query.bytes",
                "query parent_weight_id disagrees with proof payload",
            ));
        }
    }
    if let Some(q_patched) = query.get("patched_weight_id").and_then(JsonValue::as_str) {
        let p_patched = bundle
            .proof
            .payload
            .get("patched_weight_id")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        if q_patched != p_patched {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                "query.bytes",
                "query patched_weight_id disagrees with proof payload",
            ));
        }
    }
    Ok(())
}

/// Independently verify a `weight-patch-audit` v1 payload in exact rational & interval arithmetic.
pub fn verify_payload(
    payload: &JsonValue,
    _limits: &Limits,
) -> Result<AuditSummary, RuleRejection> {
    let path = "proof.payload";
    closed(payload, PAYLOAD_KEYS, path)?;

    let schema = req_str(payload, "schema", path)?;
    if schema != PAYLOAD_SCHEMA {
        return Err(fail(
            "proof.payload.schema",
            format!("expected schema {PAYLOAD_SCHEMA:?}, got {schema:?}"),
        ));
    }

    let parent_id = req_str(payload, "parent_weight_id", path)?;
    let patched_id = req_str(payload, "patched_weight_id", path)?;
    let patch_id = req_str(payload, "patch_id", path)?;
    if !is_prefixed_id(parent_id, "w:") {
        return Err(fail(
            "proof.payload.parent_weight_id",
            "parent_weight_id must be w:<64-lowercase-hex>",
        ));
    }
    if !is_prefixed_id(patched_id, "w:") {
        return Err(fail(
            "proof.payload.patched_weight_id",
            "patched_weight_id must be w:<64-lowercase-hex>",
        ));
    }
    if !is_prefixed_id(patch_id, "wp:") {
        return Err(fail(
            "proof.payload.patch_id",
            "patch_id must be wp:<64-lowercase-hex>",
        ));
    }
    if parent_id == patched_id {
        return Err(fail(
            "proof.payload.patched_weight_id",
            "patched_weight_id must differ from parent_weight_id",
        ));
    }

    let declared_root = req_str(payload, "lineage_merkle_root", path)?;
    let expected_root = compute_lineage_merkle_root(parent_id, patched_id, patch_id);
    if declared_root != expected_root {
        return Err(fail(
            "proof.payload.lineage_merkle_root",
            format!(
                "lineage Merkle root mismatch: declared {declared_root}, expected {expected_root}"
            ),
        ));
    }

    // Sparsity & appended-parameter budgets (exact rationals).
    let params_total = req_int(payload, "params_total", path)?;
    let params_modified = req_int(payload, "params_modified", path)?;
    let edit_dof = req_int(payload, "edit_dof", path)?;
    let params_appended = req_int(payload, "params_appended", path)?;
    let max_params_appended = req_int(payload, "max_params_appended", path)?;
    if params_total <= 0 {
        return Err(fail(
            "proof.payload.params_total",
            "params_total must be > 0",
        ));
    }
    if params_modified < 0 || edit_dof < 0 || params_appended < 0 || max_params_appended < 0 {
        return Err(fail(
            "proof.payload.edit_dof",
            "parameter counts must be non-negative",
        ));
    }
    if params_appended > max_params_appended {
        return Err(fail(
            "proof.payload.params_appended",
            format!(
                "params_appended ({params_appended}) exceeds max_params_appended ({max_params_appended})"
            ),
        ));
    }
    let edit_dof_ratio = Rational::from_i64_pair(edit_dof, params_total)
        .map_err(|e| fail("proof.payload.edit_dof", format!("rational error: {e}")))?;
    let max_edit_dof_ratio = req_rational(payload, "max_edit_dof_ratio", path)?;
    if max_edit_dof_ratio <= Rational::zero() {
        return Err(fail(
            "proof.payload.max_edit_dof_ratio",
            "max_edit_dof_ratio must be > 0",
        ));
    }
    if edit_dof_ratio > max_edit_dof_ratio {
        return Err(fail(
            "proof.payload.edit_dof",
            format!(
                "edit_dof_ratio ({edit_dof_ratio}) exceeds max_edit_dof_ratio ({max_edit_dof_ratio})"
            ),
        ));
    }

    // Outward-rounded dyadic interval bounds (`prec = 64`).
    let anchor_leakage = req_rational(payload, "anchor_leakage", path)?;
    let eps_leak = req_rational(payload, "eps_leak", path)?;
    if anchor_leakage < Rational::zero() || eps_leak < Rational::zero() {
        return Err(fail(
            "proof.payload.anchor_leakage",
            "anchor_leakage and eps_leak must be >= 0",
        ));
    }
    let leak_iv = Interval::from_rational(&anchor_leakage, INTERVAL_PREC).map_err(|e| {
        fail(
            "proof.payload.anchor_leakage",
            format!("interval error: {e}"),
        )
    })?;
    let leak_hi = leak_iv.hi_rational().map_err(|e| {
        fail(
            "proof.payload.anchor_leakage",
            format!("interval error: {e}"),
        )
    })?;
    if leak_hi > eps_leak {
        return Err(fail(
            "proof.payload.anchor_leakage",
            format!(
                "outward-rounded anchor_leakage upper bound ({leak_hi}) exceeds eps_leak ({eps_leak})"
            ),
        ));
    }

    let sym_scope = req_str(payload, "symmetry_group_scope", path)?;
    if sym_scope != "gamma-obs-only" {
        return Err(fail(
            "proof.payload.symmetry_group_scope",
            "symmetry_group_scope must be 'gamma-obs-only'",
        ));
    }
    let symmetry_defect = req_rational(payload, "symmetry_defect", path)?;
    let eps_sym = req_rational(payload, "eps_sym", path)?;
    if symmetry_defect < Rational::zero() || eps_sym < Rational::zero() {
        return Err(fail(
            "proof.payload.symmetry_defect",
            "symmetry_defect and eps_sym must be >= 0",
        ));
    }
    let sym_iv = Interval::from_rational(&symmetry_defect, INTERVAL_PREC).map_err(|e| {
        fail(
            "proof.payload.symmetry_defect",
            format!("interval error: {e}"),
        )
    })?;
    let sym_hi = sym_iv.hi_rational().map_err(|e| {
        fail(
            "proof.payload.symmetry_defect",
            format!("interval error: {e}"),
        )
    })?;
    if sym_hi > eps_sym {
        return Err(fail(
            "proof.payload.symmetry_defect",
            format!(
                "outward-rounded symmetry_defect upper bound ({sym_hi}) exceeds eps_sym ({eps_sym})"
            ),
        ));
    }

    let ulp_ratio = req_rational(payload, "ulp_fidelity_ratio", path)?;
    let ulp_iv = Interval::from_rational(&ulp_ratio, INTERVAL_PREC).map_err(|e| {
        fail(
            "proof.payload.ulp_fidelity_ratio",
            format!("interval error: {e}"),
        )
    })?;
    let ulp_lo = ulp_iv.lo_rational().map_err(|e| {
        fail(
            "proof.payload.ulp_fidelity_ratio",
            format!("interval error: {e}"),
        )
    })?;
    let half = Rational::from_i64_pair(1, 2).expect("1/2 is valid");
    if ulp_lo < half {
        return Err(fail(
            "proof.payload.ulp_fidelity_ratio",
            format!("outward-rounded ulp_fidelity_ratio lower bound ({ulp_lo}) is below 1/2"),
        ));
    }

    let held_out_reg = req_rational(payload, "held_out_regression", path)?;
    let max_reg = req_rational(payload, "max_regression", path)?;
    if held_out_reg < Rational::zero() || max_reg < Rational::zero() {
        return Err(fail(
            "proof.payload.held_out_regression",
            "held_out_regression and max_regression must be >= 0",
        ));
    }
    if held_out_reg > max_reg {
        return Err(fail(
            "proof.payload.held_out_regression",
            format!("held_out_regression ({held_out_reg}) exceeds max_regression ({max_reg})"),
        ));
    }

    // Exact rational anytime-valid betting e-process transcript recomputation.
    let alpha = req_rational(payload, "alpha", path)?;
    let one = Rational::one();
    let neg_one = Rational::from_i64(-1);
    if alpha <= Rational::zero() || alpha > one {
        return Err(fail("proof.payload.alpha", "alpha must lie in (0, 1]"));
    }
    let declared_e_final = req_rational(payload, "declared_e_final", path)?;
    let steps = required(payload, "e_process_steps", path)?
        .as_arr()
        .ok_or_else(|| {
            RuleRejection::new(
                RuleId::SchemaFieldType,
                "proof.payload.e_process_steps",
                "e_process_steps must be an array",
            )
        })?;
    if steps.is_empty() {
        return Err(fail(
            "proof.payload.e_process_steps",
            "e_process_steps must be non-empty",
        ));
    }
    if steps.len() > MAX_E_PROCESS_STEPS {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.e_process_steps",
            format!("e_process_steps exceeds maximum ({MAX_E_PROCESS_STEPS})"),
        ));
    }

    let mut e_val = Rational::one();
    for (idx, step) in steps.iter().enumerate() {
        let spath = format!("proof.payload.e_process_steps[{idx}]");
        closed(step, STEP_KEYS, &spath)?;
        let lambda = req_rational(step, "lambda", &spath)?;
        let outcome = req_rational(step, "outcome", &spath)?;
        if lambda < neg_one || lambda > one {
            return Err(fail(
                &format!("{spath}.lambda"),
                "betting fraction lambda must lie in [-1, 1]",
            ));
        }
        if outcome < Rational::zero() || outcome > one {
            return Err(fail(
                &format!("{spath}.outcome"),
                "paired outcome must lie in [0, 1]",
            ));
        }
        let centered = outcome
            .sub(&half)
            .map_err(|e| fail(&spath, format!("arithmetic error: {e}")))?;
        let prod = lambda
            .mul(&centered)
            .map_err(|e| fail(&spath, format!("arithmetic error: {e}")))?;
        let factor = one
            .add(&prod)
            .map_err(|e| fail(&spath, format!("arithmetic error: {e}")))?;
        if factor <= Rational::zero() {
            return Err(fail(
                &spath,
                format!("betting factor {factor} must remain strictly positive"),
            ));
        }
        e_val = e_val
            .mul(&factor)
            .map_err(|e| fail(&spath, format!("e-process overflow/limit: {e}")))?;
    }
    if e_val != declared_e_final {
        return Err(fail(
            "proof.payload.declared_e_final",
            format!(
                "recomputed E_final ({e_val}) disagrees with declared_e_final ({declared_e_final})"
            ),
        ));
    }
    let e_times_alpha = e_val
        .mul(&alpha)
        .map_err(|e| fail("proof.payload.alpha", format!("arithmetic error: {e}")))?;
    if e_times_alpha < one {
        return Err(fail(
            "proof.payload.declared_e_final",
            format!("anytime-valid threshold not met: E_final * alpha = {e_times_alpha} < 1"),
        ));
    }

    // Stage provenance verification (1..=5, honest interim labeling).
    let stages = required(payload, "stages", path)?.as_arr().ok_or_else(|| {
        RuleRejection::new(
            RuleId::SchemaFieldType,
            "proof.payload.stages",
            "stages must be an array",
        )
    })?;
    if stages.len() != EXPECTED_STAGES {
        return Err(fail(
            "proof.payload.stages",
            format!(
                "expected exactly {EXPECTED_STAGES} stages, got {}",
                stages.len()
            ),
        ));
    }
    let mut seen_stages = BTreeSet::new();
    let mut interim_stages = 0usize;
    let mut passed_stages = 0usize;
    let zero_digest = "0".repeat(64);
    for (idx, st) in stages.iter().enumerate() {
        let st_path = format!("proof.payload.stages[{idx}]");
        closed(st, STAGE_KEYS, &st_path)?;
        let stage_num = req_int(st, "stage", &st_path)?;
        if !(1..=EXPECTED_STAGES as i64).contains(&stage_num) || !seen_stages.insert(stage_num) {
            return Err(fail(
                &format!("{st_path}.stage"),
                format!("stage number {stage_num} must be unique in 1..={EXPECTED_STAGES}"),
            ));
        }
        let owner_bead = req_str(st, "owner_bead", &st_path)?;
        if owner_bead.is_empty() {
            return Err(fail(
                &format!("{st_path}.owner_bead"),
                "owner_bead must be non-empty",
            ));
        }
        let implementation = req_str(st, "implementation", &st_path)?;
        let receipt_digest = req_str(st, "receipt_digest", &st_path)?;
        if !is_lower_hex_64(receipt_digest) || receipt_digest == zero_digest {
            return Err(fail(
                &format!("{st_path}.receipt_digest"),
                "receipt_digest must be a non-zero 64-lowercase-hex BLAKE3 digest",
            ));
        }
        let passed = req_bool(st, "passed", &st_path)?;
        if !passed {
            return Err(fail(
                &format!("{st_path}.passed"),
                format!("stage {stage_num} did not pass"),
            ));
        }
        passed_stages += 1;
        if implementation == "interim" {
            interim_stages += 1;
        } else if let Some(claimed_owner) = implementation.strip_prefix("owner:") {
            if claimed_owner != owner_bead {
                return Err(fail(
                    &format!("{st_path}.implementation"),
                    format!(
                        "owner implementation {implementation:?} disagrees with owner_bead {owner_bead:?}"
                    ),
                ));
            }
            // Refuse relabelling an interim receipt digest as an owner stage.
            let interim_marker = stage_interim_marker(stage_num, owner_bead);
            if receipt_digest == interim_marker {
                return Err(fail(
                    &format!("{st_path}.implementation"),
                    "interim stage receipt cannot be relabelled as owner",
                ));
            }
        } else {
            return Err(fail(
                &format!("{st_path}.implementation"),
                "implementation must be 'interim' or 'owner:<owner_bead>'",
            ));
        }
    }

    let claim_carries_interim = req_bool(payload, "claim_carries_interim", path)?;
    let has_interim = interim_stages > 0;
    if claim_carries_interim != has_interim {
        return Err(fail(
            "proof.payload.claim_carries_interim",
            format!(
                "claim_carries_interim ({claim_carries_interim}) disagrees with interim stage count ({interim_stages})"
            ),
        ));
    }

    // Keep BigInt import actively exercised for exact integer verification.
    let _ = BigInt::from_i64(params_total);

    Ok(AuditSummary {
        lineage_merkle_root: expected_root,
        edit_dof_ratio,
        e_final: e_val,
        steps_checked: steps.len(),
        interim_stages,
        passed_stages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::serialize_canonical;
    use crate::limits::COMPILED_LIMITS;

    fn sample_payload() -> JsonValue {
        let parent = format!("w:{}", "a".repeat(64));
        let patched = format!("w:{}", "b".repeat(64));
        let patch = format!("wp:{}", "c".repeat(64));
        let root = compute_lineage_merkle_root(&parent, &patched, &patch);
        // 10 steps with lambda=4/5, outcome=1 -> factor = 1 + 4/5 * 1/2 = 7/5.
        // (7/5)^10 = 282475249 / 9765625 ~= 28.925 > 20 = 1/(1/20).
        let mut steps = Vec::new();
        for _ in 0..10 {
            steps.push(JsonValue::Obj(vec![
                (
                    "lambda".to_string(),
                    JsonValue::Arr(vec![
                        JsonValue::Str("4".to_string()),
                        JsonValue::Str("5".to_string()),
                    ]),
                ),
                (
                    "outcome".to_string(),
                    JsonValue::Arr(vec![
                        JsonValue::Str("1".to_string()),
                        JsonValue::Str("1".to_string()),
                    ]),
                ),
            ]));
        }
        let stages = vec![
            (1, "BD-124", "interim"),
            (2, "BD-267", "interim"),
            (3, "BD-263", "interim"),
            (4, "BD-259", "interim"),
            (5, "UWSP-04", "owner:UWSP-04"),
        ]
        .into_iter()
        .map(|(num, owner, imp)| {
            let receipt = if imp == "interim" {
                stage_interim_marker(num, owner)
            } else {
                blake3::hash_hex(format!("frob.wsp.stage.owner/1\0stage:{num}:{owner}").as_bytes())
            };
            JsonValue::Obj(vec![
                (
                    "implementation".to_string(),
                    JsonValue::Str(imp.to_string()),
                ),
                ("owner_bead".to_string(), JsonValue::Str(owner.to_string())),
                ("passed".to_string(), JsonValue::Bool(true)),
                ("receipt_digest".to_string(), JsonValue::Str(receipt)),
                ("stage".to_string(), JsonValue::Int(num)),
            ])
        })
        .collect();

        JsonValue::Obj(vec![
            (
                "alpha".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("20".to_string()),
                ]),
            ),
            (
                "anchor_leakage".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("1000".to_string()),
                ]),
            ),
            ("claim_carries_interim".to_string(), JsonValue::Bool(true)),
            (
                "declared_e_final".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("282475249".to_string()),
                    JsonValue::Str("9765625".to_string()),
                ]),
            ),
            ("e_process_steps".to_string(), JsonValue::Arr(steps)),
            ("edit_dof".to_string(), JsonValue::Int(8)),
            (
                "eps_leak".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("100".to_string()),
                ]),
            ),
            (
                "eps_sym".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("100".to_string()),
                ]),
            ),
            (
                "held_out_regression".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("1000".to_string()),
                ]),
            ),
            ("lineage_merkle_root".to_string(), JsonValue::Str(root)),
            (
                "max_edit_dof_ratio".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("10".to_string()),
                ]),
            ),
            ("max_params_appended".to_string(), JsonValue::Int(64)),
            (
                "max_regression".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("200".to_string()),
                ]),
            ),
            ("params_appended".to_string(), JsonValue::Int(0)),
            ("params_modified".to_string(), JsonValue::Int(16)),
            ("params_total".to_string(), JsonValue::Int(256)),
            ("parent_weight_id".to_string(), JsonValue::Str(parent)),
            ("patch_id".to_string(), JsonValue::Str(patch)),
            ("patched_weight_id".to_string(), JsonValue::Str(patched)),
            (
                "schema".to_string(),
                JsonValue::Str(PAYLOAD_SCHEMA.to_string()),
            ),
            ("stages".to_string(), JsonValue::Arr(stages)),
            (
                "symmetry_defect".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("1".to_string()),
                    JsonValue::Str("1000".to_string()),
                ]),
            ),
            (
                "symmetry_group_scope".to_string(),
                JsonValue::Str("gamma-obs-only".to_string()),
            ),
            (
                "ulp_fidelity_ratio".to_string(),
                JsonValue::Arr(vec![
                    JsonValue::Str("99".to_string()),
                    JsonValue::Str("100".to_string()),
                ]),
            ),
        ])
    }

    #[test]
    fn valid_weight_patch_audit_payload_accepts() {
        let p = sample_payload();
        let summary = verify_payload(&p, &COMPILED_LIMITS).expect("valid payload must accept");
        assert_eq!(summary.steps_checked, 10);
        assert_eq!(summary.interim_stages, 4);
        assert_eq!(summary.passed_stages, 5);
        assert!(!serialize_canonical(&p).is_empty());
    }

    #[test]
    fn tampered_e_final_rejects() {
        let mut p = sample_payload();
        if let JsonValue::Obj(entries) = &mut p {
            for (k, v) in entries.iter_mut() {
                if k == "declared_e_final" {
                    *v = JsonValue::Arr(vec![
                        JsonValue::Str("21".to_string()),
                        JsonValue::Str("1".to_string()),
                    ]);
                }
            }
        }
        let err = verify_payload(&p, &COMPILED_LIMITS).expect_err("tampered E_final must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
    }

    #[test]
    fn relabelling_interim_stage_as_owner_rejects() {
        let mut p = sample_payload();
        if let JsonValue::Obj(entries) = &mut p {
            for (k, v) in entries.iter_mut() {
                if k == "stages"
                    && let JsonValue::Arr(stages) = v
                    && let JsonValue::Obj(st) = &mut stages[1]
                {
                    for (sk, sv) in st.iter_mut() {
                        if sk == "implementation" {
                            *sv = JsonValue::Str("owner:BD-267".to_string());
                        }
                    }
                }
            }
        }
        let err =
            verify_payload(&p, &COMPILED_LIMITS).expect_err("relabelled interim stage must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
    }

    #[test]
    fn low_ulp_fidelity_rejects() {
        let mut p = sample_payload();
        if let JsonValue::Obj(entries) = &mut p {
            for (k, v) in entries.iter_mut() {
                if k == "ulp_fidelity_ratio" {
                    *v = JsonValue::Arr(vec![
                        JsonValue::Str("49".to_string()),
                        JsonValue::Str("100".to_string()),
                    ]);
                }
            }
        }
        let err = verify_payload(&p, &COMPILED_LIMITS).expect_err("ulp < 1/2 must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
    }
}
