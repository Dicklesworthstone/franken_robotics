//! Bundle schema `frob.cert/1` (`FMT-FROBCERT`), format rules R1–R5, generic
//! rejection rules 1–6, and Merkle-root computation for `frob-cert` (N12-03).

use std::collections::BTreeSet;
use std::fmt;

use crate::bigint::ArithError;
use crate::blake3;
use crate::json::{JsonValue, parse_canonical, parse_non_canonical, serialize_canonical};
use crate::kinds::common::{ensure, err, is_fixed_singleton_cell, rej, same_canon, str_at};
use crate::kinds::registry::{
    CheckVerdict, Class, KindRow, KindStatus, Scope, check_class_cap, dispatch, lookup,
    lookup_version, scope_for_claim_kind,
};
use crate::kinds::rules::RuleId;
use crate::kinds::{alias_pair, finite_game, interval_box, lp_farkas_interval};
use crate::limits::{COMPILED_LIMITS, Limits};
use crate::rational::Rational;

pub const BUNDLE_SCHEMA_VERSION: &str = "frob.cert/1";

const TOP_LEVEL_KEYS: &[&str] = &[
    "assumptions",
    "authorization",
    "checker",
    "claim",
    "definitions",
    "domain",
    "expected_verdict",
    "lineage",
    "plant",
    "proof",
    "query",
    "review",
    "schema",
];
const REQUIRED_RULE1_KEYS: &[&str] = &[
    "assumptions",
    "checker",
    "claim",
    "definitions",
    "domain",
    "expected_verdict",
    "lineage",
    "plant",
    "proof",
    "query",
];
pub const AUTHORIZATION_FLAGS: &[&str] = &[
    "execution_authorized",
    "hardware_safety_signoff",
    "sim_to_real_certified",
];
pub const MISSION_CLAIM_KINDS: &[&str] = &["family-inclusion", "family-exclusion", "partition"];
const NON_SI_UNITS: &[&str] = &[
    "in", "ft", "yd", "mi", "lbf", "lb", "oz", "ft*lbf", "ft-lbf", "in*lbf", "psi", "deg",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleRejection {
    pub rule: RuleId,
    pub refusal: Option<&'static str>,
    pub path: String,
    pub message: String,
}

impl RuleRejection {
    pub fn new(rule: RuleId, path: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            rule,
            refusal: rule.refusal_code(),
            path: path.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for RuleRejection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.refusal {
            Some(c) => write!(f, "{} ({c}) at {}: {}", self.rule, self.path, self.message),
            None => write!(f, "{} at {}: {}", self.rule, self.path, self.message),
        }
    }
}
impl std::error::Error for RuleRejection {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoAuthorization {
    pub execution_authorized: bool,
    pub hardware_safety_signoff: bool,
    pub sim_to_real_certified: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewMarker {
    pub equations_reviewed: bool,
    pub equations_digest: Option<String>,
    pub review_record: Option<String>,
    pub scope: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CostBounds {
    pub attained: bool,
    pub strict: bool,
    pub unit: String,
    pub incumbent: Option<Rational>,
    pub lower_bound: Option<Rational>,
    pub bound: Option<Rational>,
    pub candidate: Option<Rational>,
    pub gap: Option<Rational>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedMass {
    pub weighting: JsonValue,
    pub value: JsonValue,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimStatement {
    pub kind: String,
    pub class: Class,
    pub quantifiers: Vec<String>,
    pub horizon: String,
    pub cost_bounds: Option<CostBounds>,
    pub unresolved_mass: Option<UnresolvedMass>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedQuery {
    pub blake3: String,
    pub bytes: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definitions {
    pub units: String,
    pub frame: String,
    pub clocks: Vec<JsonValue>,
    pub ports_ordered: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Polarity {
    Grow,
    Shrink,
}

impl Polarity {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "grow" => Some(Self::Grow),
            "shrink" => Some(Self::Shrink),
            _ => None,
        }
    }
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Grow => "grow",
            Self::Shrink => "shrink",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assumption {
    pub id: String,
    pub value: Option<JsonValue>,
    pub blake3: Option<String>,
    pub survives: Polarity,
    pub class: Option<Class>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlantRef {
    pub model: String,
    pub policy_class: String,
    pub model_class: Option<Class>,
    pub input_classes: Vec<(String, Class)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DomainCell {
    pub lo: Vec<Rational>,
    pub hi: Vec<Rational>,
    pub closed: Option<Vec<(bool, bool)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Domain {
    pub chart: String,
    pub cell: DomainCell,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleProof {
    pub kind: String,
    pub version: u32,
    pub primitive_equations: Vec<String>,
    pub equations_dag: Option<JsonValue>,
    pub payload: JsonValue,
    pub side_conditions: Vec<JsonValue>,
    pub required_side_conditions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckerRef {
    pub name: String,
    pub build: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpectedVerdict {
    Accept,
    Reject,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lineage {
    pub merkle_root: String,
    pub alpha_spend: Vec<JsonValue>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bundle {
    pub schema: String,
    pub claim: ClaimStatement,
    pub query: EmbeddedQuery,
    pub definitions: Definitions,
    pub assumptions: Vec<Assumption>,
    pub plant: PlantRef,
    pub domain: Domain,
    pub proof: BundleProof,
    pub checker: CheckerRef,
    pub expected_verdict: ExpectedVerdict,
    pub lineage: Lineage,
    pub review: Option<ReviewMarker>,
    pub flags: NoAuthorization,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedBundle {
    pub bundle: Bundle,
    pub kind_row: Option<&'static KindRow>,
    pub scope: Option<Scope>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MerkleTreeSummary {
    pub root: [u8; 32],
    pub root_hex: String,
    pub level_widths: Vec<usize>,
    pub leaf_digests_sorted: Vec<[u8; 32]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetAuditSummary {
    pub merkle_root: Option<String>,
    pub merkle_recomputed: bool,
    pub level_widths: Vec<usize>,
    pub class: Option<Class>,
    pub weakest_entry: Option<usize>,
    pub rejection: Option<RuleRejection>,
}

pub fn is_blake3_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn bundle_leaf_digest(val: &JsonValue) -> Result<[u8; 32], RuleRejection> {
    let entries = val.as_obj().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            "$",
            "bundle root must be an object",
        )
    })?;
    let (mut cloned, mut saw_lineage) = (Vec::with_capacity(entries.len()), false);
    for (k, v) in entries {
        if k == "lineage" {
            saw_lineage = true;
            let lin = v.as_obj().ok_or_else(|| {
                rej(
                    RuleId::SchemaFieldType,
                    "lineage",
                    "lineage must be an object",
                )
            })?;
            let (mut lin_out, mut saw_root) = (Vec::with_capacity(lin.len()), false);
            for (lk, lv) in lin {
                if lk == "merkle_root" {
                    saw_root = true;
                    lin_out.push((lk.clone(), JsonValue::Str(String::new())));
                } else {
                    lin_out.push((lk.clone(), lv.clone()));
                }
            }
            ensure!(saw_root => SchemaMissingField, "lineage.merkle_root", "lineage is missing merkle_root");
            cloned.push((k.clone(), JsonValue::Obj(lin_out)));
        } else {
            cloned.push((k.clone(), v.clone()));
        }
    }
    ensure!(saw_lineage => SchemaMissingField, "lineage", "bundle is missing lineage");
    Ok(blake3::hash(
        serialize_canonical(&JsonValue::Obj(cloned)).as_bytes(),
    ))
}

pub fn bundle_bytes_leaf_digest(bytes: &[u8]) -> Result<[u8; 32], RuleRejection> {
    bundle_leaf_digest(&parse_canonical(bytes, &COMPILED_LIMITS).map_err(json_err_to_rejection)?)
}

pub fn compute_merkle_root(leaves: &[[u8; 32]]) -> Result<MerkleTreeSummary, RuleRejection> {
    ensure!(!leaves.is_empty() => SchemaMissingField, "lineage.merkle_root",
        "cannot compute Merkle root of an empty bundle set");
    let mut sorted = leaves.to_vec();
    sorted.sort_unstable();
    for pair in sorted.windows(2) {
        ensure!(pair[0] != pair[1] => HashMerkleDuplicate, "lineage.merkle_root",
            format!("duplicate bundle leaf digest {} in set", blake3::to_hex(&pair[0])));
    }
    let mut level = sorted.clone();
    let mut level_widths = vec![level.len()];
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        for pair in level.chunks(2) {
            if pair.len() == 2 {
                let mut buf = [0u8; 65];
                buf[0] = 0x01;
                buf[1..33].copy_from_slice(&pair[0]);
                buf[33..65].copy_from_slice(&pair[1]);
                next.push(blake3::hash(&buf));
            } else {
                next.push(pair[0]);
            }
        }
        level = next;
        level_widths.push(level.len());
    }
    let root = level[0];
    Ok(MerkleTreeSummary {
        root,
        root_hex: blake3::to_hex(&root),
        level_widths,
        leaf_digests_sorted: sorted,
    })
}

pub fn set_weakest_class(classes: &[Class]) -> Option<(Class, usize)> {
    let mut best: Option<(Class, usize)> = None;
    for (idx, &cls) in classes.iter().enumerate() {
        if best.is_none_or(|(cur, _)| cls < cur) {
            best = Some((cls, idx));
        }
    }
    best
}

pub(crate) fn qualify_bundle_path(idx: usize, path: &str) -> String {
    let trimmed = path.strip_prefix("$.").unwrap_or(path);
    if trimmed.is_empty() || trimmed == "$" {
        format!("bundles[{idx}]")
    } else {
        format!("bundles[{idx}].{trimmed}")
    }
}

pub fn verify_bundle_set_bytes(
    bundles: &[&[u8]],
    enforce_single_root: bool,
) -> Result<SetAuditSummary, RuleRejection> {
    verify_bundle_set_bytes_with_query(bundles, None, enforce_single_root)
}

pub fn verify_bundle_set_bytes_with_query(
    bundles: &[&[u8]],
    offered_query_bytes: Option<&[u8]>,
    enforce_single_root: bool,
) -> Result<SetAuditSummary, RuleRejection> {
    ensure!(!bundles.is_empty() => SchemaMissingField, "$", "bundle set is empty");
    let (mut parsed_vals, mut classes, mut declared_roots) = (
        Vec::with_capacity(bundles.len()),
        Vec::with_capacity(bundles.len()),
        Vec::with_capacity(bundles.len()),
    );
    let qualify = |idx: usize, mut r: RuleRejection| {
        if bundles.len() > 1 {
            r.path = qualify_bundle_path(idx, &r.path);
        }
        r
    };
    for (idx, bytes) in bundles.iter().enumerate() {
        let val = parse_canonical(bytes, &COMPILED_LIMITS)
            .map_err(|e| qualify(idx, json_err_to_rejection(e)))?;
        let validated = validate_bundle_value(&val, offered_query_bytes, &COMPILED_LIMITS)
            .map_err(|e| qualify(idx, e))?;
        classes.push(validated.bundle.claim.class);
        declared_roots.push((idx, validated.bundle.lineage.merkle_root));
        parsed_vals.push(val);
    }
    let (weak_class, weak_idx) =
        set_weakest_class(&classes).map_or((None, None), |(c, i)| (Some(c), Some(i)));
    if bundles.len() == 1 && !enforce_single_root {
        return Ok(SetAuditSummary {
            merkle_root: Some(declared_roots[0].1.clone()),
            merkle_recomputed: false,
            level_widths: vec![1],
            class: weak_class,
            weakest_entry: weak_idx,
            rejection: None,
        });
    }
    let leaves = parsed_vals
        .iter()
        .map(bundle_leaf_digest)
        .collect::<Result<Vec<_>, _>>()?;
    let tree = compute_merkle_root(&leaves)?;
    let mismatch = declared_roots.iter().find_map(|(idx, decl)| {
        (decl != &tree.root_hex).then(|| {
            rej(
                RuleId::HashMerkleRoot,
                format!("bundles[{idx}].lineage.merkle_root"),
                format!(
                    "declared merkle_root {decl:?} does not match recomputed root {:?}",
                    tree.root_hex
                ),
            )
        })
    });
    Ok(SetAuditSummary {
        merkle_root: Some(tree.root_hex),
        merkle_recomputed: true,
        level_widths: tree.level_widths,
        class: weak_class,
        weakest_entry: weak_idx,
        rejection: mismatch,
    })
}

pub fn validate_bundle_bytes(
    bytes: &[u8],
    offered_query_bytes: Option<&[u8]>,
    limits: &Limits,
) -> Result<ValidatedBundle, RuleRejection> {
    validate_bundle_value(
        &parse_canonical(bytes, limits).map_err(json_err_to_rejection)?,
        offered_query_bytes,
        limits,
    )
}

pub fn validate_bundle_value(
    val: &JsonValue,
    offered_query_bytes: Option<&[u8]>,
    limits: &Limits,
) -> Result<ValidatedBundle, RuleRejection> {
    // RULE 1: Structure, schema, R5 numerics, and recomputable hashes.
    let root_entries = val.as_obj().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            "$",
            "bundle root must be a JSON object",
        )
    })?;
    for (k, _) in root_entries {
        ensure!(TOP_LEVEL_KEYS.contains(&k.as_str()) => SchemaUnknownField, k.as_str(),
            format!("unknown top-level field {k:?} in frob.cert/1"));
    }
    let schema_str = req_str(val, "schema", "schema")?;
    ensure!(schema_str == BUNDLE_SCHEMA_VERSION => SchemaUnknown, "schema",
        format!("unsupported bundle schema {schema_str:?} (expected {BUNDLE_SCHEMA_VERSION:?})"));
    for &req in REQUIRED_RULE1_KEYS {
        ensure!(val.get(req).is_some() => SchemaMissingField, req,
            format!("missing required top-level field {req:?}"));
    }

    let raw_proof = val.get("proof").unwrap();
    let proof_kind = str_at(raw_proof, "kind");
    let raw_payload = raw_proof.get("payload");
    let payload_schema = raw_payload.and_then(|p| p.get("schema"));
    let expected_bounded = match proof_kind {
        Some("lp-primal") => Some("frob.cert.payload.lp-primal/1"),
        Some("lp-farkas") => Some("frob.cert.payload.lp-farkas/1"),
        Some("interval-box") => Some(interval_box::PAYLOAD_SCHEMA),
        Some("finite-game") => Some(finite_game::PAYLOAD_SCHEMA),
        Some("alias-pair") => Some(alias_pair::PAYLOAD_SCHEMA),
        _ => None,
    };
    if let (Some(exp), Some(schema)) = (expected_bounded, payload_schema) {
        ensure!(schema.as_str() == Some(exp) => SchemaUnknown, "proof.payload.schema",
            "unknown bounded proof payload schema");
    }
    let ps_str = payload_schema.and_then(JsonValue::as_str);
    let bounded_lp = matches!(
        (proof_kind, ps_str),
        (Some("lp-primal"), Some("frob.cert.payload.lp-primal/1"))
            | (Some("lp-farkas"), Some("frob.cert.payload.lp-farkas/1"))
    );
    let affine_lp = bounded_lp
        && proof_kind == Some("lp-farkas")
        && raw_payload.and_then(|p| str_at(p, "profile")) == Some(lp_farkas_interval::PROFILE);
    let interval_box_p =
        proof_kind == Some("interval-box") && ps_str == Some(interval_box::PAYLOAD_SCHEMA);
    let finite_game_p =
        proof_kind == Some("finite-game") && ps_str == Some(finite_game::PAYLOAD_SCHEMA);
    let alias_pair_p =
        proof_kind == Some("alias-pair") && ps_str == Some(alias_pair::PAYLOAD_SCHEMA);
    let bounded_profile = bounded_lp || interval_box_p || finite_game_p || alias_pair_p;

    let claim_val = val.get("claim").unwrap();
    let claim_basic = parse_claim_structure(claim_val)?;
    if bounded_profile {
        for (block, path) in [
            (claim_val, "claim"),
            (raw_payload.unwrap(), "proof.payload"),
        ] {
            for key in ["cost_bounds", "unresolved_mass"] {
                ensure!(block.get(key).is_none() => KindOutOfScope, format!("{path}.{key}"),
                    "the bounded mathematical profiles do not establish cost or probability claims");
            }
        }
    }
    let review = parse_review_marker(val.get("review"), &claim_basic.kind)?;
    let query = parse_embedded_query(val.get("query").unwrap())?;
    let definitions = parse_definitions(val.get("definitions").unwrap())?;
    if bounded_profile {
        check_closed_keys(
            val.get("definitions").unwrap().as_obj().unwrap(),
            &["clocks", "frame", "ports_ordered", "units"],
            "definitions",
        )?;
    }
    let assumptions = parse_assumptions(val.get("assumptions").unwrap())?;
    let plant = parse_plant(val.get("plant").unwrap())?;
    let domain = if affine_lp || interval_box_p {
        None
    } else {
        if bounded_lp {
            validate_fixed_lp_domain(val.get("domain").unwrap(), "domain")?;
        }
        if finite_game_p || alias_pair_p {
            finite_game::validate_raw_domain(val.get("domain").unwrap(), "domain")?;
        }
        Some(parse_domain(val.get("domain").unwrap(), "domain", limits)?)
    };
    let (proof, raw_primitive_eqs) = parse_proof_structure(raw_proof)?;
    let checker = parse_checker(val.get("checker").unwrap())?;
    let expected_verdict = parse_expected_verdict(val.get("expected_verdict").unwrap())?;
    let lineage = parse_lineage(val.get("lineage").unwrap())?;

    if !bounded_profile {
        validate_r5_intervals_in_value(&proof.payload, "proof.payload", limits)?;
    }
    for (k, p) in [
        ("cost_bounds", "claim.cost_bounds"),
        ("unresolved_mass", "claim.unresolved_mass"),
    ] {
        if let Some(v) = claim_val.get(k) {
            validate_r5_intervals_in_value(v, p, limits)?;
        }
    }
    let actual_qhash = blake3::hash_hex(query.bytes.as_bytes());
    ensure!(actual_qhash == query.blake3 => HashMismatch, "query.blake3",
        format!("query.blake3 {:?} does not match BLAKE3(query.bytes) {:?}", query.blake3, actual_qhash));
    if let Some(rev) = &review
        && rev.equations_reviewed
    {
        let eq_val = raw_primitive_eqs.ok_or_else(|| {
            rej(
                RuleId::SideEquationsMissing,
                "proof.primitive_equations",
                "equations_reviewed is true but proof.primitive_equations is absent",
            )
        })?;
        let exp = blake3::hash_hex(serialize_canonical(eq_val).as_bytes());
        let decl = rev.equations_digest.as_deref().unwrap_or("");
        ensure!(decl == exp => HashEquationsDigest, "review.equations_digest",
            format!("review.equations_digest {decl:?} does not match BLAKE3(primitive_equations) {exp:?}"));
    }

    // RULE 2: No-authorization flags (FROB-REF-833), strictly before Rule 3.
    let flags = validate_authorization_flags(val.get("authorization"))?;

    // RULE 3: Closed proof-kind registry lookup (FROB-REF-823).
    let kind_row = match lookup(&proof.kind) {
        None => {
            if crate::planted!(crate::planted::CATALOG, "shortcut-accept-on-hashes") {
                let bundle = Bundle {
                    schema: schema_str.into(),
                    claim: claim_basic,
                    query,
                    definitions,
                    assumptions,
                    plant,
                    domain: domain.expect("unknown proof kinds cannot use the affine LP profile"),
                    proof,
                    checker,
                    expected_verdict,
                    lineage,
                    review,
                    flags,
                };
                return Ok(ValidatedBundle {
                    bundle,
                    kind_row: None,
                    scope: None,
                });
            }
            return err(
                RuleId::KindUnknown,
                "proof.kind",
                format!("unknown proof kind {:?} in closed registry", proof.kind),
            );
        }
        Some(_) => lookup_version(&proof.kind, proof.version).ok_or_else(|| {
            rej(
                RuleId::KindVersionUnknown,
                "proof.version",
                format!(
                    "unknown version {} for proof kind {:?} in closed registry",
                    proof.version, proof.kind
                ),
            )
        })?,
    };
    let scope = match scope_for_claim_kind(&claim_basic.kind) {
        Ok(s) => s,
        Err(CheckVerdict::Reject { rule, message, .. }) => return err(rule, "claim.kind", message),
        Err(_) => unreachable!(),
    };
    ensure!(kind_row.allows_scope(scope) => KindOutOfScope, "proof.kind",
        format!("proof kind {:?} v{} is not permitted under scope {}", proof.kind, proof.version, scope.as_str()));
    ensure!(kind_row.status() != KindStatus::DisabledPendingCause => KindDisabled, "proof.kind",
        format!("proof kind {:?} v{} is disabled-pending-cause", proof.kind, proof.version));

    // RULE 4: Query match (FROB-REF-826).
    let raw_domain = val.get("domain").unwrap();
    let prebound_domain = affine_lp || interval_box_p || finite_game_p || alias_pair_p;
    let domain = match domain {
        Some(d) => d,
        None if interval_box_p => parse_bound_interval_box_domain(
            raw_domain,
            &proof,
            query.bytes.as_bytes(),
            offered_query_bytes,
            limits,
        )?,
        None => parse_bound_lp_interval_domain(
            raw_domain,
            &proof.payload,
            query.bytes.as_bytes(),
            offered_query_bytes,
            limits,
        )?,
    };
    if bounded_lp && !affine_lp {
        for (bytes, path) in [
            (Some(query.bytes.as_bytes()), "query.domain"),
            (offered_query_bytes, "offered_query.domain"),
        ] {
            if let Some(bytes) = bytes {
                let rq = parse_query_json(bytes, false, limits)?;
                let rd = qget(&rq, "domain", RuleId::QueryDomain, path)?;
                validate_fixed_lp_domain(rd, path)?;
            }
        }
    }
    let q_bytes = offered_query_bytes.unwrap_or(query.bytes.as_bytes());
    let mut query_assumptions = validate_query_match(
        q_bytes,
        &claim_basic,
        &domain,
        &assumptions,
        &plant,
        limits,
        raw_domain,
        prebound_domain,
    )?;
    if kind_row.status() == KindStatus::Enabled {
        ensure!(kind_row.name() != "interval-box" || raw_proof.get("receipt").is_none() =>
            SchemaUnknownField, "proof.receipt", "a receipt is outside the single-constraint interval profile");
        if matches!(
            kind_row.name(),
            "rational-ldlt"
                | "poly-identity"
                | "lp-primal"
                | "lp-farkas"
                | "finite-game"
                | "alias-pair"
                | "weight-patch-audit"
        ) {
            for key in ["equations_dag", "receipt"] {
                ensure!(raw_proof.get(key).is_none() => SchemaUnknownField, format!("proof.{key}"),
                    "field is outside the implemented proof profile");
            }
        }
        let embedded_assumptions = validate_query_match(
            query.bytes.as_bytes(),
            &claim_basic,
            &domain,
            &assumptions,
            &plant,
            limits,
            raw_domain,
            prebound_domain,
        )?;
        query_assumptions.extend(embedded_assumptions);
        let embedded = parse_query_json(query.bytes.as_bytes(), true, limits)?;
        if let Some(offered) = offered_query_bytes {
            let offered = parse_query_json(offered, false, limits)?;
            ensure!(same_canon(&offered, &embedded) => QueryMismatch, "query.bytes",
                "offered query differs from the complete embedded query");
        }
    }

    // RULE 5: Side conditions, typed fields, and format rules R1–R4.
    ensure!(!proof.primitive_equations.is_empty() && proof.primitive_equations.iter().all(|e| !e.trim().is_empty()) =>
        SideEquationsMissing, "proof.primitive_equations",
        "proof.primitive_equations must be a non-empty list of non-empty equations (R2)");
    validate_side_conditions(kind_row, &proof)?;
    if !bounded_profile {
        validate_typed_fields(&proof.payload, &definitions, limits)?;
    }
    let cost_bounds = validate_cost_bounds_opt(
        claim_val
            .get("cost_bounds")
            .or_else(|| proof.payload.get("cost_bounds")),
        if claim_val.get("cost_bounds").is_some() {
            "claim.cost_bounds"
        } else {
            "proof.payload.cost_bounds"
        },
        limits,
    )?;
    let unresolved_mass = validate_unresolved_mass_opt(
        claim_val
            .get("unresolved_mass")
            .or_else(|| proof.payload.get("unresolved_mass")),
        if claim_val.get("unresolved_mass").is_some() {
            "claim.unresolved_mass"
        } else {
            "proof.payload.unresolved_mass"
        },
        limits,
    )?;
    let mut claim = claim_basic;
    claim.cost_bounds = cost_bounds;
    claim.unresolved_mass = unresolved_mass;

    // RULE 6: Class rule (FROB-REF-834).
    if let Err(CheckVerdict::Reject { rule, message, .. }) = check_class_cap(kind_row, claim.class)
    {
        return err(rule, "claim.class", message);
    }
    for (idx, a) in assumptions.iter().enumerate() {
        if let Some(ic) = a.class {
            ensure!(claim.class <= ic => ClassAboveInput, format!("assumptions[{idx}].class"),
                format!("claim class {} exceeds assumption {:?} class {ic}", claim.class, a.id));
        }
    }
    for (idx, a) in query_assumptions.iter().enumerate() {
        if let Some(ic) = a.class {
            ensure!(claim.class <= ic => ClassAboveInput, format!("query.assumptions[{idx}].class"),
                format!("claim class {} exceeds query assumption {:?} class {ic}", claim.class, a.id));
        }
    }
    if let Some(mc) = plant.model_class {
        ensure!(claim.class <= mc => ClassAboveInput, "plant.model_class",
            format!("claim class {} exceeds plant model class {mc}", claim.class));
    }
    for (inp_id, ic) in &plant.input_classes {
        ensure!(claim.class <= *ic => ClassAboveInput, format!("plant.inputs.{inp_id}"),
            format!("claim class {} exceeds plant input {inp_id:?} class {ic}", claim.class));
    }
    if matches!(claim.class, Class::Proved | Class::Certified) {
        ensure!(!checker.name.trim().is_empty() => ClassNoReceipt, "checker.name",
            format!("class {} requires a non-empty checker identity", claim.class));
        ensure!(!checker.build.trim().is_empty() => ClassNoReceipt, "checker.build",
            format!("class {} requires a non-empty checker build identity", claim.class));
        ensure!(!lineage.merkle_root.is_empty() => ClassNoReceipt, "lineage.merkle_root",
            format!("class {} requires a certificate hash (lineage.merkle_root)", claim.class));
    }

    Ok(ValidatedBundle {
        bundle: Bundle {
            schema: schema_str.into(),
            claim,
            query,
            definitions,
            assumptions,
            plant,
            domain,
            proof,
            checker,
            expected_verdict,
            lineage,
            review,
            flags,
        },
        kind_row: Some(kind_row),
        scope: Some(scope),
    })
}

pub fn dispatch_validated(validated: &ValidatedBundle) -> crate::Verdict {
    dispatch_validated_with_values(validated, &COMPILED_LIMITS).0
}

pub(crate) fn dispatch_validated_with_values(
    validated: &ValidatedBundle,
    limits: &Limits,
) -> (crate::Verdict, Option<JsonValue>) {
    let (Some(row), Some(scope)) = (validated.kind_row, validated.scope) else {
        return (crate::Verdict::Accept, None);
    };
    let outcome = match dispatch(row.name(), row.version(), scope) {
        Ok(checker) => checker.check_bundle(&validated.bundle, limits),
        Err(verdict) => crate::kinds::registry::CheckOutcome {
            verdict,
            path: "proof.kind".into(),
            recomputed_values: None,
        },
    };
    let verdict = match outcome.verdict {
        CheckVerdict::Accept => crate::Verdict::Accept,
        CheckVerdict::Reject {
            rule,
            refusal,
            message,
            ..
        } => crate::Verdict::Reject {
            rule: rule.as_str(),
            refusal,
            path: outcome.path,
            message,
        },
        CheckVerdict::Unsupported { kind, message, .. } => {
            crate::Verdict::Unsupported { kind, message }
        }
    };
    let values = verdict
        .is_accept()
        .then_some(outcome.recomputed_values)
        .flatten();
    (verdict, values)
}

fn json_err_to_rejection(e: crate::json::JsonError) -> RuleRejection {
    let rule = RuleId::parse(e.rule).unwrap_or(RuleId::JsonSyntax);
    RuleRejection {
        rule,
        refusal: e.refusal.or_else(|| rule.refusal_code()),
        path: e.path,
        message: e.message,
    }
}

fn check_closed_keys(
    entries: &[(String, JsonValue)],
    allowed: &[&str],
    prefix: &str,
) -> Result<(), RuleRejection> {
    for (k, _) in entries {
        ensure!(allowed.contains(&k.as_str()) => SchemaUnknownField, format!("{prefix}.{k}"),
            format!("unknown field {k:?} under {prefix}"));
    }
    Ok(())
}

fn qget<'a>(
    obj: &'a JsonValue,
    key: &str,
    rule: RuleId,
    path: &str,
) -> Result<&'a JsonValue, RuleRejection> {
    obj.get(key)
        .ok_or_else(|| rej(rule, path, format!("missing {key}")))
}

fn missing<'a>(obj: &'a JsonValue, key: &str, path: &str) -> Result<&'a JsonValue, RuleRejection> {
    qget(obj, key, RuleId::SchemaMissingField, path)
}

fn parse_query_json(
    bytes: &[u8],
    canonical: bool,
    limits: &Limits,
) -> Result<JsonValue, RuleRejection> {
    let res = if canonical {
        parse_canonical(bytes, limits)
    } else {
        parse_non_canonical(bytes, limits)
    };
    res.map_err(|e| rej(RuleId::QueryMismatch, "query.bytes", e.to_string()))
}

fn req_obj<'a>(
    val: &'a JsonValue,
    allowed: &[&str],
    path: &str,
) -> Result<&'a [(String, JsonValue)], RuleRejection> {
    let entries = val.as_obj().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            path,
            format!("{path:?} must be an object"),
        )
    })?;
    check_closed_keys(entries, allowed, path)?;
    Ok(entries)
}

fn req_str<'a>(obj: &'a JsonValue, key: &str, path: &str) -> Result<&'a str, RuleRejection> {
    missing(obj, key, path)?.as_str().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            path,
            format!("{path:?} must be a string"),
        )
    })
}

fn req_non_empty_str<'a>(
    obj: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a str, RuleRejection> {
    let s = req_str(obj, key, path)?;
    ensure!(!s.trim().is_empty() => SchemaFieldType, path, format!("{path:?} must be a non-empty string"));
    Ok(s)
}

fn req_blake3<'a>(obj: &'a JsonValue, key: &str, path: &str) -> Result<&'a str, RuleRejection> {
    let s = req_str(obj, key, path)?;
    ensure!(is_blake3_hex(s) => SchemaFieldType, path,
        format!("{path:?} must be a 64-character lowercase hex BLAKE3 digest"));
    Ok(s)
}

fn req_arr_field<'a>(
    obj: &'a JsonValue,
    key: &str,
    path: &str,
) -> Result<&'a [JsonValue], RuleRejection> {
    missing(obj, key, path)?.as_arr().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            path,
            format!("{path:?} must be an array"),
        )
    })
}

fn parse_opt_class(obj: &JsonValue, key: &str, path: &str) -> Result<Option<Class>, RuleRejection> {
    let Some(v) = obj.get(key) else {
        return Ok(None);
    };
    let cs = v.as_str().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            path,
            format!("{path} must be a string"),
        )
    })?;
    Class::parse(cs).map(Some).ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            path,
            format!("invalid {path} {cs:?}"),
        )
    })
}

fn parse_claim_structure(val: &JsonValue) -> Result<ClaimStatement, RuleRejection> {
    req_obj(
        val,
        &[
            "class",
            "cost_bounds",
            "horizon",
            "kind",
            "quantifiers",
            "unresolved_mass",
        ],
        "claim",
    )?;
    let kind = req_non_empty_str(val, "kind", "claim.kind")?.into();
    let cs = req_str(val, "class", "claim.class")?;
    let class = Class::parse(cs).ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            "claim.class",
            format!("invalid claim.class {cs:?} (expected Proved|Certified|Tested|Estimated)"),
        )
    })?;
    let q_arr = req_arr_field(val, "quantifiers", "claim.quantifiers")?;
    let mut quantifiers = Vec::with_capacity(q_arr.len());
    for (i, item) in q_arr.iter().enumerate() {
        let p = format!("claim.quantifiers[{i}]");
        let s = item.as_str().ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                &p,
                "quantifier entry must be a string",
            )
        })?;
        ensure!(!s.trim().is_empty() => SchemaFieldType, p, "quantifier entry must be non-empty");
        quantifiers.push(s.into());
    }
    Ok(ClaimStatement {
        kind,
        class,
        quantifiers,
        horizon: req_non_empty_str(val, "horizon", "claim.horizon")?.into(),
        cost_bounds: None,
        unresolved_mass: None,
    })
}

fn parse_review_marker(
    opt: Option<&JsonValue>,
    claim_kind: &str,
) -> Result<Option<ReviewMarker>, RuleRejection> {
    let Some(val) = opt else {
        ensure!(!MISSION_CLAIM_KINDS.contains(&claim_kind) => SchemaReviewMissing, "review",
            format!("mission claim kind {claim_kind:?} requires the 'review' object (OPEN-AUGUR-8)"));
        return Ok(None);
    };
    req_obj(
        val,
        &[
            "equations_digest",
            "equations_reviewed",
            "review_record",
            "scope",
        ],
        "review",
    )?;
    let equations_reviewed = val
        .get("equations_reviewed")
        .ok_or_else(|| {
            rej(
                RuleId::SchemaMissingField,
                "review.equations_reviewed",
                "missing required boolean 'review.equations_reviewed'",
            )
        })?
        .as_bool()
        .ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                "review.equations_reviewed",
                "'review.equations_reviewed' must be a boolean",
            )
        })?;
    if equations_reviewed {
        return Ok(Some(ReviewMarker {
            equations_reviewed: true,
            equations_digest: Some(
                req_blake3(val, "equations_digest", "review.equations_digest")?.into(),
            ),
            review_record: Some(
                req_non_empty_str(val, "review_record", "review.review_record")?.into(),
            ),
            scope: Some(req_non_empty_str(val, "scope", "review.scope")?.into()),
        }));
    }
    let opt_str = |key: &str, path: &str| -> Result<Option<String>, RuleRejection> {
        val.get(key)
            .map(|v| {
                v.as_str().map(str::to_string).ok_or_else(|| {
                    rej(
                        RuleId::SchemaFieldType,
                        path,
                        format!("{path:?} must be a string"),
                    )
                })
            })
            .transpose()
    };
    let eq_dig = opt_str("equations_digest", "review.equations_digest")?;
    if let Some(ref s) = eq_dig {
        ensure!(s.is_empty() || is_blake3_hex(s) => SchemaFieldType, "review.equations_digest",
            "invalid BLAKE3 hex in review.equations_digest");
    }
    Ok(Some(ReviewMarker {
        equations_reviewed: false,
        equations_digest: eq_dig,
        review_record: opt_str("review_record", "review.review_record")?,
        scope: opt_str("scope", "review.scope")?,
    }))
}

fn parse_embedded_query(val: &JsonValue) -> Result<EmbeddedQuery, RuleRejection> {
    req_obj(val, &["blake3", "bytes"], "query")?;
    Ok(EmbeddedQuery {
        blake3: req_blake3(val, "blake3", "query.blake3")?.into(),
        bytes: req_non_empty_str(val, "bytes", "query.bytes")?.into(),
    })
}

fn parse_definitions(val: &JsonValue) -> Result<Definitions, RuleRejection> {
    req_obj(
        val,
        &[
            "clocks",
            "frame",
            "handedness",
            "origin",
            "ports_ordered",
            "sign_convention",
            "units",
        ],
        "definitions",
    )?;
    let units = req_non_empty_str(val, "units", "definitions.units")?.into();
    let frame = req_non_empty_str(val, "frame", "definitions.frame")?.into();
    let clocks = req_arr_field(val, "clocks", "definitions.clocks")?.to_vec();
    let ports_arr = req_arr_field(val, "ports_ordered", "definitions.ports_ordered")?;
    let (mut ports_ordered, mut seen) = (Vec::with_capacity(ports_arr.len()), BTreeSet::new());
    for (i, item) in ports_arr.iter().enumerate() {
        let path = format!("definitions.ports_ordered[{i}]");
        let p = item
            .as_str()
            .ok_or_else(|| rej(RuleId::SchemaFieldType, &path, "port name must be a string"))?;
        ensure!(!p.trim().is_empty() && seen.insert(p) => SchemaFieldType, path,
            format!("invalid or duplicate port name {p:?}"));
        ports_ordered.push(p.into());
    }
    Ok(Definitions {
        units,
        frame,
        clocks,
        ports_ordered,
    })
}

fn parse_assumptions(val: &JsonValue) -> Result<Vec<Assumption>, RuleRejection> {
    let arr = val.as_arr().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            "assumptions",
            "'assumptions' must be an array",
        )
    })?;
    let (mut out, mut seen) = (Vec::with_capacity(arr.len()), BTreeSet::new());
    for (i, item) in arr.iter().enumerate() {
        let pfx = format!("assumptions[{i}]");
        req_obj(item, &["blake3", "class", "id", "survives", "value"], &pfx)?;
        let id = req_non_empty_str(item, "id", &format!("{pfx}.id"))?.to_string();
        ensure!(seen.insert(id.clone()) => SchemaFieldType, format!("{pfx}.id"),
            format!("duplicate assumption id {id:?}"));
        let ss = req_str(item, "survives", &format!("{pfx}.survives"))?;
        let survives = Polarity::parse(ss).ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                format!("{pfx}.survives"),
                format!("invalid survives polarity {ss:?} (expected grow|shrink)"),
            )
        })?;
        let value = match item.get("value") {
            None => None,
            Some(JsonValue::Null) => {
                return err(
                    RuleId::SchemaFieldType,
                    format!("{pfx}.value"),
                    "assumption value must not be null",
                );
            }
            Some(v) => Some(v.clone()),
        };
        let b3 = item
            .get("blake3")
            .map(|_| req_blake3(item, "blake3", &format!("{pfx}.blake3")).map(str::to_string))
            .transpose()?;
        ensure!(value.is_some() || b3.is_some() => SchemaMissingField, &pfx,
            "assumption must carry at least one of 'value' or 'blake3'");
        out.push(Assumption {
            id,
            value,
            blake3: b3,
            survives,
            class: parse_opt_class(item, "class", &format!("{pfx}.class"))?,
        });
    }
    Ok(out)
}

fn parse_plant(val: &JsonValue) -> Result<PlantRef, RuleRejection> {
    req_obj(
        val,
        &["inputs", "model", "model_class", "policy_class"],
        "plant",
    )?;
    let model = req_non_empty_str(val, "model", "plant.model")?.into();
    let policy_class = req_blake3(val, "policy_class", "plant.policy_class")?.into();
    let model_class = parse_opt_class(val, "model_class", "plant.model_class")?;
    let mut input_classes = Vec::new();
    if let Some(inps) = val.get("inputs") {
        let arr = inps.as_arr().ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                "plant.inputs",
                "plant.inputs must be an array",
            )
        })?;
        for (i, item) in arr.iter().enumerate() {
            let pfx = format!("plant.inputs[{i}]");
            req_obj(item, &["class", "id"], &pfx)?;
            let id = req_non_empty_str(item, "id", &format!("{pfx}.id"))?.into();
            let cs = req_str(item, "class", &format!("{pfx}.class"))?;
            let c = Class::parse(cs).ok_or_else(|| {
                rej(
                    RuleId::SchemaFieldType,
                    format!("{pfx}.class"),
                    format!("invalid input class {cs:?}"),
                )
            })?;
            input_classes.push((id, c));
        }
    }
    Ok(PlantRef {
        model,
        policy_class,
        model_class,
        input_classes,
    })
}

fn parse_rational_value(
    val: &JsonValue,
    path: &str,
    limits: &Limits,
) -> Result<Rational, RuleRejection> {
    let map_err = |e: ArithError| match e {
        ArithError::LimitsExceeded { .. } => rej(RuleId::LimitsExceeded, path, e.to_string()),
        _ => rej(RuleId::NumRationalForm, path, e.to_string()),
    };
    let r = match val {
        JsonValue::Arr(_) => val.parse_rational_pair().map_err(map_err)?,
        JsonValue::Str(_) => val.parse_rational_slash().map_err(map_err)?,
        _ => {
            return err(
                RuleId::NumRationalForm,
                path,
                "expected exact rational pair [\"p\",\"q\"] or strict rational string",
            );
        }
    };
    let max_bits = limits.max_bigint_bits.min(COMPILED_LIMITS.max_bigint_bits);
    r.num()
        .check_limit(max_bits)
        .and_then(|()| r.den().check_limit(max_bits))
        .map_err(|e| rej(RuleId::LimitsExceeded, path, e.to_string()))?;
    Ok(r)
}

fn parse_rational_coord_list(
    val: &JsonValue,
    path: &str,
    limits: &Limits,
) -> Result<Vec<Rational>, RuleRejection> {
    let arr = val.as_arr().ok_or_else(|| {
        rej(
            RuleId::NumRationalForm,
            path,
            "expected rational pair [\"p\",\"q\"] or list of rational pairs",
        )
    })?;
    ensure!(!arr.is_empty() => SchemaFieldType, path, "cell bound cannot be empty");
    if arr[0].as_str().is_some() {
        return Ok(vec![parse_rational_value(val, path, limits)?]);
    }
    arr.iter()
        .enumerate()
        .map(|(i, item)| parse_rational_value(item, &format!("{path}[{i}]"), limits))
        .collect()
}

fn validate_fixed_lp_domain(val: &JsonValue, path: &str) -> Result<(), RuleRejection> {
    let entries = val
        .as_obj()
        .ok_or_else(|| rej(RuleId::KindOutOfScope, path, "LP domain must be an object"))?;
    check_closed_keys(entries, &["cell", "chart"], path)?;
    let cp = format!("{path}.cell");
    let cell = val.get("cell").ok_or_else(|| {
        rej(
            RuleId::KindOutOfScope,
            path,
            "LP domain requires a fixed cell",
        )
    })?;
    let ce = cell
        .as_obj()
        .ok_or_else(|| rej(RuleId::KindOutOfScope, &cp, "LP cell must be an object"))?;
    check_closed_keys(ce, &["closed", "hi", "lo"], &cp)?;
    ensure!(is_fixed_singleton_cell(cell) => KindOutOfScope, cp,
        "this LP profile proves only the closed singleton [0, 0] in its fixed-design chart");
    Ok(())
}

fn parse_bound_interval_box_domain(
    domain: &JsonValue,
    proof: &BundleProof,
    embedded: &[u8],
    offered: Option<&[u8]>,
    limits: &Limits,
) -> Result<Domain, RuleRejection> {
    let dag = proof.equations_dag.as_ref().ok_or_else(|| {
        rej(
            RuleId::SideEquationsMissing,
            "proof.equations_dag",
            "the actual scalar-constraint DAG must travel in the bundle",
        )
    })?;
    let query = parse_query_json(embedded, true, limits)?;
    interval_box::bind_raw_statement(&query, &proof.payload, dag, domain)?;
    if let Some(bytes) = offered {
        let offered = parse_query_json(bytes, false, limits)?;
        let od = qget(&offered, "domain", RuleId::QueryDomain, "domain")?;
        interval_box::validate_domain_shape(od, "offered_query.domain")?;
        ensure!(same_canon(od, domain) => QueryDomain, "domain",
            "offered query and bundle must contain the identical full parameter box");
        interval_box::bind_raw_statement(&offered, &proof.payload, dag, domain)?;
        ensure!(same_canon(&offered, &query) => QueryMismatch, "query.bytes",
            "offered query differs from the complete embedded constraint query");
    }
    interval_box::parse_bounded_domain(domain, limits)
}

fn parse_bound_lp_interval_domain(
    domain: &JsonValue,
    payload: &JsonValue,
    embedded: &[u8],
    offered: Option<&[u8]>,
    limits: &Limits,
) -> Result<Domain, RuleRejection> {
    let query = parse_query_json(embedded, true, limits)?;
    lp_farkas_interval::bind_raw_statement(&query, payload)?;
    lp_farkas_interval::validate_domain_shape(domain, "domain")?;
    let check_domain = |q: &JsonValue| -> Result<(), RuleRejection> {
        let qd = qget(q, "domain", RuleId::QueryDomain, "domain")?;
        lp_farkas_interval::validate_domain_shape(qd, "query.domain")?;
        ensure!(same_canon(qd, domain) => QueryDomain, "domain",
            "affine LP query and bundle must contain the identical raw interval");
        Ok(())
    };
    check_domain(&query)?;
    if let Some(bytes) = offered {
        check_domain(&parse_query_json(bytes, false, limits)?)?;
    }
    lp_farkas_interval::parse_bounded_domain(domain, limits)
}

fn parse_domain(val: &JsonValue, path: &str, limits: &Limits) -> Result<Domain, RuleRejection> {
    req_obj(val, &["cell", "chart", "closed", "unit"], path)?;
    let chart = req_non_empty_str(val, "chart", &format!("{path}.chart"))?.into();
    let cp = format!("{path}.cell");
    let cell = missing(val, "cell", &cp)?;
    req_obj(
        cell,
        &[
            "closed",
            "hi",
            "hi_closed",
            "id",
            "lo",
            "lo_closed",
            "open_ends",
            "topology",
        ],
        &cp,
    )?;
    let lo_v = missing(cell, "lo", &format!("{cp}.lo"))?;
    let hi_v = missing(cell, "hi", &format!("{cp}.hi"))?;
    let lo = parse_rational_coord_list(lo_v, &format!("{cp}.lo"), limits)?;
    let hi = parse_rational_coord_list(hi_v, &format!("{cp}.hi"), limits)?;
    ensure!(lo.len() == hi.len() => SchemaFieldType, &cp,
        format!("domain.cell.lo dim {} != hi dim {}", lo.len(), hi.len()));
    for (i, (l, h)) in lo.iter().zip(&hi).enumerate() {
        ensure!(l <= h => SchemaFieldType, &cp,
            format!("domain.cell lower bound exceeds upper bound at coord {i}"));
    }
    let closed = parse_closed_ends(cell.get("closed"), lo.len(), &format!("{cp}.closed"))?;
    Ok(Domain {
        chart,
        cell: DomainCell { lo, hi, closed },
    })
}

fn parse_closed_ends(
    opt: Option<&JsonValue>,
    dim: usize,
    path: &str,
) -> Result<Option<Vec<(bool, bool)>>, RuleRejection> {
    let Some(v) = opt else { return Ok(None) };
    let arr = v
        .as_arr()
        .ok_or_else(|| rej(RuleId::SchemaFieldType, path, "'closed' must be an array"))?;
    if arr.len() == 2 && arr[0].as_bool().is_some() && arr[1].as_bool().is_some() {
        ensure!(dim == 1 => SchemaFieldType, path, format!("1D closed marker does not match {dim}D cell"));
        return Ok(Some(vec![(
            arr[0].as_bool().unwrap(),
            arr[1].as_bool().unwrap(),
        )]));
    }
    ensure!(arr.len() == dim => SchemaFieldType, path,
        format!("closed array length {} does not match cell dimension {dim}", arr.len()));
    let mut out = Vec::with_capacity(dim);
    for (i, item) in arr.iter().enumerate() {
        let p = format!("{path}[{i}]");
        let pair = item.as_arr().ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                &p,
                "expected [lo_closed, hi_closed] booleans",
            )
        })?;
        ensure!(pair.len() == 2 => SchemaFieldType, &p, "expected 2 booleans for [lo_closed, hi_closed]");
        let a = pair[0]
            .as_bool()
            .ok_or_else(|| rej(RuleId::SchemaFieldType, format!("{p}[0]"), "expected bool"))?;
        let b = pair[1]
            .as_bool()
            .ok_or_else(|| rej(RuleId::SchemaFieldType, format!("{p}[1]"), "expected bool"))?;
        out.push((a, b));
    }
    Ok(Some(out))
}

fn parse_opt_str_list(opt: Option<&JsonValue>, path: &str) -> Result<Vec<String>, RuleRejection> {
    let Some(v) = opt else { return Ok(Vec::new()) };
    let arr = v.as_arr().ok_or_else(|| {
        rej(
            RuleId::SchemaFieldType,
            path,
            format!("{path:?} must be an array of strings"),
        )
    })?;
    arr.iter()
        .enumerate()
        .map(|(i, item)| {
            item.as_str().map(str::to_string).ok_or_else(|| {
                rej(
                    RuleId::SchemaFieldType,
                    format!("{path}[{i}]"),
                    "entry must be a string",
                )
            })
        })
        .collect()
}

fn parse_proof_structure(
    val: &JsonValue,
) -> Result<(BundleProof, Option<&JsonValue>), RuleRejection> {
    req_obj(
        val,
        &[
            "equations_dag",
            "kind",
            "payload",
            "primitive_equations",
            "receipt",
            "required_side_conditions",
            "side_conditions",
            "version",
        ],
        "proof",
    )?;
    let kind = req_non_empty_str(val, "kind", "proof.kind")?.into();
    let version = val
        .get("version")
        .ok_or_else(|| {
            rej(
                RuleId::SchemaMissingField,
                "proof.version",
                "missing required integer field 'proof.version'",
            )
        })?
        .as_i64()
        .filter(|&n| n >= 1 && n <= i64::from(u32::MAX))
        .map(|n| n as u32)
        .ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                "proof.version",
                "'proof.version' must be a positive integer >= 1",
            )
        })?;
    let raw_eqs = val.get("primitive_equations");
    let primitive_equations = parse_opt_str_list(raw_eqs, "proof.primitive_equations")?;
    let payload = val.get("payload").ok_or_else(|| {
        rej(
            RuleId::SchemaMissingField,
            "proof.payload",
            "missing required object 'proof.payload'",
        )
    })?;
    ensure!(payload.as_obj().is_some() => SchemaFieldType, "proof.payload", "'proof.payload' must be a JSON object");
    let side_conditions = match val.get("side_conditions") {
        None => Vec::new(),
        Some(v) => v
            .as_arr()
            .ok_or_else(|| {
                rej(
                    RuleId::SchemaFieldType,
                    "proof.side_conditions",
                    "'proof.side_conditions' must be an array",
                )
            })?
            .to_vec(),
    };
    let required_side_conditions = parse_opt_str_list(
        val.get("required_side_conditions"),
        "proof.required_side_conditions",
    )?;
    Ok((
        BundleProof {
            kind,
            version,
            primitive_equations,
            equations_dag: val.get("equations_dag").cloned(),
            payload: payload.clone(),
            side_conditions,
            required_side_conditions,
        },
        raw_eqs,
    ))
}

fn parse_checker(val: &JsonValue) -> Result<CheckerRef, RuleRejection> {
    req_obj(val, &["build", "name", "registry", "version"], "checker")?;
    Ok(CheckerRef {
        name: req_str(val, "name", "checker.name")?.into(),
        build: req_str(val, "build", "checker.build")?.into(),
    })
}

fn parse_expected_verdict(val: &JsonValue) -> Result<ExpectedVerdict, RuleRejection> {
    match val.as_str() {
        Some("accept") => Ok(ExpectedVerdict::Accept),
        Some("reject") => Ok(ExpectedVerdict::Reject),
        Some(s) => err(
            RuleId::SchemaFieldType,
            "expected_verdict",
            format!("invalid expected_verdict {s:?} (expected accept|reject)"),
        ),
        None => err(
            RuleId::SchemaFieldType,
            "expected_verdict",
            "'expected_verdict' must be a string",
        ),
    }
}

fn parse_lineage(val: &JsonValue) -> Result<Lineage, RuleRejection> {
    req_obj(
        val,
        &[
            "alpha_spend",
            "merkle_root",
            "parent_hashes",
            "receipt_hash",
        ],
        "lineage",
    )?;
    let merkle_root = req_str(val, "merkle_root", "lineage.merkle_root")?.to_string();
    ensure!(merkle_root.is_empty() || is_blake3_hex(&merkle_root) => SchemaFieldType,
        "lineage.merkle_root",
        "lineage.merkle_root must be empty or a 64-character lowercase hex BLAKE3 digest");
    Ok(Lineage {
        merkle_root,
        alpha_spend: req_arr_field(val, "alpha_spend", "lineage.alpha_spend")?.to_vec(),
    })
}

fn validate_authorization_flags(opt: Option<&JsonValue>) -> Result<NoAuthorization, RuleRejection> {
    let val = opt.ok_or_else(|| {
        rej(
            RuleId::FlagsMissing,
            "authorization",
            "missing required 'authorization' object (absence is never read as false)",
        )
    })?;
    req_obj(val, AUTHORIZATION_FLAGS, "authorization")?;
    let mut parsed = [false; 3];
    for (idx, &flag) in AUTHORIZATION_FLAGS.iter().enumerate() {
        let p = format!("authorization.{flag}");
        let b = val
            .get(flag)
            .ok_or_else(|| {
                rej(
                    RuleId::FlagsMissing,
                    &p,
                    format!("missing required no-authorization flag {flag:?}"),
                )
            })?
            .as_bool()
            .ok_or_else(|| {
                rej(
                    RuleId::SchemaFieldType,
                    &p,
                    format!("authorization flag {flag:?} must be boolean false"),
                )
            })?;
        ensure!(!b => FlagsTrue, p,
            format!("authorization flag {flag:?} is true; no code path authorizes execution or hardware"));
        parsed[idx] = b;
    }
    Ok(NoAuthorization {
        execution_authorized: parsed[0],
        hardware_safety_signoff: parsed[1],
        sim_to_real_certified: parsed[2],
    })
}

fn validate_r5_intervals_in_value(
    val: &JsonValue,
    path: &str,
    limits: &Limits,
) -> Result<(), RuleRejection> {
    match val {
        JsonValue::Obj(entries) => {
            if str_at(val, "kind") == Some("interval")
                || (val.get("lo").is_some() && val.get("hi").is_some())
            {
                let ok = str_at(val, "impl").is_some_and(|s| !s.trim().is_empty())
                    && val
                        .get("precision")
                        .and_then(JsonValue::as_i64)
                        .is_some_and(|p| p >= 1);
                ensure!(ok => NumIntervalDecl, path,
                    "outward-rounded interval must declare non-empty 'impl' and positive integer 'precision' (R5)");
                let lo = parse_rational_value(
                    val.get("lo").ok_or_else(|| {
                        rej(
                            RuleId::NumIntervalDecl,
                            format!("{path}.lo"),
                            "interval missing 'lo' bound",
                        )
                    })?,
                    &format!("{path}.lo"),
                    limits,
                )?;
                let hi = parse_rational_value(
                    val.get("hi").ok_or_else(|| {
                        rej(
                            RuleId::NumIntervalDecl,
                            format!("{path}.hi"),
                            "interval missing 'hi' bound",
                        )
                    })?,
                    &format!("{path}.hi"),
                    limits,
                )?;
                ensure!(lo <= hi => NumIntervalDecl, path, "interval lower bound exceeds upper bound");
                return Ok(());
            }
            for (k, v) in entries {
                let cp = format!("{path}.{k}");
                if k == "forces_newton" || k.starts_with("forces_newton_") || k == "multipliers" {
                    validate_nested_rationals(v, &cp, limits)?;
                } else {
                    validate_r5_intervals_in_value(v, &cp, limits)?;
                }
            }
            Ok(())
        }
        JsonValue::Arr(items) => {
            for (i, item) in items.iter().enumerate() {
                validate_r5_intervals_in_value(item, &format!("{path}[{i}]"), limits)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn validate_nested_rationals(
    val: &JsonValue,
    path: &str,
    limits: &Limits,
) -> Result<(), RuleRejection> {
    if matches!(val, JsonValue::Str(_)) {
        parse_rational_value(val, path, limits)?;
        return Ok(());
    }
    let arr = val
        .as_arr()
        .ok_or_else(|| rej(RuleId::NumRationalForm, path, "expected array of rationals"))?;
    ensure!(!arr.is_empty() => NumRationalForm, path, "rational array cannot be empty");
    if arr.len() == 2
        && arr
            .iter()
            .all(|x| x.as_str().is_some_and(|s| !s.contains('/')))
    {
        parse_rational_value(val, path, limits)?;
        return Ok(());
    }
    for (i, item) in arr.iter().enumerate() {
        validate_nested_rationals(item, &format!("{path}[{i}]"), limits)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn validate_query_match(
    offered_query_bytes: &[u8],
    claim: &ClaimStatement,
    domain: &Domain,
    assumptions: &[Assumption],
    plant: &PlantRef,
    limits: &Limits,
    raw_domain: &JsonValue,
    prebound_domain: bool,
) -> Result<Vec<Assumption>, RuleRejection> {
    let q_val = parse_query_json(offered_query_bytes, false, limits)?;
    ensure!(q_val.as_obj().is_some() => QueryMismatch, "query.bytes", "offered query must be a JSON object");
    let q_quantifiers = extract_query_quantifiers(&q_val)?;
    ensure!(q_quantifiers == claim.quantifiers => QueryPrefix, "claim.quantifiers",
        format!("bundle quantifier prefix {:?} does not match offered query prefix {q_quantifiers:?}", claim.quantifiers));
    let q_dom = qget(&q_val, "domain", RuleId::QueryDomain, "domain")?;
    let dom_ok = if prebound_domain {
        same_canon(q_dom, raw_domain)
    } else {
        same_canon(q_dom, raw_domain)
            && parse_domain(q_dom, "offered_query.domain", limits).map_err(|e| {
                rej(
                    RuleId::QueryDomain,
                    "domain",
                    format!("offered query domain invalid: {}", e.message),
                )
            })? == *domain
    };
    ensure!(dom_ok => QueryDomain, "domain", "bundle domain does not match offered query domain");
    let q_av = qget(
        &q_val,
        "assumptions",
        RuleId::QueryAssumptions,
        "assumptions",
    )?;
    let q_assumptions = parse_assumptions(q_av).map_err(|e| {
        rej(
            RuleId::QueryAssumptions,
            "assumptions",
            format!("offered query assumptions invalid: {}", e.message),
        )
    })?;
    ensure!(assumption_sets_compatible(assumptions, &q_assumptions) => QueryAssumptions, "assumptions",
        "bundle assumption set does not match offered query assumption set");
    if !crate::planted!(crate::planted::CATALOG, "nc-omit-policy-class") {
        let q_pc = qget(
            &q_val,
            "policy_class",
            RuleId::QueryPolicyClass,
            "plant.policy_class",
        )?;
        let recomp = blake3::hash_hex(serialize_canonical(q_pc).as_bytes());
        ensure!(plant.policy_class == recomp => QueryPolicyClass, "plant.policy_class",
            format!("bundle plant.policy_class {:?} does not match recomputed digest {recomp:?} of offered query policy_class", plant.policy_class));
    }
    Ok(q_assumptions)
}

fn extract_query_quantifiers(q_val: &JsonValue) -> Result<Vec<String>, RuleRejection> {
    let arr = q_val
        .get("quantifiers")
        .and_then(JsonValue::as_arr)
        .ok_or_else(|| {
            rej(
                RuleId::QueryPrefix,
                "claim.quantifiers",
                "offered query is missing 'quantifiers' array",
            )
        })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(s) = item.as_str() {
            out.push(s.into());
        } else if let Some(q) = str_at(item, "q") {
            let var = str_at(item, "var").unwrap_or("");
            let scope = str_at(item, "scope").unwrap_or("");
            let canonical = match (q, var, scope) {
                ("exists", "policy", "per-nominal-design") => {
                    "exists_causal_policy_per_design".into()
                }
                ("forall", "world", _) => "forall_admitted_worlds".into(),
                ("forall", "execution", _) => "forall_admitted_executions".into(),
                _ if scope.is_empty() => format!("{q}_{var}"),
                _ => format!("{q}_{var}_{scope}"),
            };
            out.push(canonical);
        } else {
            return err(
                RuleId::QueryPrefix,
                "claim.quantifiers",
                "offered query contains malformed quantifier entry",
            );
        }
    }
    Ok(out)
}

/// Check that `bundle_assumptions` match `query_assumptions` on core identity and never
/// drop or weaken (upgrade) a `class` declared on a query assumption (bundle-side tightening
/// from `None` to `Some(bc)` or `Some(qc)` to `Some(bc <= qc)` remains allowed).
fn assumption_sets_compatible(
    bundle_assumptions: &[Assumption],
    query_assumptions: &[Assumption],
) -> bool {
    if bundle_assumptions.len() != query_assumptions.len() {
        return false;
    }
    let key = |x: &Assumption| {
        (
            (
                x.id.clone(),
                x.survives,
                x.value.as_ref().map(serialize_canonical),
                x.blake3.clone(),
            ),
            x.class,
        )
    };
    let (mut sb, mut sq): (Vec<_>, Vec<_>) = (
        bundle_assumptions.iter().map(key).collect(),
        query_assumptions.iter().map(key).collect(),
    );
    sb.sort();
    sq.sort();
    sb.iter().zip(sq.iter()).all(|((kb, cb), (kq, cq))| {
        kb == kq
            && match (cb, cq) {
                (Some(bc), Some(qc)) => bc <= qc,
                (None, Some(_)) => false,
                (_, None) => true,
            }
    })
}

fn validate_side_conditions(kind_row: &KindRow, proof: &BundleProof) -> Result<(), RuleRejection> {
    let kind_requires = !kind_row.requires_side_conditions().is_empty()
        || matches!(
            kind_row.name(),
            "partition" | "monotone-transport" | "symmetry-transport" | "composition"
        );
    ensure!(!kind_requires || !proof.side_conditions.is_empty() => SideMissing, "proof.side_conditions",
        format!("proof kind {:?} requires side-condition sub-certificates", kind_row.name()));
    if !proof.required_side_conditions.is_empty() {
        let present: BTreeSet<&str> = proof
            .side_conditions
            .iter()
            .filter_map(|v| v.as_str().or_else(|| str_at(v, "id")))
            .collect();
        for req in &proof.required_side_conditions {
            ensure!(present.contains(req.as_str()) => SideMissing, "proof.side_conditions",
                format!("missing required side-condition sub-certificate {req:?}"));
        }
    }
    Ok(())
}

fn validate_typed_fields(
    payload: &JsonValue,
    defs: &Definitions,
    limits: &Limits,
) -> Result<(), RuleRejection> {
    let Some(entries) = payload.as_obj() else {
        return Ok(());
    };
    if let Some(forces) = payload.get("forces_newton").and_then(JsonValue::as_arr)
        && !defs.ports_ordered.is_empty()
    {
        ensure!(forces.len() == defs.ports_ordered.len() => FieldType, "proof.payload.forces_newton",
            format!("forces_newton length {} does not match definitions.ports_ordered length {}",
                forces.len(), defs.ports_ordered.len()));
    }
    let fm = payload
        .get("first_moment")
        .map(|v| {
            validate_typed_physical_vector(
                v,
                "proof.payload.first_moment",
                "first-moment",
                2,
                &["N*m", "N·m"],
                defs,
                limits,
            )
        })
        .transpose()?
        .map(|v| [v[0].clone(), v[1].clone()]);
    if let Some(tq_val) = payload.get("torque") {
        let tq = validate_typed_physical_vector(
            tq_val,
            "proof.payload.torque",
            "torque",
            3,
            &["N*m", "N·m"],
            defs,
            limits,
        )?;
        if let Some([px, py]) = &fm
            && defs.frame.contains("+z up")
        {
            ensure!(tq[0] == *py && tq[1] == px.negate() && tq[2] == Rational::zero() =>
                FieldType, "proof.payload.torque",
                "torque vector disagrees with first_moment under +z up sign convention: expected (P_y, -P_x, 0)");
        }
    }
    for (k, v) in entries {
        if k != "torque"
            && k != "first_moment"
            && v.as_obj().is_some()
            && v.get("quantity").is_some()
        {
            validate_typed_field_metadata(v, &format!("proof.payload.{k}"), None, None, defs)?;
        }
    }
    Ok(())
}

fn validate_typed_field_metadata(
    val: &JsonValue,
    path: &str,
    expected_quantity: Option<&str>,
    allowed_units: Option<&[&str]>,
    defs: &Definitions,
) -> Result<(), RuleRejection> {
    ensure!(val.as_obj().is_some() => FieldType, path,
        format!("typed physical field {path:?} must be an object declaring quantity, frame, origin, sign, unit, and value"));
    for req in ["quantity", "frame", "origin", "sign", "unit"] {
        ensure!(str_at(val, req).is_some_and(|s| !s.trim().is_empty()) => FieldType, path,
            format!("typed field {path:?} is missing non-empty string {req:?} (R1)"));
    }
    ensure!(val.get("value").is_some() => FieldType, path, format!("typed field {path:?} is missing 'value'"));
    let (qty, frame, unit) = (
        str_at(val, "quantity").unwrap(),
        str_at(val, "frame").unwrap(),
        str_at(val, "unit").unwrap(),
    );
    if let Some(eq) = expected_quantity {
        ensure!(qty == eq => FieldType, path, format!("expected quantity {eq:?} at {path:?}, found {qty:?}"));
    }
    ensure!(frame == defs.frame => FieldType, path,
        format!("field frame {frame:?} does not match definitions.frame {:?}", defs.frame));
    ensure!(!(defs.units == "SI" && NON_SI_UNITS.contains(&unit)) => FieldType, path,
        format!("non-SI unit {unit:?} is incompatible with definitions.units=\"SI\""));
    if let Some(allowed) = allowed_units {
        ensure!(allowed.contains(&unit) => FieldType, path,
            format!("unit {unit:?} is not permitted for {path:?} (expected one of {allowed:?})"));
    }
    Ok(())
}

fn validate_typed_physical_vector(
    val: &JsonValue,
    path: &str,
    expected_quantity: &str,
    expected_dim: usize,
    allowed_units: &[&str],
    defs: &Definitions,
    limits: &Limits,
) -> Result<Vec<Rational>, RuleRejection> {
    validate_typed_field_metadata(
        val,
        path,
        Some(expected_quantity),
        Some(allowed_units),
        defs,
    )?;
    let arr = val.get("value").and_then(JsonValue::as_arr).ok_or_else(|| {
        rej(
            RuleId::FieldType,
            path,
            format!("typed vector field {path:?} value must be a {expected_dim}-element rational vector"),
        )
    })?;
    ensure!(arr.len() == expected_dim => FieldType, path,
        format!("typed field {path:?} ({expected_quantity}) expects {expected_dim} components, got {}", arr.len()));
    arr.iter()
        .enumerate()
        .map(|(i, item)| parse_rational_value(item, &format!("{path}.value[{i}]"), limits))
        .collect()
}

fn validate_cost_bounds_opt(
    opt: Option<&JsonValue>,
    path: &str,
    limits: &Limits,
) -> Result<Option<CostBounds>, RuleRejection> {
    let Some(val) = opt else { return Ok(None) };
    let entries = val.as_obj().ok_or_else(|| {
        rej(
            RuleId::ClaimMinimumUnbounded,
            path,
            "cost_bounds must be an object",
        )
    })?;
    check_closed_keys(
        entries,
        &[
            "attained",
            "bound",
            "candidate",
            "gap",
            "incumbent",
            "lower_bound",
            "lower_bound_proof",
            "strict",
            "unit",
        ],
        path,
    )?;
    let attained = val
        .get("attained")
        .and_then(JsonValue::as_bool)
        .ok_or_else(|| {
            rej(
                RuleId::ClaimMinimumUnbounded,
                format!("{path}.attained"),
                "cost_bounds requires boolean 'attained' (R3)",
            )
        })?;
    let strict = match val.get("strict") {
        None => false,
        Some(v) => v.as_bool().ok_or_else(|| {
            rej(
                RuleId::SchemaFieldType,
                format!("{path}.strict"),
                "'strict' must be boolean",
            )
        })?,
    };
    let unit = req_non_empty_str(val, "unit", &format!("{path}.unit"))?.into();
    let req_rat = |k: &str, msg: &str| -> Result<Rational, RuleRejection> {
        let p = format!("{path}.{k}");
        parse_rational_value(
            val.get(k)
                .ok_or_else(|| rej(RuleId::ClaimMinimumUnbounded, &p, msg))?,
            &p,
            limits,
        )
    };
    if attained {
        ensure!(!strict => ClaimMinimumUnbounded, path,
            "an open/strict threshold cannot be claimed as attained (R3, CX-114)");
        let incumbent = req_rat(
            "incumbent",
            "attained minimum requires 'incumbent' value (R3)",
        )?;
        let lower_bound = req_rat(
            "lower_bound",
            "attained minimum requires a checked matching 'lower_bound' (R3)",
        )?;
        ensure!(incumbent == lower_bound => ClaimMinimumUnbounded, path,
            "attained minimum incumbent does not equal lower_bound (R3)");
        let gap = match val.get("gap") {
            None => Some(Rational::zero()),
            Some(gv) => {
                let g = parse_rational_value(gv, &format!("{path}.gap"), limits)?;
                ensure!(g.is_zero() => ClaimMinimumUnbounded, format!("{path}.gap"), "attained minimum must have zero gap");
                Some(g)
            }
        };
        Ok(Some(CostBounds {
            attained: true,
            strict: false,
            unit,
            incumbent: Some(incumbent),
            lower_bound: Some(lower_bound),
            bound: None,
            candidate: None,
            gap,
        }))
    } else {
        ensure!(strict => ClaimMinimumUnbounded, format!("{path}.strict"),
            "unattained open threshold must set strict=true (R3, CX-114)");
        let bound = req_rat("bound", "open threshold requires 'bound' (R3)")?;
        let candidate = req_rat(
            "candidate",
            "open threshold requires a feasible 'candidate' (R3)",
        )?;
        let gap = req_rat("gap", "open threshold requires a positive 'gap' (R3)")?;
        ensure!(gap.is_positive() => ClaimMinimumUnbounded, format!("{path}.gap"),
            "open threshold gap must be strictly positive (R3)");
        let diff = bound
            .sub(&candidate)
            .map_err(|e| rej(RuleId::LimitsExceeded, format!("{path}.gap"), e.to_string()))?
            .abs();
        ensure!(diff == gap => ClaimMinimumUnbounded, format!("{path}.gap"),
            "open threshold gap does not equal |bound - candidate| (R3)");
        Ok(Some(CostBounds {
            attained: false,
            strict: true,
            unit,
            incumbent: None,
            lower_bound: None,
            bound: Some(bound),
            candidate: Some(candidate),
            gap: Some(gap),
        }))
    }
}

fn validate_unresolved_mass_opt(
    opt: Option<&JsonValue>,
    path: &str,
    limits: &Limits,
) -> Result<Option<UnresolvedMass>, RuleRejection> {
    let Some(val) = opt else { return Ok(None) };
    let entries = val.as_obj().ok_or_else(|| {
        rej(
            RuleId::ClaimMassWithoutWeighting,
            path,
            "unresolved_mass must be an object declaring a caller-supplied 'weighting' and 'value' (R4)",
        )
    })?;
    check_closed_keys(entries, &["value", "weighting"], path)?;
    let weighting = val.get("weighting").ok_or_else(|| {
        rej(
            RuleId::ClaimMassWithoutWeighting,
            format!("{path}.weighting"),
            "unresolved_mass requires a supplied 'weighting' (R4)",
        )
    })?;
    let w_ok = match weighting {
        JsonValue::Str(s) => !s.trim().is_empty(),
        JsonValue::Obj(m) => !m.is_empty(),
        _ => false,
    };
    ensure!(w_ok => ClaimMassWithoutWeighting, format!("{path}.weighting"),
        "unresolved_mass weighting must be a non-empty string or object (R4)");
    let value = val.get("value").ok_or_else(|| {
        rej(
            RuleId::SchemaMissingField,
            format!("{path}.value"),
            "unresolved_mass requires 'value'",
        )
    })?;
    if value.as_obj().is_some() {
        let is_iv = value.get("lo").is_some()
            && value.get("hi").is_some()
            && str_at(value, "impl").is_some_and(|s| !s.trim().is_empty())
            && value
                .get("precision")
                .and_then(JsonValue::as_i64)
                .is_some_and(|p| p >= 1);
        ensure!(is_iv => SchemaFieldType, format!("{path}.value"),
            "unresolved_mass object value must be a declared R5 interval in [0, 1]");
        let lo = parse_rational_value(
            value.get("lo").unwrap(),
            &format!("{path}.value.lo"),
            limits,
        )?;
        let hi = parse_rational_value(
            value.get("hi").unwrap(),
            &format!("{path}.value.hi"),
            limits,
        )?;
        ensure!(lo <= hi && !lo.is_negative() && hi <= Rational::one() => SchemaFieldType,
            format!("{path}.value"), "unresolved_mass interval bounds must satisfy 0 <= lo <= hi <= 1");
    } else {
        let r = parse_rational_value(value, &format!("{path}.value"), limits)?;
        ensure!(!r.is_negative() && r <= Rational::one() => SchemaFieldType, format!("{path}.value"),
            "unresolved_mass probability value must lie in [0, 1]");
    }
    Ok(Some(UnresolvedMass {
        weighting: weighting.clone(),
        value: value.clone(),
    }))
}
