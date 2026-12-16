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

use std::collections::{BTreeMap, BTreeSet};

use crate::bigint::{ArithError, BigInt};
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

pub const BD_267_DEFERRED_DETECTORS: &[&str] = &[
    "dt-sensitive",
    "tier-sensitive",
    "parameter-sensitive",
    "law-sensitive",
    "tolerance-sensitive",
    "stiffness-sensitive",
    "rate-sensitive",
    "mirror-asymmetric",
    "leak-sensitive",
    "energy-created",
];

const PAYLOAD_KEYS: &[&str] = &[
    "alpha",
    "anchor_bank_digest",
    "anchor_leakage",
    "claim_carries_interim",
    "declared_e_final",
    "deferred_bd_267_flags",
    "detector_inputs_digest",
    "e_process_steps",
    "e_process_transcript_digest",
    "edit_dof",
    "eps_leak",
    "eps_sym",
    "eval_receipt_digest",
    "held_out_inputs_digest",
    "held_out_regression",
    "lineage_merkle_root",
    "max_edit_dof_ratio",
    "max_params_appended",
    "max_regression",
    "paired_inputs_digest",
    "params_appended",
    "params_modified",
    "params_total",
    "parent_weight_id",
    "patch_id",
    "patched_weight_id",
    "replay_evidence_digest",
    "replay_max_abs_diff",
    "replay_measured",
    "schema",
    "sealed_held_out_digest",
    "stages",
    "suite",
    "symmetry_defect",
    "symmetry_group_scope",
    "thresholds_digest",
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
    pub thresholds_digest: String,
    pub eval_receipt_digest: String,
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
                        "eval_receipt_digest".to_string(),
                        JsonValue::Str(summary.eval_receipt_digest),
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
                    (
                        "thresholds_digest".to_string(),
                        JsonValue::Str(summary.thresholds_digest),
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

fn domain_hash_hex(domain: &str, data: &[u8]) -> String {
    let mut buf = Vec::with_capacity(domain.len() + 1 + data.len());
    buf.extend_from_slice(domain.as_bytes());
    buf.push(0);
    buf.extend_from_slice(data);
    blake3::hash_hex(&buf)
}

fn rat_slash(r: &Rational) -> String {
    format!("{}/{}", r.num(), r.den())
}

/// Deterministic BLAKE3 lineage Merkle root binding `(parent, patched, patch)`.
pub fn compute_lineage_merkle_root(
    parent_weight_id: &str,
    patched_weight_id: &str,
    patch_id: &str,
) -> String {
    domain_hash_hex(
        "frob.wsp.lineage/1",
        format!("{parent_weight_id}|{patched_weight_id}|{patch_id}").as_bytes(),
    )
}

/// Canonical formatted deferred `BD-267` flag strings required in every interim v1 bundle.
pub fn canonical_deferred_bd_267_flags() -> Vec<String> {
    BD_267_DEFERRED_DETECTORS
        .iter()
        .map(|f| format!("{f}: not_evaluated (requires eval.detect / BD-267)"))
        .collect()
}

/// Sentinel digest representing an absent replay measurement (never admissible as zero drift).
pub fn missing_replay_evidence_digest() -> String {
    domain_hash_hex("frob.wsp.replay.missing/1", b"missing")
}

/// Recompute the canonical thresholds digest over exact integers and reduced rationals.
#[allow(clippy::too_many_arguments)]
pub fn compute_thresholds_digest(
    alpha: &Rational,
    eps_leak: &Rational,
    eps_sym: &Rational,
    max_regression: &Rational,
    max_edit_dof_ratio: &Rational,
    max_params_appended: i64,
    params_total: i64,
    params_modified: i64,
    edit_dof: i64,
    params_appended: i64,
    sym_scope: &str,
) -> String {
    let preimage = format!(
        "alpha={}|eps_leak={}|eps_sym={}|max_reg={}|max_dof={}|max_app={}|total={}|mod={}|dof={}|app={}|scope={}",
        rat_slash(alpha),
        rat_slash(eps_leak),
        rat_slash(eps_sym),
        rat_slash(max_regression),
        rat_slash(max_edit_dof_ratio),
        max_params_appended,
        params_total,
        params_modified,
        edit_dof,
        params_appended,
        sym_scope,
    );
    domain_hash_hex("frob.wsp.thresholds/1", preimage.as_bytes())
}

/// Recompute the canonical e-process transcript digest over exact rationals.
pub fn compute_e_process_transcript_digest(
    alpha: &Rational,
    e_final: &Rational,
    steps: &[(Rational, Rational)],
) -> String {
    let mut preimage = format!(
        "{}|{}|{}|",
        rat_slash(alpha),
        rat_slash(e_final),
        steps.len()
    );
    for (idx, (lam, out)) in steps.iter().enumerate() {
        if idx > 0 {
            preimage.push(',');
        }
        preimage.push_str(&format!("{}:{}", rat_slash(lam), rat_slash(out)));
    }
    domain_hash_hex("frob.wsp.e_process/1", preimage.as_bytes())
}

/// Recompute the deferred `BD-267` flags digest.
pub fn compute_deferred_flags_digest(flags: &[String]) -> String {
    domain_hash_hex("frob.wsp.deferred/1", flags.join("\n").as_bytes())
}

/// Recompute one bound v2 interim stage receipt digest.
pub fn compute_stage_interim_receipt(
    stage_num: i64,
    owner_bead: &str,
    passed: bool,
    detail_binding: &str,
) -> String {
    let preimage = format!(
        "stage={stage_num}|owner={owner_bead}|mode=interim|passed={passed}|{detail_binding}"
    );
    domain_hash_hex("frob.wsp.stage.interim/2", preimage.as_bytes())
}

/// Recompute the canonical evaluation receipt digest binding Stages 1..=4 and all inputs.
#[allow(clippy::too_many_arguments)]
pub fn compute_eval_receipt_digest(
    parent_weight_id: &str,
    patched_weight_id: &str,
    patch_id: &str,
    suite: &str,
    sealed_held_out_digest: &str,
    thresholds_digest: &str,
    paired_inputs_digest: &str,
    held_out_inputs_digest: &str,
    detector_inputs_digest: &str,
    replay_measured: bool,
    replay_evidence_digest: &str,
    e_process_transcript_digest: &str,
    passed: bool,
    interim: bool,
    deferred_digest: &str,
    stage_tokens: &[String; 4],
) -> String {
    let preimage = format!(
        "parent={parent_weight_id}|patched={patched_weight_id}|patch={patch_id}|suite={suite}|sealed={sealed_held_out_digest}|thresholds={thresholds_digest}|paired={paired_inputs_digest}|held_out={held_out_inputs_digest}|detectors={detector_inputs_digest}|replay_measured={replay_measured}|replay={replay_evidence_digest}|transcript={e_process_transcript_digest}|passed={passed}|interim={interim}|deferred={deferred_digest}|s1={}|s2={}|s3={}|s4={}",
        stage_tokens[0], stage_tokens[1], stage_tokens[2], stage_tokens[3]
    );
    domain_hash_hex("frob.wsp.eval_receipt/1", preimage.as_bytes())
}

fn legacy_stage_interim_marker(stage_num: i64, owner_bead: &str) -> String {
    domain_hash_hex(
        "frob.wsp.stage.interim/1",
        format!("stage:{stage_num}:{owner_bead}").as_bytes(),
    )
}

fn expected_stage_owner(stage_num: i64) -> Option<&'static str> {
    match stage_num {
        1 => Some("BD-124"),
        2 => Some("BD-267"),
        3 => Some("BD-263"),
        4 => Some("BD-259"),
        5 => Some("UWSP-04"),
        _ => None,
    }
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

fn map_arith_parse_err(err: ArithError, path: &str) -> RuleRejection {
    match err {
        ArithError::LimitsExceeded { .. } => {
            RuleRejection::new(RuleId::LimitsExceeded, path, err.to_string())
        }
        other => RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            format!("invalid reduced rational: {other}"),
        ),
    }
}

fn map_arith_eval_err(err: ArithError, path: &str, context: &str) -> RuleRejection {
    match err {
        ArithError::LimitsExceeded { .. } => {
            RuleRejection::new(RuleId::LimitsExceeded, path, err.to_string())
        }
        other => fail(path, format!("{context}: {other}")),
    }
}

fn check_rational_bits(r: &Rational, max_bits: usize, path: &str) -> Result<(), RuleRejection> {
    r.num()
        .check_limit(max_bits)
        .map_err(|e| map_arith_eval_err(e, path, "arithmetic limit"))?;
    r.den()
        .check_limit(max_bits)
        .map_err(|e| map_arith_eval_err(e, path, "arithmetic limit"))?;
    Ok(())
}

fn req_rational(
    value: &JsonValue,
    key: &str,
    path: &str,
    max_bits: usize,
) -> Result<Rational, RuleRejection> {
    let field_path = format!("{path}.{key}");
    parse_rational_pair(required(value, key, path)?, &field_path, max_bits)
}

fn parse_rational_pair(
    value: &JsonValue,
    path: &str,
    max_bits: usize,
) -> Result<Rational, RuleRejection> {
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
    let p_str = items[0].as_str().ok_or_else(|| {
        RuleRejection::new(RuleId::NumRationalForm, path, "numerator must be a string")
    })?;
    let q_str = items[1].as_str().ok_or_else(|| {
        RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            "denominator must be a string",
        )
    })?;
    let p = BigInt::parse_strict_with_limit(p_str, max_bits)
        .map_err(|err| map_arith_parse_err(err, path))?;
    let q = BigInt::parse_strict_with_limit(q_str, max_bits)
        .map_err(|err| map_arith_parse_err(err, path))?;
    if !q.is_positive() {
        return Err(RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            format!("invalid reduced rational: denominator must be positive, got {q_str:?}"),
        ));
    }
    let g = p.gcd(&q).map_err(|err| map_arith_parse_err(err, path))?;
    if !g.is_one() {
        return Err(RuleRejection::new(
            RuleId::NumRationalForm,
            path,
            format!("invalid reduced rational: {p_str}/{q_str} is not reduced (gcd = {g})"),
        ));
    }
    Rational::new(p, q).map_err(|err| map_arith_parse_err(err, path))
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
    let payload = &bundle.proof.payload;

    let payload_interim = payload
        .get("claim_carries_interim")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    let query_interim = query.get("interim").and_then(JsonValue::as_bool);
    if query_interim != Some(payload_interim) {
        return Err(fail(
            "query.bytes",
            "query interim binding disagrees with payload claim_carries_interim",
        ));
    }

    for field in [
        "parent_weight_id",
        "patched_weight_id",
        "patch_id",
        "suite",
        "sealed_held_out_digest",
        "eval_receipt_digest",
    ] {
        let q_val = query.get(field).and_then(JsonValue::as_str);
        let p_val = payload.get(field).and_then(JsonValue::as_str);
        if q_val.is_none() || q_val != p_val {
            return Err(RuleRejection::new(
                RuleId::QueryMismatch,
                format!("query.bytes.{field}"),
                format!("query {field} disagrees with proof payload"),
            ));
        }
    }

    let p_suite = payload
        .get("suite")
        .and_then(JsonValue::as_str)
        .unwrap_or("");
    let expected_plant_model = format!("wsp:{p_suite}");
    if bundle.plant.model != expected_plant_model {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "plant.model",
            format!(
                "plant.model ({:?}) disagrees with suite ({expected_plant_model:?})",
                bundle.plant.model
            ),
        ));
    }

    let pc_weight = query
        .get("policy_class")
        .and_then(|pc| pc.get("weight_id"))
        .and_then(JsonValue::as_str);
    let p_patched = payload.get("patched_weight_id").and_then(JsonValue::as_str);
    if pc_weight.is_none() || pc_weight != p_patched {
        return Err(RuleRejection::new(
            RuleId::QueryMismatch,
            "query.bytes.policy_class.weight_id",
            "query policy_class.weight_id disagrees with proof payload patched_weight_id",
        ));
    }
    Ok(())
}

/// Independently verify a `weight-patch-audit` v1 payload in exact rational & interval arithmetic.
pub fn verify_payload(
    payload: &JsonValue,
    limits: &Limits,
) -> Result<AuditSummary, RuleRejection> {
    let path = "proof.payload";
    let max_bits = limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits);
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
        .map_err(|e| map_arith_eval_err(e, "proof.payload.edit_dof", "rational error"))?;
    check_rational_bits(&edit_dof_ratio, max_bits, "proof.payload.edit_dof")?;
    let max_edit_dof_ratio = req_rational(payload, "max_edit_dof_ratio", path, max_bits)?;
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
    let anchor_leakage = req_rational(payload, "anchor_leakage", path, max_bits)?;
    let eps_leak = req_rational(payload, "eps_leak", path, max_bits)?;
    if anchor_leakage < Rational::zero() || eps_leak < Rational::zero() {
        return Err(fail(
            "proof.payload.anchor_leakage",
            "anchor_leakage and eps_leak must be >= 0",
        ));
    }
    let leak_iv = Interval::from_rational(&anchor_leakage, INTERVAL_PREC)
        .map_err(|e| map_arith_eval_err(e, "proof.payload.anchor_leakage", "interval error"))?;
    let leak_hi = leak_iv
        .hi_rational()
        .map_err(|e| map_arith_eval_err(e, "proof.payload.anchor_leakage", "interval error"))?;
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
    let symmetry_defect = req_rational(payload, "symmetry_defect", path, max_bits)?;
    let eps_sym = req_rational(payload, "eps_sym", path, max_bits)?;
    if symmetry_defect < Rational::zero() || eps_sym < Rational::zero() {
        return Err(fail(
            "proof.payload.symmetry_defect",
            "symmetry_defect and eps_sym must be >= 0",
        ));
    }
    let sym_iv = Interval::from_rational(&symmetry_defect, INTERVAL_PREC)
        .map_err(|e| map_arith_eval_err(e, "proof.payload.symmetry_defect", "interval error"))?;
    let sym_hi = sym_iv
        .hi_rational()
        .map_err(|e| map_arith_eval_err(e, "proof.payload.symmetry_defect", "interval error"))?;
    if sym_hi > eps_sym {
        return Err(fail(
            "proof.payload.symmetry_defect",
            format!(
                "outward-rounded symmetry_defect upper bound ({sym_hi}) exceeds eps_sym ({eps_sym})"
            ),
        ));
    }

    let ulp_ratio = req_rational(payload, "ulp_fidelity_ratio", path, max_bits)?;
    let ulp_iv = Interval::from_rational(&ulp_ratio, INTERVAL_PREC)
        .map_err(|e| map_arith_eval_err(e, "proof.payload.ulp_fidelity_ratio", "interval error"))?;
    let ulp_lo = ulp_iv
        .lo_rational()
        .map_err(|e| map_arith_eval_err(e, "proof.payload.ulp_fidelity_ratio", "interval error"))?;
    let half = Rational::from_i64_pair(1, 2).expect("1/2 is valid");
    if ulp_lo < half {
        return Err(fail(
            "proof.payload.ulp_fidelity_ratio",
            format!("outward-rounded ulp_fidelity_ratio lower bound ({ulp_lo}) is below 1/2"),
        ));
    }

    let held_out_reg = req_rational(payload, "held_out_regression", path, max_bits)?;
    let max_reg = req_rational(payload, "max_regression", path, max_bits)?;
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
    let alpha = req_rational(payload, "alpha", path, max_bits)?;
    let one = Rational::one();
    let neg_one = Rational::from_i64(-1);
    if alpha <= Rational::zero() || alpha > one {
        return Err(fail("proof.payload.alpha", "alpha must lie in (0, 1]"));
    }
    let declared_e_final = req_rational(payload, "declared_e_final", path, max_bits)?;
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
    let numeric_entries = 15usize.saturating_add(steps.len().saturating_mul(2));
    if numeric_entries > limits.max_numeric_entries {
        return Err(RuleRejection::new(
            RuleId::LimitsExceeded,
            "proof.payload.e_process_steps",
            format!(
                "payload numeric entries ({numeric_entries}) exceed max_numeric_entries ({})",
                limits.max_numeric_entries
            ),
        ));
    }

    let mut e_val = Rational::one();
    let mut parsed_steps = Vec::with_capacity(steps.len());
    for (idx, step) in steps.iter().enumerate() {
        let spath = format!("proof.payload.e_process_steps[{idx}]");
        closed(step, STEP_KEYS, &spath)?;
        let lambda = req_rational(step, "lambda", &spath, max_bits)?;
        let outcome = req_rational(step, "outcome", &spath, max_bits)?;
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
            .map_err(|e| map_arith_eval_err(e, &spath, "arithmetic error"))?;
        let prod = lambda
            .mul(&centered)
            .map_err(|e| map_arith_eval_err(e, &spath, "arithmetic error"))?;
        let factor = one
            .add(&prod)
            .map_err(|e| map_arith_eval_err(e, &spath, "arithmetic error"))?;
        if factor <= Rational::zero() {
            return Err(fail(
                &spath,
                format!("betting factor {factor} must remain strictly positive"),
            ));
        }
        e_val = e_val
            .mul(&factor)
            .map_err(|e| map_arith_eval_err(e, &spath, "e-process overflow/limit"))?;
        check_rational_bits(&e_val, max_bits, &spath)?;
        parsed_steps.push((lambda, outcome));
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
        .map_err(|e| map_arith_eval_err(e, "proof.payload.alpha", "arithmetic error"))?;
    check_rational_bits(&e_times_alpha, max_bits, "proof.payload.alpha")?;
    if e_times_alpha < one {
        return Err(fail(
            "proof.payload.declared_e_final",
            format!("anytime-valid threshold not met: E_final * alpha = {e_times_alpha} < 1"),
        ));
    }

    // Recompute canonical input/threshold/transcript/replay/deferred evidence bindings.
    let zero_digest = "0".repeat(64);
    let req_digest = |key: &str| -> Result<&str, RuleRejection> {
        let v = req_str(payload, key, path)?;
        if !is_lower_hex_64(v) || v == zero_digest {
            return Err(fail(
                &format!("{path}.{key}"),
                format!("{key} must be a non-zero 64-lowercase-hex BLAKE3 digest"),
            ));
        }
        Ok(v)
    };

    let suite = req_str(payload, "suite", path)?;
    if suite.trim().is_empty() {
        return Err(fail("proof.payload.suite", "suite must be non-empty"));
    }
    let sealed_held_out_digest = req_digest("sealed_held_out_digest")?;
    let paired_inputs_digest = req_digest("paired_inputs_digest")?;
    let held_out_inputs_digest = req_digest("held_out_inputs_digest")?;
    let detector_inputs_digest = req_digest("detector_inputs_digest")?;
    let anchor_bank_digest = req_digest("anchor_bank_digest")?;

    let replay_measured = req_bool(payload, "replay_measured", path)?;
    if !replay_measured {
        return Err(fail(
            "proof.payload.replay_measured",
            "replay_measured must be true; missing replay cannot pass as measured zero",
        ));
    }
    let replay_evidence_digest = req_digest("replay_evidence_digest")?;
    if replay_evidence_digest == missing_replay_evidence_digest() {
        return Err(fail(
            "proof.payload.replay_evidence_digest",
            "replay_evidence_digest matches missing-replay sentinel",
        ));
    }
    let replay_max_abs_diff = req_rational(payload, "replay_max_abs_diff", path)?;
    if replay_max_abs_diff != Rational::zero() {
        return Err(fail(
            "proof.payload.replay_max_abs_diff",
            format!("replay_max_abs_diff ({replay_max_abs_diff}) must equal 0"),
        ));
    }

    let declared_thresholds_digest = req_digest("thresholds_digest")?;
    let expected_thresholds_digest = compute_thresholds_digest(
        &alpha,
        &eps_leak,
        &eps_sym,
        &max_reg,
        &max_edit_dof_ratio,
        max_params_appended,
        params_total,
        params_modified,
        edit_dof,
        params_appended,
        sym_scope,
    );
    if declared_thresholds_digest != expected_thresholds_digest {
        return Err(fail(
            "proof.payload.thresholds_digest",
            format!(
                "thresholds_digest mismatch: declared {declared_thresholds_digest}, expected {expected_thresholds_digest}"
            ),
        ));
    }

    let declared_transcript_digest = req_digest("e_process_transcript_digest")?;
    let expected_transcript_digest =
        compute_e_process_transcript_digest(&alpha, &e_val, &parsed_steps);
    if declared_transcript_digest != expected_transcript_digest {
        return Err(fail(
            "proof.payload.e_process_transcript_digest",
            format!(
                "e_process_transcript_digest mismatch: declared {declared_transcript_digest}, expected {expected_transcript_digest}"
            ),
        ));
    }

    let deferred_arr = required(payload, "deferred_bd_267_flags", path)?
        .as_arr()
        .ok_or_else(|| {
            RuleRejection::new(
                RuleId::SchemaFieldType,
                "proof.payload.deferred_bd_267_flags",
                "deferred_bd_267_flags must be an array of strings",
            )
        })?;
    let expected_deferred = canonical_deferred_bd_267_flags();
    let mut deferred_flags = Vec::with_capacity(deferred_arr.len());
    for (idx, item) in deferred_arr.iter().enumerate() {
        let s = item.as_str().ok_or_else(|| {
            RuleRejection::new(
                RuleId::SchemaFieldType,
                format!("proof.payload.deferred_bd_267_flags[{idx}]"),
                "deferred_bd_267_flags entry must be a string",
            )
        })?;
        deferred_flags.push(s.to_owned());
    }
    if deferred_flags != expected_deferred {
        return Err(fail(
            "proof.payload.deferred_bd_267_flags",
            "deferred_bd_267_flags must preserve all 10 canonical BD-267 not_evaluated flags",
        ));
    }
    let deferred_digest = compute_deferred_flags_digest(&deferred_flags);

    let run_hdr = format!(
        "{parent_id}|{patched_id}|{patch_id}|{suite}|{sealed_held_out_digest}|{expected_thresholds_digest}"
    );
    let expected_stage_receipt = |stage_num: i64| -> String {
        match stage_num {
            1 => compute_stage_interim_receipt(
                1,
                "BD-124",
                true,
                &format!(
                    "{run_hdr}|paired={paired_inputs_digest}|transcript={expected_transcript_digest}"
                ),
            ),
            2 => compute_stage_interim_receipt(
                2,
                "BD-267",
                true,
                &format!(
                    "{run_hdr}|detectors={detector_inputs_digest}|replay_measured={replay_measured}|replay={replay_evidence_digest}|leak={}|ulp={}|sym={}|deferred={deferred_digest}",
                    rat_slash(&anchor_leakage),
                    rat_slash(&ulp_ratio),
                    rat_slash(&symmetry_defect),
                ),
            ),
            3 => compute_stage_interim_receipt(
                3,
                "BD-263",
                true,
                &format!(
                    "{run_hdr}|paired={paired_inputs_digest}|sym={}|dof={edit_dof}/{params_total}|appended={params_appended}",
                    rat_slash(&symmetry_defect),
                ),
            ),
            4 => compute_stage_interim_receipt(
                4,
                "BD-259",
                true,
                &format!(
                    "{run_hdr}|held_out={held_out_inputs_digest}|reg={}",
                    rat_slash(&held_out_reg),
                ),
            ),
            _ => String::new(),
        }
    };

    // Stage provenance verification (1..=5, bound receipts, honest interim labeling, no owner laundering).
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
    let mut stage_tokens_map: BTreeMap<i64, String> = BTreeMap::new();
    let mut interim_stages = 0usize;
    let mut passed_stages = 0usize;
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
        let expected_owner = expected_stage_owner(stage_num).unwrap_or("");
        if owner_bead != expected_owner {
            return Err(fail(
                &format!("{st_path}.owner_bead"),
                format!(
                    "stage {stage_num} requires owner_bead {expected_owner:?}, got {owner_bead:?}"
                ),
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

        if stage_num == 5 {
            if implementation != "owner:UWSP-04" {
                return Err(fail(
                    &format!("{st_path}.implementation"),
                    "stage 5 must carry implementation 'owner:UWSP-04'",
                ));
            }
            if receipt_digest != anchor_bank_digest {
                return Err(fail(
                    &format!("{st_path}.receipt_digest"),
                    format!(
                        "stage 5 receipt_digest ({receipt_digest}) disagrees with anchor_bank_digest ({anchor_bank_digest})"
                    ),
                ));
            }
            continue;
        }

        let expected_interim = expected_stage_receipt(stage_num);
        if implementation == "interim" {
            if receipt_digest != expected_interim {
                return Err(fail(
                    &format!("{st_path}.receipt_digest"),
                    format!(
                        "stage {stage_num} receipt_digest mismatch: declared {receipt_digest}, expected {expected_interim}"
                    ),
                ));
            }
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
            // Refuse relabelling an interim receipt digest (legacy or bound v2) as an owner stage.
            if receipt_digest == legacy_stage_interim_marker(stage_num, owner_bead)
                || receipt_digest == expected_interim
            {
                return Err(fail(
                    &format!("{st_path}.implementation"),
                    "interim stage receipt cannot be relabelled as owner",
                ));
            }
            // A hash alone cannot prove origin; Stages 1..=4 lack verifiable owner stage evidence in v1.
            return Err(fail(
                &format!("{st_path}.implementation"),
                format!(
                    "non-interim stage {stage_num} ({owner_bead}) requires verifiable owner stage evidence; hash alone cannot grant owner status"
                ),
            ));
        } else {
            return Err(fail(
                &format!("{st_path}.implementation"),
                "implementation must be 'interim' or 'owner:<owner_bead>'",
            ));
        }

        stage_tokens_map.insert(
            stage_num,
            format!("{owner_bead}:{implementation}:{passed}:{receipt_digest}"),
        );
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

    let stage_tokens: [String; 4] = [
        stage_tokens_map.remove(&1).unwrap_or_default(),
        stage_tokens_map.remove(&2).unwrap_or_default(),
        stage_tokens_map.remove(&3).unwrap_or_default(),
        stage_tokens_map.remove(&4).unwrap_or_default(),
    ];
    let declared_eval_receipt_digest = req_digest("eval_receipt_digest")?;
    let expected_eval_receipt_digest = compute_eval_receipt_digest(
        parent_id,
        patched_id,
        patch_id,
        suite,
        sealed_held_out_digest,
        &expected_thresholds_digest,
        paired_inputs_digest,
        held_out_inputs_digest,
        detector_inputs_digest,
        replay_measured,
        replay_evidence_digest,
        &expected_transcript_digest,
        true,
        claim_carries_interim,
        &deferred_digest,
        &stage_tokens,
    );
    if declared_eval_receipt_digest != expected_eval_receipt_digest {
        return Err(fail(
            "proof.payload.eval_receipt_digest",
            format!(
                "eval_receipt_digest mismatch: declared {declared_eval_receipt_digest}, expected {expected_eval_receipt_digest}"
            ),
        ));
    }

    // Keep BigInt import actively exercised for exact integer verification.
    let _ = BigInt::from_i64(params_total);

    Ok(AuditSummary {
        lineage_merkle_root: expected_root,
        thresholds_digest: expected_thresholds_digest,
        eval_receipt_digest: expected_eval_receipt_digest,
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

    fn build_sample_payload_with(
        seed: char,
        suite: &str,
        step_count: usize,
        lam: (i64, i64),
        out: (i64, i64),
    ) -> JsonValue {
        let parent = format!("w:{}", seed.to_string().repeat(64));
        let next_ch = if seed == 'a' { 'b' } else { 'e' };
        let patch_ch = if seed == 'a' { 'c' } else { 'f' };
        let patched = format!("w:{}", next_ch.to_string().repeat(64));
        let patch = format!("wp:{}", patch_ch.to_string().repeat(64));
        let root = compute_lineage_merkle_root(&parent, &patched, &patch);
        let alpha = Rational::from_i64_pair(1, 20).unwrap();
        let anchor_leakage = Rational::from_i64_pair(1, 1000).unwrap();
        let eps_leak = Rational::from_i64_pair(1, 100).unwrap();
        let sym_defect = Rational::from_i64_pair(1, 1000).unwrap();
        let eps_sym = Rational::from_i64_pair(1, 100).unwrap();
        let held_out_reg = Rational::from_i64_pair(1, 1000).unwrap();
        let max_reg = Rational::from_i64_pair(1, 200).unwrap();
        let max_dof = Rational::from_i64_pair(1, 10).unwrap();
        let ulp = Rational::from_i64_pair(99, 100).unwrap();
        let lam_r = Rational::from_i64_pair(lam.0, lam.1).unwrap();
        let out_r = Rational::from_i64_pair(out.0, out.1).unwrap();
        let half = Rational::from_i64_pair(1, 2).unwrap();
        let step_factor = Rational::one()
            .add(&lam_r.mul(&out_r.sub(&half).unwrap()).unwrap())
            .unwrap();
        let mut e_final = Rational::one();
        let mut parsed_steps = Vec::with_capacity(step_count);
        let mut steps_json = Vec::with_capacity(step_count);
        for _ in 0..step_count {
            e_final = e_final.mul(&step_factor).unwrap();
            parsed_steps.push((lam_r.clone(), out_r.clone()));
            steps_json.push(JsonValue::Obj(vec![
                ("lambda".to_string(), rational_to_json(&lam_r)),
                ("outcome".to_string(), rational_to_json(&out_r)),
            ]));
        }

        let sealed = blake3::hash_hex(format!("sealed:{seed}:{suite}").as_bytes());
        let paired = blake3::hash_hex(format!("paired:{seed}").as_bytes());
        let held_out = blake3::hash_hex(format!("held_out:{seed}").as_bytes());
        let detectors = blake3::hash_hex(format!("detectors:{seed}").as_bytes());
        let replay = blake3::hash_hex(format!("replay:{seed}").as_bytes());
        let anchor_bank = blake3::hash_hex(format!("bank:{seed}").as_bytes());
        let deferred_flags = canonical_deferred_bd_267_flags();
        let deferred_digest = compute_deferred_flags_digest(&deferred_flags);
        let thresholds_digest = compute_thresholds_digest(
            &alpha,
            &eps_leak,
            &eps_sym,
            &max_reg,
            &max_dof,
            64,
            256,
            16,
            8,
            0,
            "gamma-obs-only",
        );
        let transcript_digest =
            compute_e_process_transcript_digest(&alpha, &e_final, &parsed_steps);
        let run_hdr = format!("{parent}|{patched}|{patch}|{suite}|{sealed}|{thresholds_digest}");
        let s1_rec = compute_stage_interim_receipt(
            1,
            "BD-124",
            true,
            &format!("{run_hdr}|paired={paired}|transcript={transcript_digest}"),
        );
        let s2_rec = compute_stage_interim_receipt(
            2,
            "BD-267",
            true,
            &format!(
                "{run_hdr}|detectors={detectors}|replay_measured=true|replay={replay}|leak={}|ulp={}|sym={}|deferred={deferred_digest}",
                rat_slash(&anchor_leakage),
                rat_slash(&ulp),
                rat_slash(&sym_defect),
            ),
        );
        let s3_rec = compute_stage_interim_receipt(
            3,
            "BD-263",
            true,
            &format!(
                "{run_hdr}|paired={paired}|sym={}|dof=8/256|appended=0",
                rat_slash(&sym_defect),
            ),
        );
        let s4_rec = compute_stage_interim_receipt(
            4,
            "BD-259",
            true,
            &format!(
                "{run_hdr}|held_out={held_out}|reg={}",
                rat_slash(&held_out_reg)
            ),
        );
        let stage_tokens = [
            format!("BD-124:interim:true:{s1_rec}"),
            format!("BD-267:interim:true:{s2_rec}"),
            format!("BD-263:interim:true:{s3_rec}"),
            format!("BD-259:interim:true:{s4_rec}"),
        ];
        let eval_receipt_digest = compute_eval_receipt_digest(
            &parent,
            &patched,
            &patch,
            suite,
            &sealed,
            &thresholds_digest,
            &paired,
            &held_out,
            &detectors,
            true,
            &replay,
            &transcript_digest,
            true,
            true,
            &deferred_digest,
            &stage_tokens,
        );
        let stages = vec![
            (1, "BD-124", "interim", s1_rec),
            (2, "BD-267", "interim", s2_rec),
            (3, "BD-263", "interim", s3_rec),
            (4, "BD-259", "interim", s4_rec),
            (5, "UWSP-04", "owner:UWSP-04", anchor_bank.clone()),
        ]
        .into_iter()
        .map(|(num, owner, imp, receipt)| {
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
            ("alpha".to_string(), rational_to_json(&alpha)),
            (
                "anchor_bank_digest".to_string(),
                JsonValue::Str(anchor_bank),
            ),
            (
                "anchor_leakage".to_string(),
                rational_to_json(&anchor_leakage),
            ),
            ("claim_carries_interim".to_string(), JsonValue::Bool(true)),
            ("declared_e_final".to_string(), rational_to_json(&e_final)),
            (
                "deferred_bd_267_flags".to_string(),
                JsonValue::Arr(deferred_flags.into_iter().map(JsonValue::Str).collect()),
            ),
            (
                "detector_inputs_digest".to_string(),
                JsonValue::Str(detectors),
            ),
            ("e_process_steps".to_string(), JsonValue::Arr(steps_json)),
            (
                "e_process_transcript_digest".to_string(),
                JsonValue::Str(transcript_digest),
            ),
            ("edit_dof".to_string(), JsonValue::Int(8)),
            ("eps_leak".to_string(), rational_to_json(&eps_leak)),
            ("eps_sym".to_string(), rational_to_json(&eps_sym)),
            (
                "eval_receipt_digest".to_string(),
                JsonValue::Str(eval_receipt_digest),
            ),
            (
                "held_out_inputs_digest".to_string(),
                JsonValue::Str(held_out),
            ),
            (
                "held_out_regression".to_string(),
                rational_to_json(&held_out_reg),
            ),
            ("lineage_merkle_root".to_string(), JsonValue::Str(root)),
            ("max_edit_dof_ratio".to_string(), rational_to_json(&max_dof)),
            ("max_params_appended".to_string(), JsonValue::Int(64)),
            ("max_regression".to_string(), rational_to_json(&max_reg)),
            ("paired_inputs_digest".to_string(), JsonValue::Str(paired)),
            ("params_appended".to_string(), JsonValue::Int(0)),
            ("params_modified".to_string(), JsonValue::Int(16)),
            ("params_total".to_string(), JsonValue::Int(256)),
            ("parent_weight_id".to_string(), JsonValue::Str(parent)),
            ("patch_id".to_string(), JsonValue::Str(patch)),
            ("patched_weight_id".to_string(), JsonValue::Str(patched)),
            ("replay_evidence_digest".to_string(), JsonValue::Str(replay)),
            (
                "replay_max_abs_diff".to_string(),
                rational_to_json(&Rational::zero()),
            ),
            ("replay_measured".to_string(), JsonValue::Bool(true)),
            (
                "schema".to_string(),
                JsonValue::Str(PAYLOAD_SCHEMA.to_string()),
            ),
            ("sealed_held_out_digest".to_string(), JsonValue::Str(sealed)),
            ("stages".to_string(), JsonValue::Arr(stages)),
            ("suite".to_string(), JsonValue::Str(suite.to_string())),
            ("symmetry_defect".to_string(), rational_to_json(&sym_defect)),
            (
                "symmetry_group_scope".to_string(),
                JsonValue::Str("gamma-obs-only".to_string()),
            ),
            (
                "thresholds_digest".to_string(),
                JsonValue::Str(thresholds_digest),
            ),
            ("ulp_fidelity_ratio".to_string(), rational_to_json(&ulp)),
        ])
    }

    fn sample_payload() -> JsonValue {
        build_sample_payload_with('a', "split-mu", 10, (4, 5), (1, 1))
    }

    fn set_field(obj: &mut JsonValue, key: &str, value: JsonValue) {
        if let JsonValue::Obj(entries) = obj {
            for (k, v) in entries.iter_mut() {
                if k == key {
                    *v = value;
                    return;
                }
            }
        }
        panic!("field {key} not found in payload");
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
    fn fixed_stake_fourteen_accepts_and_thirteen_rejects_at_threshold_twenty() {
        // Exact hand case: d = y - 1/2 = 1/2 (outcome = 1/1), stake lambda = 1/2, factor = 5/4.
        // (5/4)^14 = 6103515625 / 268435456 > 20; (5/4)^13 = 1220703125 / 67108864 < 20.
        let p14 = build_sample_payload_with('a', "fixed-stake-hand-case", 14, (1, 2), (1, 1));
        let s14 = verify_payload(&p14, &COMPILED_LIMITS).expect("(5/4)^14 must exceed 20");
        assert_eq!(s14.steps_checked, 14);
        assert_eq!(s14.e_final.num().to_string(), "6103515625");
        assert_eq!(s14.e_final.den().to_string(), "268435456");

        let p13 = build_sample_payload_with('a', "fixed-stake-hand-case", 13, (1, 2), (1, 1));
        let err13 = verify_payload(&p13, &COMPILED_LIMITS).expect_err("(5/4)^13 must reject < 20");
        assert_eq!(err13.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err13.path, "proof.payload.declared_e_final");
    }

    #[test]
    fn tampered_e_final_rejects() {
        let mut p = sample_payload();
        set_field(
            &mut p,
            "declared_e_final",
            JsonValue::Arr(vec![
                JsonValue::Str("21".to_string()),
                JsonValue::Str("1".to_string()),
            ]),
        );
        let err = verify_payload(&p, &COMPILED_LIMITS).expect_err("tampered E_final must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err.path, "proof.payload.declared_e_final");
    }

    #[test]
    fn relabelling_interim_stage_as_owner_rejects_even_with_fresh_hash() {
        // Case 1: keeping interim receipt digest while relabelling to owner:BD-267.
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
        assert_eq!(err.path, "proof.payload.stages[1].implementation");

        // Case 2: substituting a brand new arbitrary digest under owner:BD-267 must STILL reject.
        if let JsonValue::Obj(entries) = &mut p {
            for (k, v) in entries.iter_mut() {
                if k == "stages"
                    && let JsonValue::Arr(stages) = v
                    && let JsonValue::Obj(st) = &mut stages[1]
                {
                    for (sk, sv) in st.iter_mut() {
                        if sk == "receipt_digest" {
                            *sv = JsonValue::Str("9".repeat(64));
                        }
                    }
                }
            }
        }
        let err2 = verify_payload(&p, &COMPILED_LIMITS)
            .expect_err("non-interim owner stage without owner evidence must reject");
        assert_eq!(err2.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err2.path, "proof.payload.stages[1].implementation");
    }

    #[test]
    fn cross_run_swapped_stage_sealed_holdout_replay_and_missing_replay_reject() {
        let pa = build_sample_payload_with('a', "split-mu", 10, (4, 5), (1, 1));
        let pb = build_sample_payload_with('d', "split-mu", 10, (4, 5), (1, 1));
        verify_payload(&pa, &COMPILED_LIMITS).expect("payload A accepts");
        verify_payload(&pb, &COMPILED_LIMITS).expect("payload B accepts");

        // 1. Cross Stage 2 receipt from B into A.
        let mut cross_stage = pa.clone();
        let b_stage2 = pb.get("stages").and_then(JsonValue::as_arr).unwrap()[1].clone();
        if let JsonValue::Obj(entries) = &mut cross_stage {
            for (k, v) in entries.iter_mut() {
                if k == "stages"
                    && let JsonValue::Arr(stages) = v
                {
                    stages[1] = b_stage2.clone();
                }
            }
        }
        let err_s = verify_payload(&cross_stage, &COMPILED_LIMITS)
            .expect_err("crossed stage 2 receipt must reject");
        assert_eq!(err_s.path, "proof.payload.stages[1].receipt_digest");

        // 2. Cross sealed_held_out_digest from B into A (fixed suite name).
        let mut cross_sealed = pa.clone();
        let b_sealed = pb
            .get("sealed_held_out_digest")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        set_field(
            &mut cross_sealed,
            "sealed_held_out_digest",
            JsonValue::Str(b_sealed),
        );
        let err_seal = verify_payload(&cross_sealed, &COMPILED_LIMITS)
            .expect_err("swapped sealed digest must reject");
        assert_eq!(err_seal.path, "proof.payload.stages[0].receipt_digest");

        // 3. Cross held_out_inputs_digest from B into A (fixed suite name + sealed digest).
        let mut cross_ho = pa.clone();
        let b_ho = pb
            .get("held_out_inputs_digest")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        set_field(
            &mut cross_ho,
            "held_out_inputs_digest",
            JsonValue::Str(b_ho),
        );
        let err_ho = verify_payload(&cross_ho, &COMPILED_LIMITS)
            .expect_err("swapped holdout digest must reject");
        assert_eq!(err_ho.path, "proof.payload.stages[3].receipt_digest");

        // 4. Changed replay_evidence_digest (changed replay probe).
        let mut bad_replay = pa.clone();
        let b_rep = pb
            .get("replay_evidence_digest")
            .and_then(JsonValue::as_str)
            .unwrap()
            .to_string();
        set_field(
            &mut bad_replay,
            "replay_evidence_digest",
            JsonValue::Str(b_rep),
        );
        let err_rep = verify_payload(&bad_replay, &COMPILED_LIMITS)
            .expect_err("changed replay digest must reject");
        assert_eq!(err_rep.path, "proof.payload.stages[1].receipt_digest");

        // 5. Missing replay (replay_measured=false AND missing sentinel digest).
        let mut unmeasured = pa.clone();
        set_field(&mut unmeasured, "replay_measured", JsonValue::Bool(false));
        let err_unm = verify_payload(&unmeasured, &COMPILED_LIMITS)
            .expect_err("unmeasured replay must reject");
        assert_eq!(err_unm.path, "proof.payload.replay_measured");

        let mut sentinel = pa.clone();
        set_field(
            &mut sentinel,
            "replay_evidence_digest",
            JsonValue::Str(missing_replay_evidence_digest()),
        );
        let err_sent = verify_payload(&sentinel, &COMPILED_LIMITS)
            .expect_err("missing-replay sentinel digest must reject");
        assert_eq!(err_sent.path, "proof.payload.replay_evidence_digest");

        // 6. Stage 5 anchor_bank_digest mismatch.
        let mut bad_bank = pa.clone();
        set_field(
            &mut bad_bank,
            "anchor_bank_digest",
            JsonValue::Str("7".repeat(64)),
        );
        let err_bank = verify_payload(&bad_bank, &COMPILED_LIMITS)
            .expect_err("stage 5 anchor_bank_digest mismatch must reject");
        assert_eq!(err_bank.path, "proof.payload.stages[4].receipt_digest");

        // 7. Missing deferred BD-267 flag.
        let mut bad_flags = pa.clone();
        let mut fewer = canonical_deferred_bd_267_flags();
        fewer.pop();
        set_field(
            &mut bad_flags,
            "deferred_bd_267_flags",
            JsonValue::Arr(fewer.into_iter().map(JsonValue::Str).collect()),
        );
        let err_flags = verify_payload(&bad_flags, &COMPILED_LIMITS)
            .expect_err("missing deferred flag must reject");
        assert_eq!(err_flags.path, "proof.payload.deferred_bd_267_flags");
    }

    #[test]
    fn low_ulp_fidelity_rejects() {
        let mut p = sample_payload();
        set_field(
            &mut p,
            "ulp_fidelity_ratio",
            JsonValue::Arr(vec![
                JsonValue::Str("49".to_string()),
                JsonValue::Str("100".to_string()),
            ]),
        );
        let err = verify_payload(&p, &COMPILED_LIMITS).expect_err("ulp < 1/2 must reject");
        assert_eq!(err.rule, RuleId::WeightPatchAuditCheckFailed);
        assert_eq!(err.path, "proof.payload.ulp_fidelity_ratio");
    }

    #[test]
    fn verify_payload_enforces_caller_limits_with_limits_exceeded_rule() {
        let p = sample_payload();

        // Tight max_bigint_bits must reject with RuleId::LimitsExceeded, not NumRationalForm.
        let tight_bits = Limits {
            max_bigint_bits: 4,
            ..COMPILED_LIMITS
        };
        let err_bits = verify_payload(&p, &tight_bits)
            .expect_err("tight max_bigint_bits must reject sample payload");
        assert_eq!(err_bits.rule, RuleId::LimitsExceeded);
        assert_eq!(err_bits.refusal, None);

        // Tight max_numeric_entries must reject with RuleId::LimitsExceeded.
        let tight_entries = Limits {
            max_numeric_entries: 16,
            ..COMPILED_LIMITS
        };
        let err_entries = verify_payload(&p, &tight_entries)
            .expect_err("tight max_numeric_entries must reject sample payload");
        assert_eq!(err_entries.rule, RuleId::LimitsExceeded);
        assert_eq!(err_entries.refusal, None);
    }
}
