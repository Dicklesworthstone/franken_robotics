//! Independent std-only checker for `weight-patch-audit` v1 bundles (`UWSP-04`).

use std::collections::{BTreeMap, BTreeSet};

use super::common::{
    closed as closed_with, ensure, rational_pair_json, rej, rejected, req_arr, req_bool, req_int,
    req_str, required_named, str_at,
};
use crate::bigint::{ArithError, BigInt};
use crate::blake3;
use crate::interval::Interval;
use crate::json::{JsonValue, parse_canonical};
use crate::kinds::registry::{CheckOutcome, CheckVerdict, Checker};
use crate::kinds::rules::RuleId;
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;
use crate::schema::{Bundle, RuleRejection, is_blake3_hex};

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

const UNKNOWN_MSG: &str = "field is outside the weight-patch-audit v1 profile";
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
            Err(e) => rejected(e).verdict,
        }
    }

    fn check_bundle(&self, bundle: &Bundle, limits: &Limits) -> CheckOutcome {
        match bind_statement(bundle, limits)
            .and_then(|()| verify_payload(&bundle.proof.payload, limits))
        {
            Ok(s) => CheckOutcome {
                verdict: CheckVerdict::Accept,
                path: "proof.payload".into(),
                recomputed_values: Some(JsonValue::Obj(vec![
                    ("e_final".into(), rational_pair_json(&s.e_final)),
                    (
                        "edit_dof_ratio".into(),
                        rational_pair_json(&s.edit_dof_ratio),
                    ),
                    (
                        "eval_receipt_digest".into(),
                        JsonValue::Str(s.eval_receipt_digest),
                    ),
                    (
                        "interim_stages".into(),
                        JsonValue::Int(s.interim_stages as i64),
                    ),
                    (
                        "lineage_merkle_root".into(),
                        JsonValue::Str(s.lineage_merkle_root),
                    ),
                    (
                        "passed_stages".into(),
                        JsonValue::Int(s.passed_stages as i64),
                    ),
                    (
                        "steps_checked".into(),
                        JsonValue::Int(s.steps_checked as i64),
                    ),
                    (
                        "thresholds_digest".into(),
                        JsonValue::Str(s.thresholds_digest),
                    ),
                ])),
            },
            Err(e) => rejected(e),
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

pub fn canonical_deferred_bd_267_flags() -> Vec<String> {
    BD_267_DEFERRED_DETECTORS
        .iter()
        .map(|f| format!("{f}: not_evaluated (requires eval.detect / BD-267)"))
        .collect()
}

pub fn missing_replay_evidence_digest() -> String {
    domain_hash_hex("frob.wsp.replay.missing/1", b"missing")
}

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

pub fn compute_e_process_transcript_digest(
    alpha: &Rational,
    e_final: &Rational,
    steps: &[(Rational, Rational)],
) -> String {
    let mut pre = format!(
        "{}|{}|{}|",
        rat_slash(alpha),
        rat_slash(e_final),
        steps.len()
    );
    for (idx, (lam, out)) in steps.iter().enumerate() {
        if idx > 0 {
            pre.push(',');
        }
        pre.push_str(&format!("{}:{}", rat_slash(lam), rat_slash(out)));
    }
    domain_hash_hex("frob.wsp.e_process/1", pre.as_bytes())
}

pub fn compute_deferred_flags_digest(flags: &[String]) -> String {
    domain_hash_hex("frob.wsp.deferred/1", flags.join("\n").as_bytes())
}

pub fn compute_stage_interim_receipt(
    stage_num: i64,
    owner_bead: &str,
    passed: bool,
    detail_binding: &str,
) -> String {
    domain_hash_hex(
        "frob.wsp.stage.interim/2",
        format!(
            "stage={stage_num}|owner={owner_bead}|mode=interim|passed={passed}|{detail_binding}"
        )
        .as_bytes(),
    )
}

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
    let pre = format!(
        "parent={parent_weight_id}|patched={patched_weight_id}|patch={patch_id}|suite={suite}|sealed={sealed_held_out_digest}|thresholds={thresholds_digest}|paired={paired_inputs_digest}|held_out={held_out_inputs_digest}|detectors={detector_inputs_digest}|replay_measured={replay_measured}|replay={replay_evidence_digest}|transcript={e_process_transcript_digest}|passed={passed}|interim={interim}|deferred={deferred_digest}|s1={}|s2={}|s3={}|s4={}",
        stage_tokens[0], stage_tokens[1], stage_tokens[2], stage_tokens[3]
    );
    domain_hash_hex("frob.wsp.eval_receipt/1", pre.as_bytes())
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

fn fail(path: &str, msg: impl Into<String>) -> RuleRejection {
    rej(RuleId::WeightPatchAuditCheckFailed, path, msg)
}

fn closed(value: &JsonValue, keys: &[&str], path: &str) -> Result<(), RuleRejection> {
    closed_with(value, keys, path, UNKNOWN_MSG)
}

fn map_arith_parse_err(e: ArithError, path: &str) -> RuleRejection {
    match e {
        ArithError::LimitsExceeded { .. } => rej(RuleId::LimitsExceeded, path, e.to_string()),
        other => rej(
            RuleId::NumRationalForm,
            path,
            format!("invalid reduced rational: {other}"),
        ),
    }
}

fn map_arith_eval_err(e: ArithError, path: &str, ctx: &str) -> RuleRejection {
    match e {
        ArithError::LimitsExceeded { .. } => rej(RuleId::LimitsExceeded, path, e.to_string()),
        other => fail(path, format!("{ctx}: {other}")),
    }
}

fn check_rational_bits(r: &Rational, max_bits: usize, path: &str) -> Result<(), RuleRejection> {
    r.num()
        .check_limit(max_bits)
        .map_err(|e| map_arith_eval_err(e, path, "arithmetic limit"))?;
    r.den()
        .check_limit(max_bits)
        .map_err(|e| map_arith_eval_err(e, path, "arithmetic limit"))
}

fn req_rational(
    value: &JsonValue,
    key: &str,
    path: &str,
    max_bits: usize,
) -> Result<Rational, RuleRejection> {
    let fp = format!("{path}.{key}");
    let items = required_named(value, key, &fp)?.as_arr().ok_or_else(|| {
        rej(
            RuleId::NumRationalForm,
            &fp,
            "rational must be a 2-element [\"p\", \"q\"] array",
        )
    })?;
    ensure!(items.len() == 2 => NumRationalForm, &fp, "rational array must have exactly 2 elements");
    let ps = items[0]
        .as_str()
        .ok_or_else(|| rej(RuleId::NumRationalForm, &fp, "numerator must be a string"))?;
    let qs = items[1]
        .as_str()
        .ok_or_else(|| rej(RuleId::NumRationalForm, &fp, "denominator must be a string"))?;
    let p =
        BigInt::parse_strict_with_limit(ps, max_bits).map_err(|e| map_arith_parse_err(e, &fp))?;
    let q =
        BigInt::parse_strict_with_limit(qs, max_bits).map_err(|e| map_arith_parse_err(e, &fp))?;
    ensure!(q.is_positive() => NumRationalForm, &fp,
        format!("invalid reduced rational: denominator must be positive, got {qs:?}"));
    let g = p.gcd(&q).map_err(|e| map_arith_parse_err(e, &fp))?;
    ensure!(g.is_one() => NumRationalForm, &fp,
        format!("invalid reduced rational: {ps}/{qs} is not reduced (gcd = {g})"));
    Rational::new(p, q).map_err(|e| map_arith_parse_err(e, &fp))
}

fn is_prefixed_id(s: &str, prefix: &str) -> bool {
    s.strip_prefix(prefix).is_some_and(is_blake3_hex)
}

fn check_outward_upper(
    val: &Rational,
    cap: &Rational,
    path: &str,
    name: &str,
    cap_name: &str,
) -> Result<(), RuleRejection> {
    ensure!(*val >= Rational::zero() && *cap >= Rational::zero() => WeightPatchAuditCheckFailed, path,
        format!("{name} and {cap_name} must be >= 0"));
    let hi = Interval::from_rational(val, INTERVAL_PREC)
        .and_then(|iv| iv.hi_rational())
        .map_err(|e| map_arith_eval_err(e, path, "interval error"))?;
    ensure!(hi <= *cap => WeightPatchAuditCheckFailed, path,
        format!("outward-rounded {name} upper bound ({hi}) exceeds {cap_name} ({cap})"));
    Ok(())
}

fn bind_statement(bundle: &Bundle, limits: &Limits) -> Result<(), RuleRejection> {
    ensure!(bundle.claim.kind == "qualification-receipt" => KindOutOfScope, "claim.kind",
        "weight-patch-audit v1 requires claim.kind == 'qualification-receipt'");
    ensure!(bundle.claim.quantifiers.is_empty() => KindOutOfScope, "claim.quantifiers",
        "weight-patch-audit v1 requires an empty quantifier prefix");
    ensure!(bundle.claim.cost_bounds.is_none() => KindOutOfScope, "claim.cost_bounds",
        "weight-patch-audit v1 does not check cost_bounds");
    ensure!(bundle.claim.unresolved_mass.is_none() => KindOutOfScope, "claim.unresolved_mass",
        "weight-patch-audit v1 does not check unresolved_mass");
    ensure!(bundle.lineage.alpha_spend.is_empty() => KindOutOfScope, "lineage.alpha_spend",
        "weight-patch-audit v1 does not permit lineage.alpha_spend");
    ensure!(bundle.proof.side_conditions.is_empty() => SideConditionRejected, "proof.side_conditions",
        "weight-patch-audit v1 does not permit unverified side_conditions");
    ensure!(bundle.proof.required_side_conditions.is_empty() => SideConditionRejected,
        "proof.required_side_conditions",
        "weight-patch-audit v1 does not permit required_side_conditions");
    ensure!(bundle.proof.equations_dag.is_none() => KindOutOfScope, "proof.equations_dag",
        "weight-patch-audit v1 does not permit proof.equations_dag");
    ensure!(bundle.proof.primitive_equations.len() == 1 && bundle.proof.primitive_equations[0] == PRIMITIVE_EQUATION =>
        SideConditionRejected, "proof.primitive_equations",
        format!("expected the single primitive equation '{PRIMITIVE_EQUATION}'"));
    let query = parse_canonical(bundle.query.bytes.as_bytes(), limits)
        .map_err(|e| rej(RuleId::QueryMismatch, "query.bytes", e.to_string()))?;
    let payload = &bundle.proof.payload;
    let payload_interim = payload
        .get("claim_carries_interim")
        .and_then(JsonValue::as_bool)
        .unwrap_or(false);
    ensure!(query.get("interim").and_then(JsonValue::as_bool) == Some(payload_interim) =>
        WeightPatchAuditCheckFailed, "query.bytes",
        "query interim binding disagrees with payload claim_carries_interim");
    for field in [
        "parent_weight_id",
        "patched_weight_id",
        "patch_id",
        "suite",
        "sealed_held_out_digest",
        "eval_receipt_digest",
    ] {
        let qv = str_at(&query, field);
        ensure!(qv.is_some() && qv == str_at(payload, field) => QueryMismatch,
            format!("query.bytes.{field}"), format!("query {field} disagrees with proof payload"));
    }
    let expected_model = format!("wsp:{}", str_at(payload, "suite").unwrap_or(""));
    ensure!(bundle.plant.model == expected_model => QueryMismatch, "plant.model",
        format!("plant.model ({:?}) disagrees with suite ({expected_model:?})", bundle.plant.model));
    let pc_w = query
        .get("policy_class")
        .and_then(|pc| str_at(pc, "weight_id"));
    ensure!(pc_w.is_some() && pc_w == str_at(payload, "patched_weight_id") => QueryMismatch,
        "query.bytes.policy_class.weight_id",
        "query policy_class.weight_id disagrees with proof payload patched_weight_id");
    Ok(())
}

pub fn verify_payload(payload: &JsonValue, limits: &Limits) -> Result<AuditSummary, RuleRejection> {
    let path = "proof.payload";
    let max_bits = limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits);
    closed(payload, PAYLOAD_KEYS, path)?;

    let schema = req_str(payload, "schema", path)?;
    ensure!(schema == PAYLOAD_SCHEMA => WeightPatchAuditCheckFailed, "proof.payload.schema",
        format!("expected schema {PAYLOAD_SCHEMA:?}, got {schema:?}"));
    let parent_id = req_str(payload, "parent_weight_id", path)?;
    let patched_id = req_str(payload, "patched_weight_id", path)?;
    let patch_id = req_str(payload, "patch_id", path)?;
    for (val, pfx, key) in [
        (parent_id, "w:", "parent_weight_id"),
        (patched_id, "w:", "patched_weight_id"),
        (patch_id, "wp:", "patch_id"),
    ] {
        ensure!(is_prefixed_id(val, pfx) => WeightPatchAuditCheckFailed, format!("{path}.{key}"),
            format!("{key} must be {pfx}<64-lowercase-hex>"));
    }
    ensure!(parent_id != patched_id => WeightPatchAuditCheckFailed, "proof.payload.patched_weight_id",
        "patched_weight_id must differ from parent_weight_id");
    let declared_root = req_str(payload, "lineage_merkle_root", path)?;
    let expected_root = compute_lineage_merkle_root(parent_id, patched_id, patch_id);
    ensure!(declared_root == expected_root => WeightPatchAuditCheckFailed, "proof.payload.lineage_merkle_root",
        format!("lineage Merkle root mismatch: declared {declared_root}, expected {expected_root}"));

    let params_total = req_int(payload, "params_total", path)?;
    let params_modified = req_int(payload, "params_modified", path)?;
    let edit_dof = req_int(payload, "edit_dof", path)?;
    let params_appended = req_int(payload, "params_appended", path)?;
    let max_params_appended = req_int(payload, "max_params_appended", path)?;
    ensure!(params_total > 0 => WeightPatchAuditCheckFailed, "proof.payload.params_total",
        "params_total must be > 0");
    ensure!(params_modified >= 0 && edit_dof >= 0 && params_appended >= 0 && max_params_appended >= 0 =>
        WeightPatchAuditCheckFailed, "proof.payload.edit_dof", "parameter counts must be non-negative");
    ensure!(params_appended <= max_params_appended => WeightPatchAuditCheckFailed,
        "proof.payload.params_appended",
        format!("params_appended ({params_appended}) exceeds max_params_appended ({max_params_appended})"));
    let edit_dof_ratio = Rational::from_i64_pair(edit_dof, params_total)
        .map_err(|e| map_arith_eval_err(e, "proof.payload.edit_dof", "rational error"))?;
    check_rational_bits(&edit_dof_ratio, max_bits, "proof.payload.edit_dof")?;
    let max_edit_dof_ratio = req_rational(payload, "max_edit_dof_ratio", path, max_bits)?;
    ensure!(max_edit_dof_ratio > Rational::zero() => WeightPatchAuditCheckFailed,
        "proof.payload.max_edit_dof_ratio", "max_edit_dof_ratio must be > 0");
    ensure!(edit_dof_ratio <= max_edit_dof_ratio => WeightPatchAuditCheckFailed, "proof.payload.edit_dof",
        format!("edit_dof_ratio ({edit_dof_ratio}) exceeds max_edit_dof_ratio ({max_edit_dof_ratio})"));

    let anchor_leakage = req_rational(payload, "anchor_leakage", path, max_bits)?;
    let eps_leak = req_rational(payload, "eps_leak", path, max_bits)?;
    check_outward_upper(
        &anchor_leakage,
        &eps_leak,
        "proof.payload.anchor_leakage",
        "anchor_leakage",
        "eps_leak",
    )?;

    let sym_scope = req_str(payload, "symmetry_group_scope", path)?;
    ensure!(sym_scope == "gamma-obs-only" => WeightPatchAuditCheckFailed,
        "proof.payload.symmetry_group_scope", "symmetry_group_scope must be 'gamma-obs-only'");
    let symmetry_defect = req_rational(payload, "symmetry_defect", path, max_bits)?;
    let eps_sym = req_rational(payload, "eps_sym", path, max_bits)?;
    check_outward_upper(
        &symmetry_defect,
        &eps_sym,
        "proof.payload.symmetry_defect",
        "symmetry_defect",
        "eps_sym",
    )?;

    let ulp_ratio = req_rational(payload, "ulp_fidelity_ratio", path, max_bits)?;
    let ulp_lo = Interval::from_rational(&ulp_ratio, INTERVAL_PREC)
        .and_then(|iv| iv.lo_rational())
        .map_err(|e| map_arith_eval_err(e, "proof.payload.ulp_fidelity_ratio", "interval error"))?;
    let half = Rational::from_i64_pair(1, 2).expect("1/2 is valid");
    ensure!(ulp_lo >= half => WeightPatchAuditCheckFailed, "proof.payload.ulp_fidelity_ratio",
        format!("outward-rounded ulp_fidelity_ratio lower bound ({ulp_lo}) is below 1/2"));

    let held_out_reg = req_rational(payload, "held_out_regression", path, max_bits)?;
    let max_reg = req_rational(payload, "max_regression", path, max_bits)?;
    ensure!(held_out_reg >= Rational::zero() && max_reg >= Rational::zero() =>
        WeightPatchAuditCheckFailed, "proof.payload.held_out_regression",
        "held_out_regression and max_regression must be >= 0");
    ensure!(held_out_reg <= max_reg => WeightPatchAuditCheckFailed, "proof.payload.held_out_regression",
        format!("held_out_regression ({held_out_reg}) exceeds max_regression ({max_reg})"));

    let alpha = req_rational(payload, "alpha", path, max_bits)?;
    let one = Rational::one();
    ensure!(alpha > Rational::zero() && alpha <= one => WeightPatchAuditCheckFailed,
        "proof.payload.alpha", "alpha must lie in (0, 1]");
    let declared_e_final = req_rational(payload, "declared_e_final", path, max_bits)?;
    let steps = req_arr(
        required_named(payload, "e_process_steps", "proof.payload.e_process_steps")?,
        "proof.payload.e_process_steps",
    )?;
    ensure!(!steps.is_empty() => WeightPatchAuditCheckFailed, "proof.payload.e_process_steps",
        "e_process_steps must be non-empty");
    ensure!(steps.len() <= MAX_E_PROCESS_STEPS => LimitsExceeded, "proof.payload.e_process_steps",
        format!("e_process_steps exceeds maximum ({MAX_E_PROCESS_STEPS})"));
    let numeric_entries = 15usize.saturating_add(steps.len().saturating_mul(2));
    ensure!(numeric_entries <= limits.max_numeric_entries => LimitsExceeded,
        "proof.payload.e_process_steps",
        format!("payload numeric entries ({numeric_entries}) exceed max_numeric_entries ({})", limits.max_numeric_entries));

    let (mut e_val, mut parsed_steps) = (Rational::one(), Vec::with_capacity(steps.len()));
    for (idx, step) in steps.iter().enumerate() {
        let sp = format!("proof.payload.e_process_steps[{idx}]");
        closed(step, STEP_KEYS, &sp)?;
        let lam = req_rational(step, "lambda", &sp, max_bits)?;
        let out = req_rational(step, "outcome", &sp, max_bits)?;
        ensure!(lam >= Rational::zero() && lam <= one => WeightPatchAuditCheckFailed, format!("{sp}.lambda"),
            "betting fraction lambda must lie in [0, 1] for one-sided superiority null H0: E[y] <= 1/2");
        ensure!(out >= Rational::zero() && out <= one => WeightPatchAuditCheckFailed, format!("{sp}.outcome"),
            "paired outcome must lie in [0, 1]");
        let factor = out
            .sub(&half)
            .and_then(|c| lam.mul(&c))
            .and_then(|p| one.add(&p))
            .map_err(|e| map_arith_eval_err(e, &sp, "arithmetic error"))?;
        ensure!(factor > Rational::zero() => WeightPatchAuditCheckFailed, &sp,
            format!("betting factor {factor} must remain strictly positive"));
        e_val = e_val
            .mul(&factor)
            .map_err(|e| map_arith_eval_err(e, &sp, "e-process overflow/limit"))?;
        check_rational_bits(&e_val, max_bits, &sp)?;
        parsed_steps.push((lam, out));
    }
    ensure!(e_val == declared_e_final => WeightPatchAuditCheckFailed, "proof.payload.declared_e_final",
        format!("recomputed E_final ({e_val}) disagrees with declared_e_final ({declared_e_final})"));
    let e_times_alpha = e_val
        .mul(&alpha)
        .map_err(|e| map_arith_eval_err(e, "proof.payload.alpha", "arithmetic error"))?;
    check_rational_bits(&e_times_alpha, max_bits, "proof.payload.alpha")?;
    ensure!(e_times_alpha >= one => WeightPatchAuditCheckFailed, "proof.payload.declared_e_final",
        format!("anytime-valid threshold not met: E_final * alpha = {e_times_alpha} < 1"));

    let zero_digest = "0".repeat(64);
    let req_digest = |key: &str| -> Result<&str, RuleRejection> {
        let v = req_str(payload, key, path)?;
        ensure!(is_blake3_hex(v) && v != zero_digest => WeightPatchAuditCheckFailed,
            format!("{path}.{key}"), format!("{key} must be a non-zero 64-lowercase-hex BLAKE3 digest"));
        Ok(v)
    };

    let suite = req_str(payload, "suite", path)?;
    ensure!(!suite.trim().is_empty() => WeightPatchAuditCheckFailed, "proof.payload.suite",
        "suite must be non-empty");
    let sealed_held_out_digest = req_digest("sealed_held_out_digest")?;
    let paired_inputs_digest = req_digest("paired_inputs_digest")?;
    let held_out_inputs_digest = req_digest("held_out_inputs_digest")?;
    let detector_inputs_digest = req_digest("detector_inputs_digest")?;
    let anchor_bank_digest = req_digest("anchor_bank_digest")?;

    let replay_measured = req_bool(payload, "replay_measured", path)?;
    ensure!(replay_measured => WeightPatchAuditCheckFailed, "proof.payload.replay_measured",
        "replay_measured must be true; missing replay cannot pass as measured zero");
    let replay_evidence_digest = req_digest("replay_evidence_digest")?;
    ensure!(replay_evidence_digest != missing_replay_evidence_digest() => WeightPatchAuditCheckFailed,
        "proof.payload.replay_evidence_digest", "replay_evidence_digest matches missing-replay sentinel");
    let replay_max_abs_diff = req_rational(payload, "replay_max_abs_diff", path, max_bits)?;
    ensure!(replay_max_abs_diff == Rational::zero() => WeightPatchAuditCheckFailed,
        "proof.payload.replay_max_abs_diff", format!("replay_max_abs_diff ({replay_max_abs_diff}) must equal 0"));

    let declared_thresholds = req_digest("thresholds_digest")?;
    let expected_thresholds = compute_thresholds_digest(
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
    ensure!(declared_thresholds == expected_thresholds => WeightPatchAuditCheckFailed,
        "proof.payload.thresholds_digest",
        format!("thresholds_digest mismatch: declared {declared_thresholds}, expected {expected_thresholds}"));

    let declared_transcript = req_digest("e_process_transcript_digest")?;
    let expected_transcript = compute_e_process_transcript_digest(&alpha, &e_val, &parsed_steps);
    ensure!(declared_transcript == expected_transcript => WeightPatchAuditCheckFailed,
        "proof.payload.e_process_transcript_digest",
        format!("e_process_transcript_digest mismatch: declared {declared_transcript}, expected {expected_transcript}"));

    let deferred_arr = req_arr(
        required_named(
            payload,
            "deferred_bd_267_flags",
            "proof.payload.deferred_bd_267_flags",
        )?,
        "proof.payload.deferred_bd_267_flags",
    )?;
    let deferred_flags = deferred_arr
        .iter()
        .enumerate()
        .map(|(idx, item)| {
            item.as_str().map(str::to_owned).ok_or_else(|| {
                rej(
                    RuleId::SchemaFieldType,
                    format!("proof.payload.deferred_bd_267_flags[{idx}]"),
                    "deferred_bd_267_flags entry must be a string",
                )
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    ensure!(deferred_flags == canonical_deferred_bd_267_flags() => WeightPatchAuditCheckFailed,
        "proof.payload.deferred_bd_267_flags",
        "deferred_bd_267_flags must preserve all 10 canonical BD-267 not_evaluated flags");
    let deferred_digest = compute_deferred_flags_digest(&deferred_flags);

    let run_hdr = format!(
        "{parent_id}|{patched_id}|{patch_id}|{suite}|{sealed_held_out_digest}|{expected_thresholds}"
    );
    let expected_stage_receipt = |n: i64| -> String {
        match n {
            1 => compute_stage_interim_receipt(
                1,
                "BD-124",
                true,
                &format!(
                    "{run_hdr}|paired={paired_inputs_digest}|transcript={expected_transcript}"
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
                    rat_slash(&symmetry_defect)
                ),
            ),
            4 => compute_stage_interim_receipt(
                4,
                "BD-259",
                true,
                &format!(
                    "{run_hdr}|held_out={held_out_inputs_digest}|reg={}",
                    rat_slash(&held_out_reg)
                ),
            ),
            _ => String::new(),
        }
    };

    let stages = req_arr(
        required_named(payload, "stages", "proof.payload.stages")?,
        "proof.payload.stages",
    )?;
    ensure!(stages.len() == EXPECTED_STAGES => WeightPatchAuditCheckFailed, "proof.payload.stages",
        format!("expected exactly {EXPECTED_STAGES} stages, got {}", stages.len()));
    let (mut seen_stages, mut stage_tokens_map) = (BTreeSet::new(), BTreeMap::new());
    let (mut interim_stages, mut passed_stages) = (0usize, 0usize);
    for (idx, st) in stages.iter().enumerate() {
        let sp = format!("proof.payload.stages[{idx}]");
        closed(st, STAGE_KEYS, &sp)?;
        let stage_num = req_int(st, "stage", &sp)?;
        ensure!((1..=EXPECTED_STAGES as i64).contains(&stage_num) && seen_stages.insert(stage_num) =>
            WeightPatchAuditCheckFailed, format!("{sp}.stage"),
            format!("stage number {stage_num} must be unique in 1..={EXPECTED_STAGES}"));
        let owner_bead = req_str(st, "owner_bead", &sp)?;
        let expected_owner = expected_stage_owner(stage_num).unwrap_or("");
        ensure!(owner_bead == expected_owner => WeightPatchAuditCheckFailed, format!("{sp}.owner_bead"),
            format!("stage {stage_num} requires owner_bead {expected_owner:?}, got {owner_bead:?}"));
        let implementation = req_str(st, "implementation", &sp)?;
        let receipt_digest = req_str(st, "receipt_digest", &sp)?;
        ensure!(is_blake3_hex(receipt_digest) && receipt_digest != zero_digest =>
            WeightPatchAuditCheckFailed, format!("{sp}.receipt_digest"),
            "receipt_digest must be a non-zero 64-lowercase-hex BLAKE3 digest");
        let passed = req_bool(st, "passed", &sp)?;
        ensure!(passed => WeightPatchAuditCheckFailed, format!("{sp}.passed"), format!("stage {stage_num} did not pass"));
        passed_stages += 1;
        if stage_num == 5 {
            ensure!(implementation == "owner:UWSP-04" => WeightPatchAuditCheckFailed, format!("{sp}.implementation"),
                "stage 5 must carry implementation 'owner:UWSP-04'");
            ensure!(receipt_digest == anchor_bank_digest => WeightPatchAuditCheckFailed, format!("{sp}.receipt_digest"),
                format!("stage 5 receipt_digest ({receipt_digest}) disagrees with anchor_bank_digest ({anchor_bank_digest})"));
            continue;
        }
        let expected_interim = expected_stage_receipt(stage_num);
        if implementation == "interim" {
            ensure!(receipt_digest == expected_interim => WeightPatchAuditCheckFailed, format!("{sp}.receipt_digest"),
                format!("stage {stage_num} receipt_digest mismatch: declared {receipt_digest}, expected {expected_interim}"));
            interim_stages += 1;
        } else if let Some(claimed_owner) = implementation.strip_prefix("owner:") {
            ensure!(claimed_owner == owner_bead => WeightPatchAuditCheckFailed, format!("{sp}.implementation"),
                format!("owner implementation {implementation:?} disagrees with owner_bead {owner_bead:?}"));
            ensure!(receipt_digest != legacy_stage_interim_marker(stage_num, owner_bead) && receipt_digest != expected_interim =>
                WeightPatchAuditCheckFailed, format!("{sp}.implementation"),
                "interim stage receipt cannot be relabelled as owner");
            return Err(fail(
                &format!("{sp}.implementation"),
                format!(
                    "non-interim stage {stage_num} ({owner_bead}) requires verifiable owner stage evidence; hash alone cannot grant owner status"
                ),
            ));
        } else {
            return Err(fail(
                &format!("{sp}.implementation"),
                "implementation must be 'interim' or 'owner:<owner_bead>'",
            ));
        }
        stage_tokens_map.insert(
            stage_num,
            format!("{owner_bead}:{implementation}:{passed}:{receipt_digest}"),
        );
    }

    let claim_carries_interim = req_bool(payload, "claim_carries_interim", path)?;
    ensure!(claim_carries_interim == (interim_stages > 0) => WeightPatchAuditCheckFailed,
        "proof.payload.claim_carries_interim",
        format!("claim_carries_interim ({claim_carries_interim}) disagrees with interim stage count ({interim_stages})"));

    let stage_tokens: [String; 4] =
        std::array::from_fn(|i| stage_tokens_map.remove(&(i as i64 + 1)).unwrap_or_default());
    let declared_eval = req_digest("eval_receipt_digest")?;
    let expected_eval = compute_eval_receipt_digest(
        parent_id,
        patched_id,
        patch_id,
        suite,
        sealed_held_out_digest,
        &expected_thresholds,
        paired_inputs_digest,
        held_out_inputs_digest,
        detector_inputs_digest,
        replay_measured,
        replay_evidence_digest,
        &expected_transcript,
        true,
        claim_carries_interim,
        &deferred_digest,
        &stage_tokens,
    );
    ensure!(declared_eval == expected_eval => WeightPatchAuditCheckFailed, "proof.payload.eval_receipt_digest",
        format!("eval_receipt_digest mismatch: declared {declared_eval}, expected {expected_eval}"));

    Ok(AuditSummary {
        lineage_merkle_root: expected_root,
        thresholds_digest: expected_thresholds,
        eval_receipt_digest: expected_eval,
        edit_dof_ratio,
        e_final: e_val,
        steps_checked: steps.len(),
        interim_stages,
        passed_stages,
    })
}
