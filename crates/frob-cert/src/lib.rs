#![forbid(unsafe_code)]
//! Independent std-only certificate auditor crate for FrankenRobotics (BD-026).

#[cfg(all(
    any(feature = "conformance", feature = "planted"),
    not(debug_assertions)
))]
compile_error!("frob-cert conformance and planted features are forbidden in release builds");

pub mod bigint;
pub mod blake3;
pub mod interval;
pub mod json;
pub mod kinds;
pub mod limits;
#[cfg(feature = "planted")]
pub mod planted;
pub mod rational;
pub mod schema;

#[macro_export]
macro_rules! planted {
    ($catalog:expr, $id:expr) => {{
        #[cfg(feature = "planted")]
        {
            $crate::planted::is_active(&$catalog, $id)
        }
        #[cfg(not(feature = "planted"))]
        {
            false
        }
    }};
}

use crate::interval::INTERVAL_IMPL_ID;
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{
    CheckVerdict, Class, check_class_cap, dispatch, lookup, lookup_version, scope_for_claim_kind,
};
use crate::kinds::rules::{REFUSAL_UNKNOWN_PROOF_KIND, RuleId};
use crate::limits::{COMPILED_LIMITS, Limits, RULE_KIND_UNKNOWN};

pub const AUDITOR_NAME: &str = "frob-verify";
pub const AUDITOR_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const TRUSTED_BASE_LINE: &str = concat!(
    "trusted base: frob-verify ",
    env!("CARGO_PKG_VERSION"),
    "; Rust standard library; no third-party dependencies"
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Accept,
    Reject {
        rule: &'static str,
        refusal: Option<&'static str>,
        path: String,
        message: String,
    },
    Unsupported {
        kind: String,
        message: String,
    },
}

impl Verdict {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Reject { .. } => "reject",
            Self::Unsupported { .. } => "unsupported",
        }
    }
    pub fn is_accept(&self) -> bool {
        matches!(self, Self::Accept)
    }
    pub fn is_reject(&self) -> bool {
        matches!(self, Self::Reject { .. })
    }
    pub fn is_unsupported(&self) -> bool {
        matches!(self, Self::Unsupported { .. })
    }
}

fn v_reject(
    rule: &'static str,
    refusal: Option<&'static str>,
    path: impl Into<String>,
    message: impl Into<String>,
) -> Verdict {
    Verdict::Reject {
        rule,
        refusal,
        path: path.into(),
        message: message.into(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReport {
    pub blake3_hex: String,
    pub domain_blake3_hex: Option<String>,
    pub schema: Option<String>,
    pub kind: Option<String>,
    pub claim_class: Option<Class>,
    pub equations_reviewed: Option<bool>,
    pub declared_merkle_root: Option<String>,
    pub recomputed_values: Option<JsonValue>,
    pub verdict: Verdict,
    pub limits: Limits,
    pub interval_impl: &'static str,
    pub trusted_base: &'static str,
    pub canonical_bytes: Option<Vec<u8>>,
}

impl AuditReport {
    fn early_reject(blake3_hex: String, limits: Limits, verdict: Verdict) -> Self {
        Self {
            blake3_hex,
            domain_blake3_hex: None,
            schema: None,
            kind: None,
            claim_class: None,
            equations_reviewed: None,
            declared_merkle_root: None,
            recomputed_values: None,
            verdict,
            limits,
            interval_impl: INTERVAL_IMPL_ID,
            trusted_base: TRUSTED_BASE_LINE,
            canonical_bytes: None,
        }
    }
}

pub fn audit_bytes(bytes: &[u8]) -> AuditReport {
    audit_bytes_with_query(bytes, None, COMPILED_LIMITS, false)
}

pub fn audit_bytes_with_options(bytes: &[u8], limits: Limits, canonical_only: bool) -> AuditReport {
    audit_bytes_with_query(bytes, None, limits, canonical_only)
}

pub fn audit_bytes_with_query(
    bytes: &[u8],
    offered_query_bytes: Option<&[u8]>,
    limits: Limits,
    canonical_only: bool,
) -> AuditReport {
    let blake3_hex = blake3::hash_hex(bytes);
    if canonical_only && offered_query_bytes.is_some() {
        return AuditReport::early_reject(
            blake3_hex,
            limits,
            v_reject(
                RuleId::QueryMismatch.as_str(),
                RuleId::QueryMismatch.refusal_code(),
                "query.bytes",
                "canonical-only mode cannot verify an offered query",
            ),
        );
    }
    let parsed = match parse_canonical(bytes, &limits) {
        Ok(v) => v,
        Err(e) => {
            return AuditReport::early_reject(
                blake3_hex,
                limits,
                v_reject(e.rule, e.refusal, e.path, e.message),
            );
        }
    };
    let canonical_bytes = serialize_canonical(&parsed).into_bytes();
    let schema = parsed
        .get("schema")
        .and_then(JsonValue::as_str)
        .map(str::to_string);
    let domain_blake3_hex = schema
        .as_deref()
        .map(|s| blake3::domain_hash_hex(s, &canonical_bytes));

    let mut recomputed_values = None;
    let (kind, claim_class, equations_reviewed, declared_merkle_root, verdict) = if canonical_only {
        (
            extract_kind(&parsed).ok().flatten(),
            None,
            None,
            None,
            Verdict::Accept,
        )
    } else if parsed.get("schema").is_some() || offered_query_bytes.is_some() {
        let extracted_kind = extract_kind(&parsed).ok().flatten();
        match schema::validate_bundle_value(&parsed, offered_query_bytes, &limits) {
            Ok(validated) => {
                let cc = Some(validated.bundle.claim.class);
                let rev = validated
                    .bundle
                    .review
                    .as_ref()
                    .map(|r| r.equations_reviewed);
                let mr = Some(validated.bundle.lineage.merkle_root.clone());
                let k = Some(validated.bundle.proof.kind.clone());
                let (v, values) = schema::dispatch_validated_with_values(&validated, &limits);
                recomputed_values = values;
                (k, cc, rev, mr, v)
            }
            Err(r) => (
                extracted_kind,
                None,
                None,
                None,
                v_reject(r.rule.as_str(), r.refusal, r.path, r.message),
            ),
        }
    } else {
        let (k, v) = dispatch_m0_kind(&parsed, schema.as_deref());
        (k, None, None, None, v)
    };

    AuditReport {
        blake3_hex,
        domain_blake3_hex,
        schema,
        kind,
        claim_class,
        equations_reviewed,
        declared_merkle_root,
        recomputed_values,
        verdict,
        limits,
        interval_impl: INTERVAL_IMPL_ID,
        trusted_base: TRUSTED_BASE_LINE,
        canonical_bytes: Some(canonical_bytes),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSetSummary {
    pub merkle_root: Option<String>,
    pub recomputed: bool,
    pub level_widths: Vec<usize>,
    pub class: Option<Class>,
    pub weakest_entry: Option<usize>,
    pub rule: Option<&'static str>,
    pub refusal: Option<&'static str>,
    pub path: Option<String>,
    pub message: Option<String>,
}

impl BundleSetSummary {
    fn failure(
        class: Option<Class>,
        weakest_entry: Option<usize>,
        rule: &'static str,
        refusal: Option<&'static str>,
        path: String,
        message: String,
    ) -> Self {
        Self {
            merkle_root: None,
            recomputed: false,
            level_widths: Vec::new(),
            class,
            weakest_entry,
            rule: Some(rule),
            refusal,
            path: Some(path),
            message: Some(message),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSetReport {
    pub reports: Vec<AuditReport>,
    pub set: Option<BundleSetSummary>,
    pub overall: &'static str,
}

pub fn audit_set_with_query(
    inputs: &[&[u8]],
    offered_query_bytes: Option<&[u8]>,
    limits: Limits,
    canonical_only: bool,
) -> BundleSetReport {
    let mut reports: Vec<AuditReport> = inputs
        .iter()
        .map(|bytes| audit_bytes_with_query(bytes, offered_query_bytes, limits, canonical_only))
        .collect();
    let labels: Vec<String> = (0..reports.len())
        .map(|i| format!("bundles[{i}]"))
        .collect();
    let set = finalize_bundle_set_reports(
        &mut reports,
        &labels,
        offered_query_bytes,
        limits,
        canonical_only,
    );
    let overall = overall_verdict(&reports, set.as_ref());
    BundleSetReport {
        reports,
        set,
        overall,
    }
}

pub fn overall_verdict(reports: &[AuditReport], set: Option<&BundleSetSummary>) -> &'static str {
    let any_reject =
        reports.iter().any(|r| r.verdict.is_reject()) || set.is_some_and(|s| s.rule.is_some());
    if any_reject {
        "reject"
    } else if reports.iter().any(|r| r.verdict.is_unsupported()) {
        "unsupported"
    } else {
        "accept"
    }
}

pub fn finalize_bundle_set_reports(
    reports: &mut [AuditReport],
    labels: &[String],
    offered_query_bytes: Option<&[u8]>,
    limits: Limits,
    canonical_only: bool,
) -> Option<BundleSetSummary> {
    if canonical_only || reports.is_empty() {
        return None;
    }
    if !reports
        .iter()
        .any(|r| r.schema.as_deref() == Some(schema::BUNDLE_SCHEMA_VERSION))
    {
        return None;
    }
    if reports.len() == 1 {
        return Some(BundleSetSummary {
            merkle_root: reports[0].declared_merkle_root.clone(),
            recomputed: false,
            level_widths: vec![1],
            class: reports[0].claim_class,
            weakest_entry: reports[0].claim_class.map(|_| 0),
            rule: None,
            refusal: None,
            path: None,
            message: None,
        });
    }
    for rep in reports.iter_mut() {
        if rep.schema.as_deref() != Some(schema::BUNDLE_SCHEMA_VERSION) && !rep.verdict.is_reject()
        {
            let r = match rep.canonical_bytes.as_deref() {
                Some(canon) => schema::validate_bundle_bytes(canon, offered_query_bytes, &limits)
                    .err()
                    .unwrap_or_else(|| {
                        schema::RuleRejection::new(
                            RuleId::SchemaMissingField,
                            "schema",
                            "missing required field 'schema'",
                        )
                    }),
                None => schema::RuleRejection::new(
                    RuleId::SchemaFieldType,
                    "$",
                    "non-bundle input lacks canonical bytes for frob.cert/1 bundle set",
                ),
            };
            rep.verdict = v_reject(
                r.rule.as_str(),
                r.refusal,
                r.path,
                format!(
                    "{} (incompatible non-bundle input in frob.cert/1 set)",
                    r.message
                ),
            );
        }
    }
    for (idx, rep) in reports.iter().enumerate() {
        if rep.declared_merkle_root.is_none() {
            let label = labels.get(idx).map(String::as_str).unwrap_or("bundle");
            let (rule, refusal, ep, em) = match &rep.verdict {
                Verdict::Reject {
                    rule,
                    refusal,
                    path,
                    message,
                } => (*rule, *refusal, path.as_str(), message.as_str()),
                _ => (
                    RuleId::SchemaMissingField.as_str(),
                    None,
                    "schema",
                    "bundle is missing validated frob.cert/1 envelope for set verification",
                ),
            };
            return Some(BundleSetSummary::failure(
                None,
                None,
                rule,
                refusal,
                schema::qualify_bundle_path(idx, ep),
                format!("{label}: {em}"),
            ));
        }
    }
    let classes: Vec<Class> = reports.iter().filter_map(|r| r.claim_class).collect();
    let (weak_class, weak_idx) = if classes.len() == reports.len() {
        schema::set_weakest_class(&classes).map_or((None, None), |(c, i)| (Some(c), Some(i)))
    } else {
        (None, None)
    };
    let mut leaves = Vec::with_capacity(reports.len());
    for (idx, rep) in reports.iter().enumerate() {
        let Some(canon) = &rep.canonical_bytes else {
            return Some(BundleSetSummary::failure(
                weak_class,
                weak_idx,
                RuleId::SchemaFieldType.as_str(),
                None,
                format!("bundles[{idx}]"),
                "bundle lacks canonical bytes for Merkle leaf".into(),
            ));
        };
        match schema::bundle_bytes_leaf_digest(canon) {
            Ok(d) => leaves.push(d),
            Err(e) => {
                return Some(BundleSetSummary::failure(
                    weak_class,
                    weak_idx,
                    e.rule.as_str(),
                    e.refusal,
                    schema::qualify_bundle_path(idx, &e.path),
                    e.message,
                ));
            }
        }
    }
    match schema::compute_merkle_root(&leaves) {
        Ok(tree) => {
            let mismatch = reports.iter().enumerate().find_map(|(idx, rep)| {
                rep.declared_merkle_root
                    .as_ref()
                    .filter(|d| *d != &tree.root_hex)
                    .map(|decl| {
                        let label = labels.get(idx).map(String::as_str).unwrap_or("bundle");
                        (
                            RuleId::HashMerkleRoot.as_str(),
                            format!("bundles[{idx}].lineage.merkle_root"),
                            format!(
                                "{label}: declared merkle_root {decl:?} != recomputed {:?}",
                                tree.root_hex
                            ),
                        )
                    })
            });
            Some(BundleSetSummary {
                merkle_root: Some(tree.root_hex),
                recomputed: true,
                level_widths: tree.level_widths,
                class: weak_class,
                weakest_entry: weak_idx,
                rule: mismatch.as_ref().map(|m| m.0),
                refusal: None,
                path: mismatch.as_ref().map(|m| m.1.clone()),
                message: mismatch.as_ref().map(|m| m.2.clone()),
            })
        }
        Err(r) => Some(BundleSetSummary::failure(
            weak_class,
            weak_idx,
            r.rule.as_str(),
            r.refusal,
            r.path,
            r.message,
        )),
    }
}

fn extract_kind(val: &JsonValue) -> Result<Option<String>, (&'static str, String, String)> {
    if let Some(proof) = val.get("proof") {
        let Some(k) = proof.get("kind").and_then(JsonValue::as_str) else {
            return Err((
                RULE_KIND_UNKNOWN,
                "$.proof.kind".into(),
                "proof object is missing string field 'kind'".into(),
            ));
        };
        return Ok(Some(k.to_string()));
    }
    if let Some(k_val) = val.get("kind") {
        let Some(k) = k_val.as_str() else {
            return Err((
                RULE_KIND_UNKNOWN,
                "$.kind".into(),
                "field 'kind' must be a string".into(),
            ));
        };
        return Ok(Some(k.to_string()));
    }
    Ok(None)
}

fn dispatch_m0_kind(val: &JsonValue, schema: Option<&str>) -> (Option<String>, Verdict) {
    let kind = match extract_kind(val) {
        Err((rule, path, msg)) => {
            return (
                None,
                v_reject(rule, Some(REFUSAL_UNKNOWN_PROOF_KIND), path, msg),
            );
        }
        Ok(Some(k)) => k,
        Ok(None) => {
            if schema == Some("frob.cert/1") {
                return (
                    None,
                    v_reject(
                        RULE_KIND_UNKNOWN,
                        Some(REFUSAL_UNKNOWN_PROOF_KIND),
                        "$.proof.kind",
                        "frob.cert/1 bundle is missing proof.kind",
                    ),
                );
            }
            return (None, Verdict::Accept);
        }
    };
    let kind_path = if val.get("proof").is_some() {
        "$.proof.kind"
    } else {
        "$.kind"
    };
    let version = match val.get("proof").and_then(|p| p.get("version")) {
        Some(v) => match v.as_i64() {
            Some(n) if n >= 0 && n <= i64::from(u32::MAX) => n as u32,
            _ => {
                return (
                    Some(kind),
                    v_reject(
                        RuleId::KindVersionUnknown.as_str(),
                        RuleId::KindVersionUnknown.refusal_code(),
                        "$.proof.version",
                        "proof.version must be a non-negative 32-bit integer",
                    ),
                );
            }
        },
        None => 1,
    };
    if lookup(&kind).is_none() {
        if crate::planted!(crate::planted::CATALOG, "shortcut-accept-on-hashes") {
            return (Some(kind), Verdict::Accept);
        }
        return (
            Some(kind.clone()),
            v_reject(
                RuleId::KindUnknown.as_str(),
                Some(REFUSAL_UNKNOWN_PROOF_KIND),
                kind_path,
                format!("unknown proof kind {kind:?} in closed registry"),
            ),
        );
    }
    let Some(row) = lookup_version(&kind, version) else {
        return (
            Some(kind.clone()),
            v_reject(
                RuleId::KindVersionUnknown.as_str(),
                Some(REFUSAL_UNKNOWN_PROOF_KIND),
                "$.proof.version",
                format!("unknown version {version} for proof kind {kind:?} in closed registry"),
            ),
        );
    };
    let scope = if let Some(ck) = val
        .get("claim")
        .and_then(|c| c.get("kind"))
        .and_then(JsonValue::as_str)
    {
        match scope_for_claim_kind(ck) {
            Ok(s) => s,
            Err(CheckVerdict::Reject {
                rule,
                refusal,
                message,
                ..
            }) => {
                return (
                    Some(kind),
                    v_reject(rule.as_str(), refusal, "$.claim.kind", message),
                );
            }
            Err(_) => unreachable!(),
        }
    } else {
        row.scopes()[0]
    };
    if !row.allows_scope(scope) {
        return (
            Some(kind.clone()),
            v_reject(
                RuleId::KindOutOfScope.as_str(),
                Some(REFUSAL_UNKNOWN_PROOF_KIND),
                kind_path,
                format!(
                    "proof kind {kind:?} v{version} is not permitted under scope {}",
                    scope.as_str()
                ),
            ),
        );
    }
    if let Some(cs) = val
        .get("claim")
        .and_then(|c| c.get("class"))
        .and_then(JsonValue::as_str)
    {
        let Some(claimed) = Class::parse(cs) else {
            return (
                Some(kind),
                v_reject(
                    RuleId::SchemaFieldType.as_str(),
                    None,
                    "$.claim.class",
                    format!("unrecognized claim.class {cs:?}"),
                ),
            );
        };
        if let Err(CheckVerdict::Reject {
            rule,
            refusal,
            message,
            ..
        }) = check_class_cap(row, claimed)
        {
            return (
                Some(kind),
                v_reject(rule.as_str(), refusal, "$.claim.class", message),
            );
        }
    }
    let verdict = match dispatch(&kind, version, scope) {
        Ok(_) => v_reject(
            RuleId::SchemaMissingField.as_str(),
            None,
            "$.schema",
            "enabled proof kinds require the complete frob.cert/1 bundle envelope",
        ),
        Err(CheckVerdict::Accept) => Verdict::Accept,
        Err(CheckVerdict::Reject {
            rule,
            refusal,
            message,
            ..
        }) => v_reject(rule.as_str(), refusal, kind_path, message),
        Err(CheckVerdict::Unsupported {
            kind: k, message, ..
        }) => Verdict::Unsupported { kind: k, message },
    };
    (Some(kind), verdict)
}
