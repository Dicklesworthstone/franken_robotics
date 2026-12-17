#![forbid(unsafe_code)]
//! Independent std-only certificate auditor crate for FrankenRobotics (BD-026).
//!
//! This crate depends strictly on the Rust standard library and shares zero
//! source code with any proposer crate (`frob-core`, `frob-lemma`, `frob-mission`,
//! or any sibling repository). All arithmetic is exact (`BigInt`, `Rational`, and
//! outward-rounded dyadic `Interval`) with zero floating-point types.

#[cfg(all(
    any(
        feature = "nc-skip-key-order",
        feature = "nc-interval-mul-nearest",
        feature = "nc-dup-key-first-wins",
        feature = "shortcut-accept-on-hashes",
        feature = "nc-omit-policy-class",
    ),
    any(not(feature = "gauntlet-mutations"), not(debug_assertions))
))]
compile_error!(
    "frob-cert negative-control features require debug builds with --features gauntlet-mutations"
);

pub mod bigint;
pub mod blake3;
pub mod interval;
pub mod json;
pub mod kinds;
pub mod limits;
pub mod rational;
pub mod schema;

use crate::interval::INTERVAL_IMPL_ID;
use crate::json::{JsonValue, parse_canonical, serialize_canonical};
use crate::kinds::registry::{
    CheckVerdict, Class, check_class_cap, dispatch, lookup, lookup_version, scope_for_claim_kind,
};
use crate::kinds::rules::{REFUSAL_UNKNOWN_PROOF_KIND, RuleId};
use crate::limits::{COMPILED_LIMITS, Limits, RULE_KIND_UNKNOWN};

/// Binary name reported in every trusted-base statement.
pub const AUDITOR_NAME: &str = "frob-verify";
/// Crate version reported in every trusted-base statement.
pub const AUDITOR_VERSION: &str = env!("CARGO_PKG_VERSION");
/// Trusted-base statement included in every audit report (BD-026).
pub const TRUSTED_BASE_LINE: &str = concat!(
    "trusted base: frob-verify ",
    env!("CARGO_PKG_VERSION"),
    "; Rust standard library; no third-party dependencies"
);

/// Auditor verdict returned for each audited input (BD-026 item 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Input passed canonical JSON, hashing, and applicable checks.
    Accept,
    /// Input failed a check; names the first failing rule identifier.
    Reject {
        rule: &'static str,
        refusal: Option<&'static str>,
        path: String,
        message: String,
    },
    /// Recognised kind whose checker or required auxiliary input is not enabled.
    Unsupported { kind: String, message: String },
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

/// Complete deterministic audit report for one input byte stream (class D0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuditReport {
    /// Plain BLAKE3 digest of the input bytes (64 lowercase hex characters).
    pub blake3_hex: String,
    /// Schema-domain BLAKE3 derive-key digest when a string `"schema"` field is present.
    pub domain_blake3_hex: Option<String>,
    /// Value of `"schema"` if present as a string on the root object.
    pub schema: Option<String>,
    /// Extracted proof kind (`proof.kind` or top-level `kind`) if present.
    pub kind: Option<String>,
    /// Extracted claim class (`claim.class`) for `frob.cert/1` bundles when validated.
    pub claim_class: Option<Class>,
    /// OPEN-AUGUR-8 `review.equations_reviewed` marker when present on a validated bundle.
    pub equations_reviewed: Option<bool>,
    /// Declared `lineage.merkle_root` when present on a validated `frob.cert/1` bundle.
    pub declared_merkle_root: Option<String>,
    /// Exact values independently recomputed by an accepting proof-kind checker.
    pub recomputed_values: Option<JsonValue>,
    /// Final verdict (`accept`, `reject`, or `unsupported`).
    pub verdict: Verdict,
    /// Compiled resource limits active during this audit.
    pub limits: Limits,
    /// Interval arithmetic implementation identifier.
    pub interval_impl: &'static str,
    /// Trusted computing base statement.
    pub trusted_base: &'static str,
    /// Canonical re-serialized bytes when input passed canonical JSON validation.
    pub canonical_bytes: Option<Vec<u8>>,
}

/// Audit raw input bytes under `COMPILED_LIMITS`, dispatching proof kinds on the M0 closed registry.
pub fn audit_bytes(bytes: &[u8]) -> AuditReport {
    audit_bytes_with_query(bytes, None, COMPILED_LIMITS, false)
}

/// Audit raw input bytes under custom `limits` with optional `canonical_only` mode.
pub fn audit_bytes_with_options(
    bytes: &[u8],
    limits: Limits,
    canonical_only: bool,
) -> AuditReport {
    audit_bytes_with_query(bytes, None, limits, canonical_only)
}

/// Audit raw input bytes against an optional offered query under custom `limits`.
pub fn audit_bytes_with_query(
    bytes: &[u8],
    offered_query_bytes: Option<&[u8]>,
    limits: Limits,
    canonical_only: bool,
) -> AuditReport {
    let blake3_hex = blake3::hash_hex(bytes);
    if canonical_only && offered_query_bytes.is_some() {
        return AuditReport {
            blake3_hex,
            domain_blake3_hex: None,
            schema: None,
            kind: None,
            claim_class: None,
            equations_reviewed: None,
            declared_merkle_root: None,
            recomputed_values: None,
            verdict: Verdict::Reject {
                rule: RuleId::QueryMismatch.as_str(),
                refusal: RuleId::QueryMismatch.refusal_code(),
                path: "query.bytes".to_string(),
                message: "canonical-only mode cannot verify an offered query".to_string(),
            },
            limits,
            interval_impl: INTERVAL_IMPL_ID,
            trusted_base: TRUSTED_BASE_LINE,
            canonical_bytes: None,
        };
    }
    let parsed = match parse_canonical(bytes, &limits) {
        Ok(v) => v,
        Err(e) => {
            return AuditReport {
                blake3_hex,
                domain_blake3_hex: None,
                schema: None,
                kind: None,
                claim_class: None,
                equations_reviewed: None,
                declared_merkle_root: None,
                recomputed_values: None,
                verdict: Verdict::Reject {
                    rule: e.rule,
                    refusal: e.refusal,
                    path: e.path,
                    message: e.message,
                },
                limits,
                interval_impl: INTERVAL_IMPL_ID,
                trusted_base: TRUSTED_BASE_LINE,
                canonical_bytes: None,
            };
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
                let rev = validated.bundle.review.as_ref().map(|r| r.equations_reviewed);
                let mr = Some(validated.bundle.lineage.merkle_root.clone());
                let k = Some(validated.bundle.proof.kind.clone());
                let (v, values) = schema::dispatch_validated_with_values(&validated, &limits);
                recomputed_values = values;
                (k, cc, rev, mr, v)
            }
            Err(rej) => (
                extracted_kind,
                None,
                None,
                None,
                Verdict::Reject {
                    rule: rej.rule.as_str(),
                    refusal: rej.refusal,
                    path: rej.path,
                    message: rej.message,
                },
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

/// Set-level summary produced when auditing one or more inputs together (`frob-verify` / N12-03).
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

/// Complete deterministic audit report over a sequence of one or more inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSetReport {
    pub reports: Vec<AuditReport>,
    pub set: Option<BundleSetSummary>,
    pub overall: &'static str,
}

/// Audit a sequence of raw inputs together under `limits`, applying consistent
/// single-input, offered-query, and `frob.cert/1` bundle-set scope rules.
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
    let labels: Vec<String> = (0..reports.len()).map(|i| format!("bundles[{i}]")).collect();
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

/// Derive the overall verdict string (`"accept"`, `"unsupported"`, or `"reject"`)
/// from per-entry reports and any set-level summary.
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

/// Apply `frob.cert/1` bundle-set scope validation, Merkle-root recomputation,
/// duplicate-leaf rejection, and weakest-class aggregation across per-entry reports.
///
/// When `canonical_only` is false and at least one entry declares `frob.cert/1`:
/// - A single entry reports its declared root with `recomputed = false`.
/// - Multiple entries require every member to validate as a `frob.cert/1` bundle;
///   any non-bundle input (such as schemaless `{}`) is explicitly rejected rather
///   than suppressing duplicate-leaf, Merkle-root, or weakest-class checks.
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
    let any_frobcert = reports
        .iter()
        .any(|r| r.schema.as_deref() == Some(schema::BUNDLE_SCHEMA_VERSION));
    if !any_frobcert {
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

    // Multi-input invocation with at least one frob.cert/1 bundle: every member must
    // satisfy the frob.cert/1 envelope so mixing in a schemaless M0 floor input (e.g. `{}`)
    // in any position can never bypass bundle-set verification.
    for rep in reports.iter_mut() {
        if rep.schema.as_deref() != Some(schema::BUNDLE_SCHEMA_VERSION) && !rep.verdict.is_reject()
        {
            let rej = match rep.canonical_bytes.as_deref() {
                Some(canon) => match schema::validate_bundle_bytes(canon, offered_query_bytes, &limits)
                {
                    Ok(_) => schema::RuleRejection::new(
                        RuleId::SchemaMissingField,
                        "schema",
                        "missing required field 'schema'",
                    ),
                    Err(e) => e,
                },
                None => schema::RuleRejection::new(
                    RuleId::SchemaFieldType,
                    "$",
                    "non-bundle input lacks canonical bytes for frob.cert/1 bundle set",
                ),
            };
            rep.verdict = Verdict::Reject {
                rule: rej.rule.as_str(),
                refusal: rej.refusal,
                path: rej.path,
                message: format!(
                    "{} (incompatible non-bundle input in frob.cert/1 set)",
                    rej.message
                ),
            };
        }
    }

    // If any entry failed pre-set format, schema, or offered-query validation, report that
    // preceding failure explicitly at `bundles[idx].<path>` rather than dropping the entry.
    for (idx, rep) in reports.iter().enumerate() {
        if rep.declared_merkle_root.is_none() {
            let label = labels.get(idx).map(String::as_str).unwrap_or("bundle");
            let (rule, refusal, entry_path, entry_msg) = match &rep.verdict {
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
            return Some(BundleSetSummary {
                merkle_root: None,
                recomputed: false,
                level_widths: Vec::new(),
                class: None,
                weakest_entry: None,
                rule: Some(rule),
                refusal,
                path: Some(schema::qualify_bundle_path(idx, entry_path)),
                message: Some(format!("{label}: {entry_msg}")),
            });
        }
    }

    let classes: Vec<Class> = reports.iter().filter_map(|r| r.claim_class).collect();
    let (weak_class, weak_idx) = if classes.len() == reports.len() {
        match schema::set_weakest_class(&classes) {
            Some((c, i)) => (Some(c), Some(i)),
            None => (None, None),
        }
    } else {
        (None, None)
    };

    let mut leaves = Vec::with_capacity(reports.len());
    for (idx, rep) in reports.iter().enumerate() {
        let Some(canon) = &rep.canonical_bytes else {
            return Some(BundleSetSummary {
                merkle_root: None,
                recomputed: false,
                level_widths: Vec::new(),
                class: weak_class,
                weakest_entry: weak_idx,
                rule: Some(RuleId::SchemaFieldType.as_str()),
                refusal: None,
                path: Some(format!("bundles[{idx}]")),
                message: Some("bundle lacks canonical bytes for Merkle leaf".to_string()),
            });
        };
        match schema::bundle_bytes_leaf_digest(canon) {
            Ok(d) => leaves.push(d),
            Err(e) => {
                return Some(BundleSetSummary {
                    merkle_root: None,
                    recomputed: false,
                    level_widths: Vec::new(),
                    class: weak_class,
                    weakest_entry: weak_idx,
                    rule: Some(e.rule.as_str()),
                    refusal: e.refusal,
                    path: Some(schema::qualify_bundle_path(idx, &e.path)),
                    message: Some(e.message),
                });
            }
        }
    }

    match schema::compute_merkle_root(&leaves) {
        Ok(tree) => {
            let mut mismatch = None;
            for (idx, rep) in reports.iter().enumerate() {
                if let Some(decl) = &rep.declared_merkle_root
                    && decl != &tree.root_hex
                {
                    let label = labels.get(idx).map(String::as_str).unwrap_or("bundle");
                    mismatch = Some((
                        RuleId::HashMerkleRoot.as_str(),
                        format!("bundles[{idx}].lineage.merkle_root"),
                        format!(
                            "{label}: declared merkle_root {decl:?} != recomputed {:?}",
                            tree.root_hex
                        ),
                    ));
                    break;
                }
            }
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
        Err(rej) => Some(BundleSetSummary {
            merkle_root: None,
            recomputed: false,
            level_widths: Vec::new(),
            class: weak_class,
            weakest_entry: weak_idx,
            rule: Some(rej.rule.as_str()),
            refusal: rej.refusal,
            path: Some(rej.path),
            message: Some(rej.message),
        }),
    }
}

fn extract_kind(val: &JsonValue) -> Result<Option<String>, (&'static str, String, String)> {
    if let Some(proof) = val.get("proof") {
        let Some(k) = proof.get("kind").and_then(JsonValue::as_str) else {
            return Err((
                RULE_KIND_UNKNOWN,
                "$.proof.kind".to_string(),
                "proof object is missing string field 'kind'".to_string(),
            ));
        };
        return Ok(Some(k.to_string()));
    }
    if let Some(k_val) = val.get("kind") {
        let Some(k) = k_val.as_str() else {
            return Err((
                RULE_KIND_UNKNOWN,
                "$.kind".to_string(),
                "field 'kind' must be a string".to_string(),
            ));
        };
        return Ok(Some(k.to_string()));
    }
    Ok(None)
}

fn dispatch_m0_kind(val: &JsonValue, schema: Option<&str>) -> (Option<String>, Verdict) {
    match extract_kind(val) {
        Err((rule, path, message)) => (
            None,
            Verdict::Reject {
                rule,
                refusal: Some(REFUSAL_UNKNOWN_PROOF_KIND),
                path,
                message,
            },
        ),
        Ok(Some(kind)) => {
            let kind_path = if val.get("proof").is_some() {
                "$.proof.kind".to_string()
            } else {
                "$.kind".to_string()
            };
            let version = match val.get("proof").and_then(|p| p.get("version")) {
                Some(v) => match v.as_i64() {
                    Some(n) if n >= 0 && n <= i64::from(u32::MAX) => n as u32,
                    _ => {
                        return (
                            Some(kind),
                            Verdict::Reject {
                                rule: RuleId::KindVersionUnknown.as_str(),
                                refusal: RuleId::KindVersionUnknown.refusal_code(),
                                path: "$.proof.version".to_string(),
                                message: "proof.version must be a non-negative 32-bit integer"
                                    .to_string(),
                            },
                        );
                    }
                },
                None => 1,
            };

            // Check proof kind existence first (unknown kind -> kind.unknown, FROB-REF-823).
            if lookup(&kind).is_none() {
                #[cfg(feature = "shortcut-accept-on-hashes")]
                {
                    return (Some(kind), Verdict::Accept);
                }
                #[cfg(not(feature = "shortcut-accept-on-hashes"))]
                {
                    return (
                        Some(kind.clone()),
                        Verdict::Reject {
                            rule: RuleId::KindUnknown.as_str(),
                            refusal: Some(REFUSAL_UNKNOWN_PROOF_KIND),
                            path: kind_path,
                            message: format!("unknown proof kind {kind:?} in closed registry"),
                        },
                    );
                }
            }

            let Some(row) = lookup_version(&kind, version) else {
                return (
                    Some(kind.clone()),
                    Verdict::Reject {
                        rule: RuleId::KindVersionUnknown.as_str(),
                        refusal: Some(REFUSAL_UNKNOWN_PROOF_KIND),
                        path: "$.proof.version".to_string(),
                        message: format!(
                            "unknown version {version} for proof kind {kind:?} in closed registry"
                        ),
                    },
                );
            };

            // If claim.kind is present, resolve and enforce its scope via the closed table.
            let scope = if let Some(claim_kind) = val
                .get("claim")
                .and_then(|c| c.get("kind"))
                .and_then(JsonValue::as_str)
            {
                match scope_for_claim_kind(claim_kind) {
                    Ok(s) => s,
                    Err(CheckVerdict::Reject {
                        rule,
                        refusal,
                        message,
                        ..
                    }) => {
                        return (
                            Some(kind),
                            Verdict::Reject {
                                rule: rule.as_str(),
                                refusal,
                                path: "$.claim.kind".to_string(),
                                message,
                            },
                        );
                    }
                    Err(_) => unreachable!(),
                }
            } else {
                // No claim envelope yet (minimal M0 proof snippet): use row's primary scope
                // so version and status (disabled vs not-implemented) are still enforced.
                row.scopes()[0]
            };

            if !row.allows_scope(scope) {
                return (
                    Some(kind.clone()),
                    Verdict::Reject {
                        rule: RuleId::KindOutOfScope.as_str(),
                        refusal: Some(REFUSAL_UNKNOWN_PROOF_KIND),
                        path: kind_path,
                        message: format!(
                            "proof kind {kind:?} v{version} is not permitted under scope {}",
                            scope.as_str()
                        ),
                    },
                );
            }

            // If claim.class is present, enforce the kind's class cap.
            if let Some(class_str) = val
                .get("claim")
                .and_then(|c| c.get("class"))
                .and_then(JsonValue::as_str)
            {
                let Some(claimed) = Class::parse(class_str) else {
                    return (
                        Some(kind),
                        Verdict::Reject {
                            rule: RuleId::SchemaFieldType.as_str(),
                            refusal: None,
                            path: "$.claim.class".to_string(),
                            message: format!("unrecognized claim.class {class_str:?}"),
                        },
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
                        Verdict::Reject {
                            rule: rule.as_str(),
                            refusal,
                            path: "$.claim.class".to_string(),
                            message,
                        },
                    );
                }
            }

            let verdict = match dispatch(&kind, version, scope) {
                Ok(_checker) => Verdict::Reject {
                    rule: RuleId::SchemaMissingField.as_str(),
                    refusal: None,
                    path: "$.schema".to_string(),
                    message: "enabled proof kinds require the complete frob.cert/1 bundle envelope"
                        .to_string(),
                },
                Err(CheckVerdict::Accept) => Verdict::Accept,
                Err(CheckVerdict::Reject {
                    rule,
                    refusal,
                    message,
                    ..
                }) => Verdict::Reject {
                    rule: rule.as_str(),
                    refusal,
                    path: kind_path,
                    message,
                },
                Err(CheckVerdict::Unsupported { kind: k, message, .. }) => {
                    Verdict::Unsupported { kind: k, message }
                }
            };
            (Some(kind), verdict)
        }
        Ok(None) => {
            if schema == Some("frob.cert/1") {
                return (
                    None,
                    Verdict::Reject {
                        rule: RULE_KIND_UNKNOWN,
                        refusal: Some(REFUSAL_UNKNOWN_PROOF_KIND),
                        path: "$.proof.kind".to_string(),
                        message: "frob.cert/1 bundle is missing proof.kind".to_string(),
                    },
                );
            }
            // Plain canonical JSON payload without a proof-kind envelope passes
            // canonical JSON + BLAKE3 verification at the M0 floor.
            (None, Verdict::Accept)
        }
    }
}
