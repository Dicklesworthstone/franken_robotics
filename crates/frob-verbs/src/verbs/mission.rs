//! Exact docking and stance mission verbs (`RC2-24`, `BD-129`, `BD-130`, `BD-133`, `BD-135`,
//! `BD-140`): `mission.new`, `mission.check`, `mission.synthesize`, `mission.refute`,
//! `mission.show`, and `mission.separate`.
//!
//! Bridges Layer 5 `frob-mission` exact solvers -> Layer 6 `frob-lemma` certificate writers
//! -> independent Layer 6 `frob-cert` offline auditor (`audit_bytes_with_query`). Every
//! certificate is audited INSIDE `mission.synthesize` before writing or returning; any
//! rejected certificate refuses publication (`FROB-REF-819`).

#![allow(clippy::result_large_err)]

#[path = "mission/replay.rs"]
mod replay;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use frob_cert::limits::COMPILED_LIMITS;
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, EvidenceClass, FlagSet, InputRef, RealityScope, Scope,
    TierMeet,
};
use frob_core::id::{Blake3, hash_blob};
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_core::refusal::{Repair, RetryPolicy};
use frob_lemma::bundle::docking::{
    AliasPairReason, AliasPairWitness, DockingBundleInput, DockingContext, DockingDomain,
    DockingExclusionInput, DockingGame, ThresholdPolicy, write_alias_pair_interval_bundle,
    write_docking_interval_bundle,
};
use frob_lemma::bundle::mission::{
    AffineParameter, FarkasBundleInput, FarkasContext, FarkasRhs, ForceAuthority, ParameterUnit,
    RationalInterval, WrittenBundle, write_farkas_bundle,
};
use frob_lemma::bundle::stance::{
    LoadBox, StanceBundleInput, StanceContext, StanceVertex, write_stance_bundle,
};
use frob_lemma::issue::{AuditorAcceptAttestation, issue_certified_proof_claim};
use frob_mission::doc::{
    ExactMissionDoc, MissionBody, MissionDocError, MissionTemplate, QuantifierOrder,
};
use frob_mission::docking::{AliasReason, DockingCell, DockingPointVerdict, solve_docking_family};
use frob_mission::rat::{RatInterval, format_ratio, parse_ratio, rat_neg};
use frob_mission::stance::{
    StanceCornerWitness, StanceFarkasCertificateSpec, StancePerLoadWitness, solve_stance_family,
};

use super::session::WriterLock;
use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, Preflight, ProgressEmit, ResolvedRequest,
    in_process::{CheckedWithCx, FnHandler},
};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};

const ANSWER_SCHEMA: &str = "frob.mission.answer/1";

pub(super) fn register(table: &mut HandlerTable) {
    table.register("mission.new", Arc::new(FnHandler(mission_new)));
    table.register("mission.check", Arc::new(FnHandler(mission_check)));
    table.register(
        "mission.synthesize",
        Arc::new(CheckedWithCx(prepare_mission_synthesize)),
    );
    table.register("mission.refute", Arc::new(FnHandler(mission_refute)));
    table.register("mission.show", Arc::new(FnHandler(mission_show)));
    table.register("mission.separate", Arc::new(FnHandler(mission_separate)));
}

// ============================================================================
// Tree and refusal helpers
// ============================================================================

fn text(s: impl ToString) -> Tree {
    Tree::Str(s.to_string())
}

fn num(n: impl ToString) -> Tree {
    Tree::Num(n.to_string())
}

fn obj<'a>(entries: impl IntoIterator<Item = (&'a str, Tree)>) -> Tree {
    Tree::Obj(entries.into_iter().map(|(k, v)| (k.into(), v)).collect())
}

fn arr<I: IntoIterator<Item = Tree>>(items: I) -> Tree {
    Tree::Arr(items.into_iter().collect())
}

fn unmapped(e: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(e.to_string())
}

fn refuse_out_of_range(err: MissionDocError) -> HandlerFault {
    let code = if err.pointer.starts_with("/authorization") {
        "FROB-REF-816"
    } else {
        "FROB-REF-802"
    };
    HandlerFault::Refused {
        code: code.to_owned(),
        fields: RefusalFields {
            message: err.message,
            pointer: err.pointer,
            observed: err.observed,
            required: err.required,
            unit: String::new(),
            detail: None,
            affected_claims: vec![],
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new(err.repair)],
        },
    }
}

fn refuse_arg(
    pointer: impl Into<String>,
    observed: impl Into<String>,
    required: impl Into<String>,
    repair: impl Into<String>,
) -> HandlerFault {
    let pointer = pointer.into();
    let observed = observed.into();
    let required = required.into();
    HandlerFault::Refused {
        code: "FROB-REF-802".to_owned(),
        fields: RefusalFields {
            message: format!(
                "invalid argument at {pointer}: observed `{observed}`, required `{required}`"
            ),
            pointer,
            observed,
            required,
            unit: String::new(),
            detail: None,
            affected_claims: vec![],
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new(repair)],
        },
    }
}

fn refuse_cert_rejected(cell_id: &str, rule: &str, path: &str, msg: &str) -> HandlerFault {
    HandlerFault::Refused {
        code: "FROB-REF-819".to_owned(),
        fields: RefusalFields {
            message: format!(
                "offline auditor frob-verify rejected candidate certificate for cell `{cell_id}`: {rule} at {path}: {msg}"
            ),
            pointer: format!("/certificates/{cell_id}"),
            observed: format!("reject({rule})"),
            required: "frob-verify verdict == accept".to_owned(),
            unit: String::new(),
            detail: None,
            affected_claims: vec![],
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new(
                "Inspect the mission parameters and certificate candidate; an unverified certificate is never published.",
            )],
        },
    }
}

fn default_store_dir() -> PathBuf {
    if let Ok(custom) = std::env::var("FROB_MISSION_STORE")
        && !custom.trim().is_empty()
    {
        return PathBuf::from(custom);
    }
    std::env::temp_dir().join("frob-mission-store")
}

/// Re-join comma-split continuation tokens produced by CLI `parse_arguments` on array flags
/// like `--set gains=1,33/32,2` -> `["gains=1", "33/32", "2"]` -> `["gains=1,33/32,2"]`.
fn coalesce_set_tokens(raw: &[String]) -> Result<Vec<String>, HandlerFault> {
    let mut out: Vec<String> = Vec::new();
    for token in raw {
        if token.contains('=') {
            out.push(token.clone());
        } else if let Some(last) = out.last_mut() {
            last.push(',');
            last.push_str(token);
        } else {
            return Err(refuse_arg(
                "/set",
                token,
                "key=value",
                "Pass --set key=value (for example --set command_bound=3/4)",
            ));
        }
    }
    Ok(out)
}

fn load_mission_doc(raw: &str) -> Result<ExactMissionDoc, HandlerFault> {
    let trimmed = raw.trim();
    let bytes = if trimmed.starts_with('{') {
        trimmed.as_bytes().to_vec()
    } else {
        fs::read(trimmed).map_err(|e| {
            refuse_arg(
                "/mission",
                trimmed,
                "readable .fmission file path or inline frob.mission/1 JSON",
                format!("Create the file first with `frob mission new --template docking --out {trimmed}` (I/O: {e})"),
            )
        })?
    };
    ExactMissionDoc::parse_json_bytes(&bytes).map_err(refuse_out_of_range)
}

fn interval_tree(iv: RatInterval) -> Tree {
    obj([
        ("bracket", text(iv.bracket_string())),
        ("lo", text(format_ratio(iv.lo))),
        ("hi", text(format_ratio(iv.hi))),
        ("lo_closed", Tree::Bool(iv.lo_closed)),
        ("hi_closed", Tree::Bool(iv.hi_closed)),
    ])
}

fn estimated_envelope(
    verb: &str,
    model: &str,
    body: &Tree,
    wall_ms: u64,
) -> Result<Envelope, HandlerFault> {
    let canon = body.to_canonical().map_err(unmapped)?;
    let digest = hash_blob(canon.as_bytes());
    let product = ClaimProduct::estimated(
        ClaimKind::Proof,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&product, model).map_err(unmapped)?;
    let mut cost = Cost::ZERO;
    cost.wall_ms = wall_ms;
    Envelope::completed(
        verb,
        JsonBody::from_term(body).map_err(unmapped)?,
        evidence,
        cost,
    )
    .map_err(unmapped)
}

fn certified_envelope(
    verb: &str,
    model: &str,
    body: &Tree,
    claims: &[ClaimProduct],
    wall_ms: u64,
) -> Result<Envelope, HandlerFault> {
    let product = if claims.is_empty() {
        let canon = body.to_canonical().map_err(unmapped)?;
        ClaimProduct::estimated(
            ClaimKind::Proof,
            InputRef::new(hash_blob(canon.as_bytes()), "/result"),
            Scope::default(),
            TierMeet::Static,
            DetClass::D0Exact,
            RealityScope::NoClaim,
            FlagSet::new(),
        )
    } else if claims.len() == 1 {
        claims[0].clone()
    } else {
        ClaimProduct::combine(ClaimKind::Proof, claims).map_err(|r| unmapped(r.message))?
    };
    let evidence = EvidenceBlock::from_claim_product(&product, model).map_err(unmapped)?;
    let mut cost = Cost::ZERO;
    cost.wall_ms = wall_ms;
    Envelope::completed(
        verb,
        JsonBody::from_term(body).map_err(unmapped)?,
        evidence,
        cost,
    )
    .map_err(unmapped)
}

// ============================================================================
// mission.new & mission.check
// ============================================================================

fn mission_new(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    cx.checkpoint().map_err(unmapped)?;
    let template_raw = req
        .args
        .get("template")
        .and_then(Tree::as_str)
        .ok_or_else(|| {
            refuse_arg(
                "/template",
                "<missing>",
                "docking | stance",
                "frob mission new --template docking --json",
            )
        })?;
    let template = MissionTemplate::parse(template_raw).map_err(refuse_out_of_range)?;

    let raw_sets: Vec<String> = req
        .args
        .get("set")
        .and_then(Tree::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Tree::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let overrides = coalesce_set_tokens(&raw_sets)?;

    let doc = ExactMissionDoc::from_template(template, &overrides).map_err(refuse_out_of_range)?;
    let canon = doc.to_canonical_bytes().map_err(unmapped)?;
    let digest = hash_blob(canon.as_bytes()).to_hex();
    let doc_tree = Tree::parse(canon.as_bytes()).map_err(|e| unmapped(e.message))?;

    let out_path = req
        .args
        .get("out")
        .and_then(Tree::as_str)
        .map(str::to_owned);
    if let Some(ref p) = out_path {
        let path = Path::new(p);
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent).map_err(|e| {
                refuse_arg(
                    "/out",
                    p,
                    "writable output path",
                    format!("Choose a writable directory for --out (I/O: {e})"),
                )
            })?;
        }
        fs::write(path, canon.as_bytes()).map_err(|e| {
            refuse_arg(
                "/out",
                p,
                "writable output file path",
                format!("Choose a writable path for --out (I/O: {e})"),
            )
        })?;
    }

    let body = obj([
        ("schema", text(&doc.schema)),
        ("template", text(template.as_str())),
        ("mission_digest", text(&digest)),
        ("quantifiers", text(doc.quantifiers.code(template))),
        ("quantifier_echo", text(doc.quantifier_echo())),
        ("observation_summary", text(doc.observation_summary())),
        ("out_path", out_path.map_or(Tree::Null, text)),
        ("document", doc_tree),
    ]);
    estimated_envelope(
        "mission.new",
        doc.model(),
        &body,
        started.elapsed().as_millis() as u64,
    )
}

fn mission_check(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    cx.checkpoint().map_err(unmapped)?;
    let raw = req
        .args
        .get("mission")
        .and_then(Tree::as_str)
        .ok_or_else(|| {
            refuse_arg(
                "/mission",
                "<missing>",
                "path to .fmission file or inline JSON",
                "frob mission check m.fmission --json",
            )
        })?;
    let doc = load_mission_doc(raw)?;
    let digest = doc.digest().map_err(unmapped)?.to_hex();
    let tpl = doc.template();
    let body = obj([
        ("valid", Tree::Bool(true)),
        ("template", text(tpl.as_str())),
        ("family", text(&doc.family)),
        ("model", text(doc.model())),
        ("mission_digest", text(digest)),
        ("quantifiers", text(doc.quantifiers.code(tpl))),
        ("quantifier_echo", text(doc.quantifier_echo())),
        ("observation_summary", text(doc.observation_summary())),
        ("budget_steps", doc.budget_steps.map_or(Tree::Null, num)),
    ]);
    estimated_envelope(
        "mission.check",
        doc.model(),
        &body,
        started.elapsed().as_millis() as u64,
    )
}

// ============================================================================
// Certificate auditing & storage helpers for mission.synthesize
// ============================================================================

struct VerifiedArtifact {
    cell_id: String,
    kind: &'static str,
    claim_kind: &'static str,
    written: WrittenBundle,
    recomputed: Option<Tree>,
    claim_product: ClaimProduct,
}

fn audit_and_issue(
    cell_id: &str,
    kind: &'static str,
    claim_kind: &'static str,
    written: WrittenBundle,
) -> Result<VerifiedArtifact, HandlerFault> {
    let report = frob_cert::audit_bytes_with_query(
        &written.bundle_bytes,
        Some(&written.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    match &report.verdict {
        frob_cert::Verdict::Accept => {}
        frob_cert::Verdict::Reject {
            rule,
            path,
            message,
            ..
        } => {
            return Err(refuse_cert_rejected(cell_id, rule, path, message));
        }
        frob_cert::Verdict::Unsupported { kind: k, message } => {
            return Err(refuse_cert_rejected(
                cell_id,
                "kind.unsupported",
                "proof.kind",
                &format!("{k}: {message}"),
            ));
        }
    }
    // An accepted proof of a different kind, class or root cannot attest
    // to this cell. Apply the same checks to new and reopened bundles.
    if report.kind.as_deref() != Some(kind)
        || report.claim_class != Some(frob_cert::kinds::registry::Class::Certified)
        || report.blake3_hex != written.bundle_digest.to_hex()
        || report.declared_merkle_root.as_deref() != Some(written.merkle_root.to_hex().as_str())
    {
        return Err(refuse_cert_rejected(
            cell_id,
            "evidence.mismatch",
            "certificates",
            "audited proof kind, class, digest or Merkle root differs from the recorded evidence",
        ));
    }
    let recomputed = report.recomputed_values.as_ref().and_then(|v| {
        let s = frob_cert::json::serialize_canonical(v);
        Tree::parse(s.as_bytes()).ok()
    });
    let attestation = AuditorAcceptAttestation {
        bundle_digest: written.bundle_digest,
        query_digest: written.query_digest,
        merkle_root: written.merkle_root,
        auditor_version: frob_cert::AUDITOR_VERSION.to_owned(),
        equations_reviewed: false,
    };
    let issued = issue_certified_proof_claim(
        &attestation,
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    Ok(VerifiedArtifact {
        cell_id: cell_id.to_owned(),
        kind,
        claim_kind,
        written,
        recomputed,
        claim_product: issued.claim,
    })
}

fn synthesis_answer_id(request_digest: &str) -> String {
    format!("ma:{}", &request_digest[..16])
}

fn artifact_paths(answer_dir: &Path, cell_id: &str) -> (PathBuf, PathBuf) {
    let safe_id: String = cell_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    (
        answer_dir.join(format!("{safe_id}.frobcert")),
        answer_dir.join(format!("{safe_id}.query.json")),
    )
}

fn certificate_record(art: &VerifiedArtifact, bundle_path: &Path, query_path: &Path) -> Tree {
    obj([
        ("cell_id", text(&art.cell_id)),
        ("kind", text(art.kind)),
        ("claim_kind", text(art.claim_kind)),
        ("verdict", text("accept")),
        ("claim_class", text("Certified")),
        ("bundle_path", text(bundle_path.display())),
        ("query_path", text(query_path.display())),
        ("bundle_digest", text(art.written.bundle_digest.to_hex())),
        ("query_digest", text(art.written.query_digest.to_hex())),
        ("merkle_root", text(art.written.merkle_root.to_hex())),
        ("recomputed", art.recomputed.clone().unwrap_or(Tree::Null)),
    ])
}

fn write_verified_artifacts(
    answer_dir: &Path,
    artifacts: &[VerifiedArtifact],
) -> Result<Vec<Tree>, HandlerFault> {
    fs::create_dir_all(answer_dir).map_err(|e| unmapped(format!("create answer dir: {e}")))?;
    let mut cert_records = Vec::with_capacity(artifacts.len());
    for art in artifacts {
        let (bundle_path, query_path) = artifact_paths(answer_dir, &art.cell_id);
        fs::write(&bundle_path, &art.written.bundle_bytes)
            .map_err(|e| unmapped(format!("write bundle: {e}")))?;
        fs::write(&query_path, &art.written.query_bytes)
            .map_err(|e| unmapped(format!("write query: {e}")))?;
        cert_records.push(certificate_record(art, &bundle_path, &query_path));
    }
    Ok(cert_records)
}

fn map_alias_reason(r: AliasReason) -> AliasPairReason {
    match r {
        AliasReason::LatePacket => AliasPairReason::LatePacket,
        AliasReason::MergedObservations => AliasPairReason::MergedObservations,
        AliasReason::EmptyProbeIntersection => AliasPairReason::EmptyProbeIntersection,
        AliasReason::ObservationOverlap => AliasPairReason::ObservationOverlap,
    }
}

fn refuse_replay(path: &Path, reason: impl ToString) -> HandlerFault {
    let reason = reason.to_string();
    HandlerFault::Refused {
        code: "FROB-REF-819".to_owned(),
        fields: RefusalFields {
            message: format!(
                "cannot verify recorded mission evidence at {}: {reason}",
                path.display()
            ),
            pointer: "/answer_path".to_owned(),
            observed: reason,
            required: "the recorded answer and its independently verified proof files".to_owned(),
            unit: String::new(),
            detail: None,
            affected_claims: vec![],
            retry: RetryPolicy::AfterChange,
            repairs: vec![Repair::new(
                "Restore the original answer, receipt and proof files or synthesize with a fresh key.",
            )],
        },
    }
}

// Replay runs before admission. Bound the inputs before allocating, and
// never follow a path supplied by a receipt or a certificate record.
fn replay_bytes(path: &Path) -> Result<Vec<u8>, HandlerFault> {
    use std::io::Read;
    let meta = fs::symlink_metadata(path).map_err(|e| refuse_replay(path, e))?;
    let limit = COMPILED_LIMITS.max_file_bytes;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(refuse_replay(
            path,
            "expected a regular file within the auditor size limit",
        ));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| refuse_replay(path, e))?;
    if bytes.len() > limit {
        return Err(refuse_replay(
            path,
            "file grew beyond the auditor size limit",
        ));
    }
    Ok(bytes)
}

fn replay_claim(
    answer_dir: &Path,
    subject: replay::Subject<'_>,
    record: &Tree,
    cell_id: &str,
    kind: &'static str,
    claim_kind: &'static str,
) -> Result<ClaimProduct, HandlerFault> {
    let (bundle_path, query_path) = artifact_paths(answer_dir, cell_id);
    let bundle_bytes = replay_bytes(&bundle_path)?;
    let query_bytes = replay_bytes(&query_path)?;
    let query = Tree::parse(&query_bytes).map_err(|e| refuse_replay(&query_path, e.message))?;
    if query.get("model").and_then(Tree::as_str) != Some(subject.doc.model()) {
        return Err(refuse_replay(&query_path, "wrong mission model"));
    }
    let written = WrittenBundle {
        bundle_digest: hash_blob(&bundle_bytes),
        query_digest: hash_blob(&query_bytes),
        merkle_root: record
            .get("merkle_root")
            .and_then(Tree::as_str)
            .and_then(|s| Blake3::from_hex(s).ok())
            .ok_or_else(|| refuse_replay(&bundle_path, "invalid recorded Merkle root"))?,
        bundle_bytes,
        query_bytes,
    };
    let art = audit_and_issue(cell_id, kind, claim_kind, written)?;
    // The auditor checks the offered query, not the reason we selected it.
    // Bind that query and its witness to the requested cell even when two
    // complete, internally valid (bundle, query) pairs changed places.
    subject
        .check(&query, &art)
        .map_err(|why| refuse_replay(&query_path, why))?;
    // Reconstruct *all* fields, including the auditor's recomputed values.
    // A different valid bundle must not stand in for the one we published.
    let audited = certificate_record(&art, &bundle_path, &query_path);
    if audited.to_canonical().map_err(unmapped)? != record.to_canonical().map_err(unmapped)? {
        return Err(refuse_replay(
            &bundle_path,
            "recorded certificate differs from audited bytes",
        ));
    }
    Ok(art.claim_product)
}

/// Follow the decided cells in publication order, requiring one record
/// for each proof reference and no leftover records. Undecided cells
/// never contribute claims. A stored verification bit is only a cross-check.
fn replay_claims(
    answer_dir: &Path,
    doc: &ExactMissionDoc,
    stored: &Tree,
) -> Result<Vec<ClaimProduct>, HandlerFault> {
    let invalid = || refuse_replay(answer_dir, "inconsistent cells or certificate references");
    replay::check_stored_answer_shape(stored).ok_or_else(invalid)?;
    let mut records = stored
        .get("certificates")
        .and_then(Tree::as_array)
        .ok_or_else(invalid)?
        .iter();
    let mut claims = Vec::new();
    let joint = doc.quantifiers == QuantifierOrder::JointForAllWorlds;
    if joint {
        replay::check_partition(doc, stored).ok_or_else(invalid)?;
    } else if let MissionBody::Stance(spec) = &doc.body {
        replay::check_per_world_stance(spec, doc.budget_steps, stored).ok_or_else(invalid)?;
    } else if let MissionBody::Docking(spec) = &doc.body {
        replay::check_per_world_docking(spec, doc.budget_steps, stored).ok_or_else(invalid)?;
    }
    for (group, claim_kind) in [
        ("included", "family-inclusion"),
        ("excluded", "family-exclusion"),
    ] {
        for cell in stored
            .get(group)
            .and_then(Tree::as_array)
            .ok_or_else(invalid)?
        {
            let kind = match (doc.template(), group) {
                (MissionTemplate::Docking, "included") => "finite-game",
                (MissionTemplate::Docking, _) => "alias-pair",
                (MissionTemplate::Stance, "included") => "lp-primal",
                (MissionTemplate::Stance, _) => "lp-farkas",
            };
            let ids = if kind == "lp-primal" {
                cell.get("certificate_ids")
                    .and_then(Tree::as_array)
                    .ok_or_else(invalid)?
            } else {
                match cell.get("certificate_id").ok_or_else(invalid)? {
                    Tree::Null => &[],
                    id => std::slice::from_ref(id),
                }
            };
            // The joint solver publishes both endpoint witnesses for a
            // non-point stance interval. A duplicate of one is insufficient.
            let expected = if !joint {
                0
            } else if kind == "lp-primal" {
                let interval = cell.get("interval").ok_or_else(invalid)?;
                let lo = interval
                    .get("lo")
                    .and_then(Tree::as_str)
                    .ok_or_else(invalid)?;
                let hi = interval
                    .get("hi")
                    .and_then(Tree::as_str)
                    .ok_or_else(invalid)?;
                if lo == hi { 1 } else { 2 }
            } else {
                1
            };
            if ids.len() != expected {
                return Err(invalid());
            }
            let region = cell.get("id").and_then(Tree::as_str).ok_or_else(invalid)?;
            for (index, id) in ids.iter().enumerate() {
                let cell_id = id.as_str().ok_or_else(invalid)?;
                let suffix = match kind {
                    "lp-primal" if index == 0 => "lp-primal-lo",
                    "lp-primal" => "lp-primal-hi",
                    "lp-farkas"
                        if cell.get("farkas_mode").and_then(Tree::as_str)
                            == Some("affine-rhs-interval") =>
                    {
                        "lp-farkas-affine"
                    }
                    _ => kind,
                };
                if cell_id != format!("{region}-{suffix}") {
                    return Err(invalid());
                }
                let record = records.next().ok_or_else(invalid)?;
                claims.push(replay_claim(
                    answer_dir,
                    replay::Subject { doc, cell, index },
                    record,
                    cell_id,
                    kind,
                    claim_kind,
                )?);
            }
        }
    }
    if records.next().is_some()
        || stored
            .get("all_certificates_verified")
            .and_then(Tree::as_bool)
            != Some(!claims.is_empty())
    {
        return Err(invalid());
    }
    Ok(claims)
}

fn replay_synthesis(
    store_dir: &Path,
    key: &str,
    req_digest_hex: &str,
    doc: &ExactMissionDoc,
    mission_digest: &str,
) -> Result<Option<Envelope>, HandlerFault> {
    let key_hash = hash_blob(format!("mission.synthesize:{key}").as_bytes()).to_hex();
    let receipt_path = store_dir.join("keys").join(format!("{key_hash}.json"));
    // Only an absent key is a cache miss. A broken receipt or missing
    // answer must not trigger a second solver run and overwrite evidence.
    if let Err(e) = fs::symlink_metadata(&receipt_path) {
        if e.kind() == std::io::ErrorKind::NotFound {
            return Ok(None);
        }
        return Err(refuse_replay(&receipt_path, e));
    }
    let bytes = replay_bytes(&receipt_path)?;
    let tree = Tree::parse(&bytes).map_err(|e| refuse_replay(&receipt_path, e.message))?;
    // A key conflict requires a real binding from save_idempotency_receipt.
    // Never report arbitrary receipt text as another caller's request digest.
    if tree.as_object().is_none_or(|fields| fields.len() != 4) {
        return Err(refuse_replay(&receipt_path, "invalid receipt fields"));
    }
    if tree.get("key").and_then(Tree::as_str) != Some(key) {
        return Err(refuse_replay(&receipt_path, "wrong idempotency key"));
    }
    let digest = |name: &str| {
        tree.get(name)
            .and_then(Tree::as_str)
            .filter(|s| s.len() == 2 * Blake3::LEN)
            .and_then(|s| Blake3::from_hex(s).ok())
            .ok_or_else(|| refuse_replay(&receipt_path, format!("invalid {name}")))
    };
    let recorded_digest = digest("request_digest")?.to_hex();
    let answer_digest = digest("answer_digest")?;
    let answer_id = synthesis_answer_id(&recorded_digest);
    let answer_dir = store_dir.join(&answer_id);
    let path = answer_dir.join("answer.json");
    let path_text = path.display().to_string();
    if tree.get("answer_path").and_then(Tree::as_str) != Some(path_text.as_str()) {
        return Err(refuse_replay(
            &receipt_path,
            "wrong answer path for this request",
        ));
    }
    if recorded_digest != req_digest_hex {
        return Err(HandlerFault::Refused {
            code: "FROB-REF-803".to_owned(),
            fields: RefusalFields {
                message: format!(
                    "idempotency key `{key}` was already used for a different mission.synthesize request"
                ),
                pointer: "/idempotency_key".to_owned(),
                observed: req_digest_hex.to_owned(),
                required: recorded_digest,
                unit: String::new(),
                detail: None,
                affected_claims: vec![],
                retry: RetryPolicy::AfterChange,
                repairs: vec![Repair::new(
                    "Use a fresh --key for the modified mission request, or resend the original request.",
                )],
            },
        });
    }
    let bytes = replay_bytes(&path)?;
    let stored = parse_stored_answer(&path, &bytes)?;
    if answer_digest != hash_blob(&bytes) {
        return Err(refuse_replay(
            &path,
            "missing or inconsistent answer digest",
        ));
    }
    let observation = doc.observation_summary();
    for (name, expected) in [
        ("answer_id", answer_id.as_str()),
        ("answer_path", path_text.as_str()),
        ("mission_digest", mission_digest),
        ("model", doc.model()),
        ("template", doc.template().as_str()),
        ("family", doc.family.as_str()),
        ("quantifiers", doc.quantifiers.code(doc.template())),
        ("quantifier_echo", doc.quantifier_echo()),
        ("observation_summary", observation.as_str()),
    ] {
        if stored.get(name).and_then(Tree::as_str) != Some(expected) {
            return Err(refuse_replay(
                &path,
                format!("wrong {name} for this mission"),
            ));
        }
    }
    let claims = replay_claims(&answer_dir, doc, &stored)?;
    let mut body = strip_stored_only_fields(&stored);
    if let Tree::Obj(members) = &mut body {
        members.push(("replayed_idempotent".to_owned(), Tree::Bool(true)));
    }
    Ok(Some(
        certified_envelope("mission.synthesize", doc.model(), &body, &claims, 0)?.replayed(),
    ))
}

fn save_idempotency_receipt(
    store_dir: &Path,
    key: &str,
    req_digest_hex: &str,
    answer_path: &Path,
    answer_digest: Blake3,
) -> Result<(), HandlerFault> {
    let keys_dir = store_dir.join("keys");
    fs::create_dir_all(&keys_dir).map_err(|e| unmapped(format!("create keys dir: {e}")))?;
    let key_hash = hash_blob(format!("mission.synthesize:{key}").as_bytes()).to_hex();
    let receipt_path = keys_dir.join(format!("{key_hash}.json"));
    let receipt = obj([
        ("key", text(key)),
        ("request_digest", text(req_digest_hex)),
        ("answer_path", text(answer_path.display())),
        ("answer_digest", text(answer_digest.to_hex())),
    ]);
    let canon = receipt.to_canonical().map_err(unmapped)?;
    fs::write(&receipt_path, canon.as_bytes())
        .map_err(|e| unmapped(format!("write key receipt: {e}")))?;
    Ok(())
}

// ============================================================================
// mission.synthesize
// ============================================================================

const WRITER_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug)]
enum SynthesisLock {
    Store(WriterLock),
    Ancestor(WriterLock),
}

/// CLI and MCP may have different meter ledgers. Serialize receipt lookup
/// through publication on the physical store. Preflight must not create
/// anything, so temporarily reserve an existing ancestor for a new store.
/// This needs advisory locks on read-only directory handles. Fail closed
/// on file systems (including some network mounts) without that support.
fn try_synthesis_lock(store: &Path) -> std::io::Result<SynthesisLock> {
    use std::io::ErrorKind;

    let absolute = std::path::absolute(store)?;
    let mut dir = absolute.as_path();
    let mut missing = None;
    while !dir.try_exists()? {
        // Creating a missing prefix before ".." could expose an existing
        // receipt that the read-only preflight could not have inspected.
        if dir.file_name().is_none() {
            return Err(std::io::Error::new(
                ErrorKind::InvalidInput,
                "cannot resolve the parent of a missing mission store component",
            ));
        }
        missing = Some(dir);
        dir = dir.parent().ok_or(ErrorKind::NotFound)?;
    }
    let root = fs::canonicalize(dir)?;
    if !root.is_dir() {
        return Err(ErrorKind::NotADirectory.into());
    }
    // Search permission is enough to traverse a directory. A peer with
    // the same access cannot lock an unreadable ancestor either. Never
    // ignore an error opening the store itself or taking an actual lock.
    let mut dirs = root.ancestors().filter_map(|path| {
        let ancestor = missing.is_some() || path != root;
        match fs::File::open(path) {
            Err(e) if ancestor && e.kind() == ErrorKind::PermissionDenied => None,
            result => Some(result),
        }
    });
    let writer = dirs.next().ok_or(ErrorKind::PermissionDenied)??;
    let writer = WriterLock(writer);
    writer.0.try_lock()?;
    if let Some(child) = missing
        && child.try_exists()?
    {
        return Err(ErrorKind::WouldBlock.into());
    }
    // Another writer might be transferring its ancestor lock to the
    // newly created store. On contention drop our handle before retrying.
    for parent in dirs {
        WriterLock(parent?).0.try_lock_shared()?;
    }
    Ok(if missing.is_some() {
        SynthesisLock::Ancestor(writer)
    } else {
        SynthesisLock::Store(writer)
    })
}

fn wait_for_writer<T>(
    store: &Path,
    cx: &DispatchCx,
    limit: Duration,
    attempt: impl Fn() -> std::io::Result<T>,
) -> Result<T, HandlerFault> {
    let deadline = Instant::now() + limit;
    loop {
        cx.checkpoint().map_err(unmapped)?;
        match attempt() {
            Ok(writer) => {
                cx.checkpoint().map_err(unmapped)?;
                return Ok(writer);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                #[cfg(test)]
                synthesis_lock_tests::on_contention();
                let remaining = deadline.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    return Err(unmapped(format!(
                        "mission store {} still busy after {} seconds. Retry the same request with the same key.",
                        store.display(),
                        limit.as_secs()
                    )));
                }
                let mut delay = Duration::from_millis(5).min(remaining);
                if let Some(end) = cx.deadline() {
                    delay = delay.min(end.saturating_duration_since(Instant::now()));
                }
                std::thread::sleep(delay);
            }
            Err(e) => {
                return Err(unmapped(format!(
                    "lock mission store {}: {e}",
                    store.display()
                )));
            }
        }
    }
}

impl SynthesisLock {
    /// Admission succeeded. Take the new store's lock before releasing its
    /// ancestor, so sibling stores need not wait for the solver or auditor.
    fn enter(self, store: &Path, cx: &DispatchCx) -> Result<WriterLock, HandlerFault> {
        cx.checkpoint().map_err(unmapped)?;
        match self {
            Self::Store(writer) => Ok(writer),
            Self::Ancestor(parent) => {
                fs::create_dir_all(store).map_err(|e| {
                    unmapped(format!("create mission store {}: {e}", store.display()))
                })?;
                let writer = wait_for_writer(store, cx, WRITER_WAIT, || {
                    let file = WriterLock(fs::File::open(store)?);
                    file.0.try_lock()?;
                    Ok(file)
                })?;
                drop(parent);
                Ok(writer)
            }
        }
    }
}

fn prepare_mission_synthesize(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let key = req
        .common
        .idempotency_key
        .as_deref()
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| HandlerFault::Refused {
            code: "FROB-REF-805".to_owned(),
            fields: RefusalFields {
                message: "mission.synthesize requires --key <idempotency_key>".to_owned(),
                pointer: "/idempotency_key".to_owned(),
                observed: "<absent>".to_owned(),
                required: "non-empty idempotency key".to_owned(),
                unit: String::new(),
                detail: None,
                affected_claims: vec![],
                retry: RetryPolicy::AfterChange,
                repairs: vec![Repair::new("Supply --key <string>")],
            },
        })?
        .to_owned();

    let raw_mission = req
        .args
        .get("mission")
        .and_then(Tree::as_str)
        .ok_or_else(|| {
            refuse_arg(
                "/mission",
                "<missing>",
                "path to .fmission file or inline JSON",
                "frob mission synthesize m.fmission --key ms-1 --json",
            )
        })?;
    let mut doc = load_mission_doc(raw_mission)?;

    if let Some(b_val) = req.args.get("budget_steps") {
        let Some(n) = b_val.as_int53() else {
            return Err(refuse_arg(
                "/budget_steps",
                "non-integer",
                "integer in 0..=1000000",
                "Pass --budget-steps 100",
            ));
        };
        if !(0..=1_000_000).contains(&n) {
            return Err(refuse_arg(
                "/budget_steps",
                n.to_string(),
                "0..=1000000",
                "Pass --budget-steps within 0..=1000000",
            ));
        }
        doc.budget_steps = Some(n as usize);
    }

    let store_dir = req
        .args
        .get("out_dir")
        .and_then(Tree::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(default_store_dir);

    let mission_digest = doc.digest().map_err(unmapped)?.to_hex();
    let req_digest_hex = hash_blob(
        format!(
            "{}:{}:{}:{:?}",
            req.digest.to_hex(),
            mission_digest,
            store_dir.display(),
            doc.budget_steps
        )
        .as_bytes(),
    )
    .to_hex();

    // Hold through admission. A rejected admission drops the prepared
    // closure and its lock without leaving a receipt or a lock file.
    let writer = wait_for_writer(&store_dir, cx, WRITER_WAIT, || {
        try_synthesis_lock(&store_dir)
    })?;
    if let Some(env) = replay_synthesis(&store_dir, &key, &req_digest_hex, &doc, &mission_digest)? {
        return Ok(Preflight::Replay(Box::new(env)));
    }

    Ok(Preflight::Prepared(Box::new(move |cx, _, _, _| {
        let _writer = writer.enter(&store_dir, cx)?;
        run_mission_synthesize(cx, &key, doc, store_dir, mission_digest, req_digest_hex)
    })))
}

fn run_mission_synthesize(
    cx: &DispatchCx,
    key: &str,
    doc: ExactMissionDoc,
    store_dir: PathBuf,
    mission_digest: String,
    req_digest_hex: String,
) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    cx.checkpoint().map_err(unmapped)?;

    let answer_id = synthesis_answer_id(&req_digest_hex);
    let answer_dir = store_dir.join(&answer_id);
    let answer_path = answer_dir.join("answer.json");
    let tpl = doc.template();

    let mut verified_artifacts: Vec<VerifiedArtifact> = Vec::new();
    let included_trees: Vec<Tree>;
    let excluded_trees: Vec<Tree>;
    let undecided_trees: Vec<Tree>;
    let mut uncertified_decided_cells: usize = 0;
    let mut exact_boundary_m: Option<String> = None;
    let mut boundary_included: Option<bool> = None;
    let steps_used: usize;
    let budget_exhausted: bool;

    match &doc.body {
        MissionBody::Docking(spec) => {
            let solved = solve_docking_family(spec, doc.quantifiers, doc.budget_steps)
                .map_err(|e| unmapped(format!("docking solver error: {e}")))?;
            steps_used = solved.steps_used;
            budget_exhausted = solved.budget_exhausted;

            let mut inc = Vec::new();
            let mut exc = Vec::new();
            let mut und: Vec<Tree> = solved
                .undecided
                .iter()
                .map(|c| docking_cell_tree(c, None))
                .collect();

            for cell in &solved.included {
                if doc.quantifiers == QuantifierOrder::JointForAllWorlds {
                    if let DockingPointVerdict::Included(wit) = &cell.verdict {
                        if let Some(tb) = &wit.two_branch {
                            let bundle_in = DockingBundleInput {
                                context: DockingContext {
                                    model: spec.model.clone(),
                                    class: EvidenceClass::Certified,
                                },
                                game: DockingGame {
                                    gains: cell.gains.clone(),
                                    command_bound: cell.representative_u,
                                    reading_error: cell.representative_eps,
                                    packet_arrival_time: cell.packet_arrival_time,
                                },
                                policy: ThresholdPolicy {
                                    probe: wit.probe,
                                    threshold: tb.threshold,
                                    without_packet: tb.without_packet,
                                    reading_le: tb.reading_le,
                                    reading_gt: tb.reading_gt,
                                },
                            };
                            let domain = docking_domain(cell)?;
                            let written = write_docking_interval_bundle(&bundle_in, &domain)
                                .map_err(|e| unmapped(format!("write docking bundle: {e}")))?;
                            let cid = format!("{}-finite-game", cell.id);
                            let art =
                                audit_and_issue(&cid, "finite-game", "family-inclusion", written)?;
                            verified_artifacts.push(art);
                            inc.push(docking_cell_tree(cell, Some(&cid)));
                        } else {
                            // `|G| > 2` k-branch policy has no `finite-game/1` certificate checker;
                            // leave unresolved rather than publishing an uncertified inclusion.
                            let undecided_cell = DockingCell {
                                verdict: DockingPointVerdict::Undecided {
                                    reason: format!(
                                        "k-branch causal docking policy for {} gains is outside finite-game/1 (2-branch threshold policies only); kept undecided rather than marking an uncertified inclusion",
                                        cell.gains.len()
                                    ),
                                },
                                ..cell.clone()
                            };
                            und.push(docking_cell_tree(&undecided_cell, None));
                        }
                    } else {
                        uncertified_decided_cells += 1;
                        inc.push(docking_cell_tree(cell, None));
                    }
                } else {
                    uncertified_decided_cells += 1;
                    inc.push(docking_cell_tree(cell, None));
                }
            }
            included_trees = inc;

            for cell in &solved.excluded {
                if doc.quantifiers == QuantifierOrder::JointForAllWorlds {
                    if let DockingPointVerdict::Excluded(refut) = &cell.verdict {
                        if cell.gains.len() >= 2 {
                            let exc_in = DockingExclusionInput {
                                context: DockingContext {
                                    model: spec.model.clone(),
                                    class: EvidenceClass::Certified,
                                },
                                game: DockingGame {
                                    gains: cell.gains.clone(),
                                    command_bound: cell.representative_u,
                                    reading_error: cell.representative_eps,
                                    packet_arrival_time: cell.packet_arrival_time,
                                },
                                merged_observations: spec.merge_observations,
                                witness: AliasPairWitness {
                                    gain_a: refut.gain_a,
                                    gain_b: refut.gain_b,
                                    reason: map_alias_reason(refut.reason),
                                    probe: refut.witness_probe,
                                    shared_reading: refut.shared_reading,
                                },
                            };
                            let domain = docking_domain(cell)?;
                            let written = write_alias_pair_interval_bundle(&exc_in, &domain)
                                .map_err(|e| unmapped(format!("write alias-pair bundle: {e}")))?;
                            let cid = format!("{}-alias-pair", cell.id);
                            let art =
                                audit_and_issue(&cid, "alias-pair", "family-exclusion", written)?;
                            verified_artifacts.push(art);
                            exc.push(docking_cell_tree(cell, Some(&cid)));
                        } else {
                            // `alias-pair/1` requires at least 2 distinct gains; keep singleton
                            // infeasibility undecided rather than publishing an uncertified exclusion.
                            let undecided_cell = DockingCell {
                                verdict: DockingPointVerdict::Undecided {
                                    reason: format!(
                                        "singleton gain exclusion ({}) has no alias-pair/1 certificate (alias-pair/1 requires >= 2 distinct gains); kept undecided rather than claiming certified exclusion",
                                        refut.explanation
                                    ),
                                },
                                ..cell.clone()
                            };
                            und.push(docking_cell_tree(&undecided_cell, None));
                        }
                    } else {
                        uncertified_decided_cells += 1;
                        exc.push(docking_cell_tree(cell, None));
                    }
                } else {
                    uncertified_decided_cells += 1;
                    exc.push(docking_cell_tree(cell, None));
                }
            }
            excluded_trees = exc;
            undecided_trees = und;
        }
        MissionBody::Stance(spec) => {
            let solved = solve_stance_family(spec, doc.quantifiers, doc.budget_steps)
                .map_err(|e| unmapped(format!("stance solver error: {e}")))?;
            steps_used = solved.steps_used;
            budget_exhausted = solved.budget_exhausted;
            exact_boundary_m = solved.exact_boundary_m.map(format_ratio);
            boundary_included = solved.boundary_included;

            let ordered_ports = OrderedPorts::new(
                spec.ports
                    .iter()
                    .map(|p| PortId::new(p.clone()))
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|e| unmapped(format!("ordered ports: {e}")))?,
            )
            .map_err(|e| unmapped(format!("ordered ports: {e}")))?;

            let mut inc = Vec::new();
            for reg in &solved.included {
                let mut cert_ids = Vec::new();
                let mut entries = vec![
                    ("id".to_owned(), text(&reg.id)),
                    ("parameter".to_owned(), text(&reg.parameter)),
                    ("interval".to_owned(), interval_tree(reg.interval)),
                ];
                if doc.quantifiers == QuantifierOrder::JointForAllWorlds {
                    let bundle_lo = StanceBundleInput {
                        context: StanceContext {
                            model: spec.model.clone(),
                            ports: ordered_ports.clone(),
                            authority: ForceAuthority::IndependentNormalForce,
                            class: EvidenceClass::Certified,
                        },
                        coordinates_m: reg.coordinates_m.to_vec(),
                        capacities_newton: spec.capacities_newton.to_vec(),
                        force_floors_newton: spec.force_floors_newton.to_vec(),
                        weight_newton: spec.weight_newton,
                        load_box: LoadBox {
                            px: spec.load_px,
                            py: spec.load_py,
                        },
                        vertices: stance_vertices_to_lemma(&reg.vertices),
                    };
                    let written_lo = write_stance_bundle(&bundle_lo)
                        .map_err(|e| unmapped(format!("write stance lp-primal: {e}")))?;
                    let cid_lo = format!("{}-lp-primal-lo", reg.id);
                    let art_lo =
                        audit_and_issue(&cid_lo, "lp-primal", "family-inclusion", written_lo)?;
                    cert_ids.push(cid_lo);
                    verified_artifacts.push(art_lo);

                    if let (Some(coords_hi), Some(verts_hi)) = (
                        &reg.upper_endpoint_coordinates_m,
                        &reg.upper_endpoint_vertices,
                    ) {
                        let bundle_hi = StanceBundleInput {
                            context: StanceContext {
                                model: spec.model.clone(),
                                ports: ordered_ports.clone(),
                                authority: ForceAuthority::IndependentNormalForce,
                                class: EvidenceClass::Certified,
                            },
                            coordinates_m: coords_hi.to_vec(),
                            capacities_newton: spec.capacities_newton.to_vec(),
                            force_floors_newton: spec.force_floors_newton.to_vec(),
                            weight_newton: spec.weight_newton,
                            load_box: LoadBox {
                                px: spec.load_px,
                                py: spec.load_py,
                            },
                            vertices: stance_vertices_to_lemma(verts_hi),
                        };
                        let written_hi = write_stance_bundle(&bundle_hi)
                            .map_err(|e| unmapped(format!("write stance lp-primal upper: {e}")))?;
                        let cid_hi = format!("{}-lp-primal-hi", reg.id);
                        let art_hi =
                            audit_and_issue(&cid_hi, "lp-primal", "family-inclusion", written_hi)?;
                        cert_ids.push(cid_hi);
                        verified_artifacts.push(art_hi);
                    }
                    entries.extend([
                        (
                            "witness_half_width_m".to_owned(),
                            text(format_ratio(reg.witness_half_width_m)),
                        ),
                        (
                            "witness_center_shift_x_m".to_owned(),
                            text(format_ratio(reg.witness_center_shift_x_m)),
                        ),
                        (
                            "vertices".to_owned(),
                            arr(reg.vertices.iter().map(stance_vertex_tree)),
                        ),
                    ]);
                } else {
                    uncertified_decided_cells += 1;
                    if solved.per_load_witnesses.len() != 4 {
                        return Err(unmapped(format!(
                            "expected 4 per-load stance witnesses, got {}",
                            solved.per_load_witnesses.len()
                        )));
                    }
                    let per_load_trees: Vec<Tree> = solved
                        .per_load_witnesses
                        .iter()
                        .map(stance_per_load_witness_tree)
                        .collect::<Result<_, _>>()?;
                    entries.push(("per_load_witnesses".to_owned(), arr(per_load_trees)));
                }
                entries.push((
                    "certificate_ids".to_owned(),
                    arr(cert_ids.into_iter().map(text)),
                ));
                inc.push(Tree::Obj(entries));
            }
            included_trees = inc;

            let mut exc = Vec::new();
            for reg in &solved.excluded {
                let mut cert_id: Option<String> = None;
                let (farkas_mode, multipliers, gap_tree, v_iv_tree) = match &reg.farkas {
                    StanceFarkasCertificateSpec::Fixed {
                        matrix,
                        rhs_newton,
                        multipliers,
                        gap,
                    } => {
                        if doc.quantifiers == QuantifierOrder::JointForAllWorlds {
                            let fin = FarkasBundleInput {
                                context: FarkasContext {
                                    model: spec.model.clone(),
                                    ports: ordered_ports.clone(),
                                    authority: ForceAuthority::IndependentNormalForce,
                                    class: EvidenceClass::Certified,
                                },
                                matrix: matrix.clone(),
                                capacities_newton: spec.capacities_newton.to_vec(),
                                force_floors_newton: spec.force_floors_newton.to_vec(),
                                multipliers: multipliers.clone(),
                                rhs: FarkasRhs::Fixed {
                                    rhs_newton: rhs_newton.clone(),
                                },
                            };
                            let written = write_farkas_bundle(&fin)
                                .map_err(|e| unmapped(format!("write fixed lp-farkas: {e}")))?;
                            let cid = format!("{}-lp-farkas", reg.id);
                            let art =
                                audit_and_issue(&cid, "lp-farkas", "family-exclusion", written)?;
                            cert_id = Some(cid);
                            verified_artifacts.push(art);
                        } else {
                            uncertified_decided_cells += 1;
                        }
                        (
                            "fixed",
                            multipliers.clone(),
                            text(format_ratio(*gap)),
                            Tree::Null,
                        )
                    }
                    StanceFarkasCertificateSpec::AffineInverseWidth {
                        matrix,
                        parameter_name,
                        offset,
                        slope,
                        v_interval,
                        multipliers,
                        gap_at_lower_v,
                        gap_at_upper_v,
                    } => {
                        if doc.quantifiers == QuantifierOrder::JointForAllWorlds {
                            let fin = FarkasBundleInput {
                                context: FarkasContext {
                                    model: spec.model.clone(),
                                    ports: ordered_ports.clone(),
                                    authority: ForceAuthority::IndependentNormalForce,
                                    class: EvidenceClass::Certified,
                                },
                                matrix: matrix.clone(),
                                capacities_newton: spec.capacities_newton.to_vec(),
                                force_floors_newton: spec.force_floors_newton.to_vec(),
                                multipliers: multipliers.clone(),
                                rhs: FarkasRhs::Affine {
                                    parameter: AffineParameter {
                                        name: parameter_name.clone(),
                                        unit: ParameterUnit::InverseMetre,
                                    },
                                    offset: offset.clone(),
                                    slope: slope.clone(),
                                    domain: RationalInterval {
                                        lower: v_interval.lo,
                                        upper: v_interval.hi,
                                        lower_closed: v_interval.lo_closed,
                                        upper_closed: v_interval.hi_closed,
                                    },
                                },
                            };
                            let written = write_farkas_bundle(&fin)
                                .map_err(|e| unmapped(format!("write affine lp-farkas: {e}")))?;
                            let cid = format!("{}-lp-farkas-affine", reg.id);
                            let art =
                                audit_and_issue(&cid, "lp-farkas", "family-exclusion", written)?;
                            cert_id = Some(cid);
                            verified_artifacts.push(art);
                        } else {
                            uncertified_decided_cells += 1;
                        }
                        (
                            "affine-rhs-interval",
                            multipliers.clone(),
                            obj([
                                ("at_lower_v", text(format_ratio(*gap_at_lower_v))),
                                ("at_upper_v", text(format_ratio(*gap_at_upper_v))),
                            ]),
                            interval_tree(*v_interval),
                        )
                    }
                };
                exc.push(obj([
                    ("id", text(&reg.id)),
                    ("parameter", text(&reg.parameter)),
                    ("interval", interval_tree(reg.interval)),
                    (
                        "failing_load_corner",
                        arr([
                            text(format_ratio(reg.failing_load_corner[0])),
                            text(format_ratio(reg.failing_load_corner[1])),
                        ]),
                    ),
                    ("farkas_mode", text(farkas_mode)),
                    (
                        "multipliers",
                        arr(multipliers.into_iter().map(|m| text(format_ratio(m)))),
                    ),
                    ("gap", gap_tree),
                    ("v_interval", v_iv_tree),
                    ("explanation", text(&reg.explanation)),
                    ("certificate_id", cert_id.map_or(Tree::Null, text)),
                ]));
            }
            excluded_trees = exc;

            undecided_trees = solved
                .undecided
                .iter()
                .map(|u| {
                    obj([
                        ("id", text(&u.id)),
                        ("parameter", text(&u.parameter)),
                        ("interval", interval_tree(u.interval)),
                        ("reason", text(&u.reason)),
                    ])
                })
                .collect();
        }
    }

    // All certificates passed independent `frob-cert` audit -> persist artifacts & stored answer!
    cx.checkpoint().map_err(unmapped)?;
    let cert_records = write_verified_artifacts(&answer_dir, &verified_artifacts)?;
    let all_certs_verified = !cert_records.is_empty() && uncertified_decided_cells == 0;
    let claims: Vec<ClaimProduct> = if all_certs_verified {
        verified_artifacts
            .iter()
            .map(|a| a.claim_product.clone())
            .collect()
    } else {
        Vec::new()
    };

    let answer_core = obj([
        ("schema", text(ANSWER_SCHEMA)),
        ("answer_id", text(&answer_id)),
        ("answer_path", text(answer_path.display())),
        ("template", text(tpl.as_str())),
        ("family", text(&doc.family)),
        ("model", text(doc.model())),
        ("mission_digest", text(&mission_digest)),
        ("quantifiers", text(doc.quantifiers.code(tpl))),
        ("quantifier_echo", text(doc.quantifier_echo())),
        ("observation_summary", text(doc.observation_summary())),
        (
            "exact_boundary_m",
            exact_boundary_m.clone().map_or(Tree::Null, text),
        ),
        (
            "boundary_included",
            boundary_included.map_or(Tree::Null, Tree::Bool),
        ),
        ("included", arr(included_trees)),
        ("excluded", arr(excluded_trees)),
        ("undecided", arr(undecided_trees)),
        ("certificates", arr(cert_records)),
        ("all_certificates_verified", Tree::Bool(all_certs_verified)),
        ("steps_used", num(steps_used)),
        ("budget_exhausted", Tree::Bool(budget_exhausted)),
    ]);

    // Persist canonical stored answer with explicit constant-false authorization flags.
    let mut stored_doc = answer_core.clone();
    if let Tree::Obj(members) = &mut stored_doc {
        members.push((
            "authorization".to_owned(),
            obj([
                ("execution_authorized", Tree::Bool(false)),
                ("hardware_safety_signoff", Tree::Bool(false)),
                ("sim_to_real_certified", Tree::Bool(false)),
            ]),
        ));
    }
    let stored_canon = stored_doc.to_canonical().map_err(unmapped)?;
    fs::write(&answer_path, stored_canon.as_bytes())
        .map_err(|e| unmapped(format!("write answer.json: {e}")))?;
    save_idempotency_receipt(
        &store_dir,
        key,
        &req_digest_hex,
        &answer_path,
        hash_blob(stored_canon.as_bytes()),
    )?;
    #[cfg(feature = "meter")]
    cx.record_published(false);

    let mut response_body = answer_core;
    if let Tree::Obj(members) = &mut response_body {
        members.push(("replayed_idempotent".to_owned(), Tree::Bool(false)));
    }
    certified_envelope(
        "mission.synthesize",
        doc.model(),
        &response_body,
        &claims,
        started.elapsed().as_millis() as u64,
    )
}

/// A joint certificate covers the entire cell, including the exact endpoint flags.
/// Point certificates keep the original fixed-design domain.
fn docking_domain(cell: &DockingCell) -> Result<DockingDomain, HandlerFault> {
    let iv = cell.interval;
    if iv.is_point() {
        return Ok(DockingDomain::Fixed);
    }
    let interval = RationalInterval {
        lower: iv.lo,
        upper: iv.hi,
        lower_closed: iv.lo_closed,
        upper_closed: iv.hi_closed,
    };
    match cell.parameter.as_str() {
        "command_bound" => Ok(DockingDomain::CommandBound(interval)),
        "reading_error" => Ok(DockingDomain::ReadingError(interval)),
        name => Err(unmapped(format!("unknown docking parameter {name}"))),
    }
}

fn docking_cell_tree(cell: &DockingCell, cert_id: Option<&str>) -> Tree {
    let certified_range = cert_id.is_some() && !cell.interval.is_point();
    let mut entries = vec![
        ("id".to_owned(), text(&cell.id)),
        ("parameter".to_owned(), text(&cell.parameter)),
        ("interval".to_owned(), interval_tree(cell.interval)),
        (
            "representative_u".to_owned(),
            text(format_ratio(cell.representative_u)),
        ),
        (
            "representative_eps".to_owned(),
            text(format_ratio(cell.representative_eps)),
        ),
        (
            "packet_arrival_time".to_owned(),
            text(format_ratio(cell.packet_arrival_time)),
        ),
        (
            "gains".to_owned(),
            arr(cell.gains.iter().map(|g| text(format_ratio(*g)))),
        ),
        (
            "certificate_id".to_owned(),
            cert_id.map_or(Tree::Null, text),
        ),
    ];
    match &cell.verdict {
        DockingPointVerdict::Included(wit) => {
            entries.push(("status".to_owned(), text("included")));
            let mut pol = vec![
                ("probe".to_owned(), text(format_ratio(wit.probe))),
                (
                    "branches".to_owned(),
                    arr(wit.branches.iter().map(|b| {
                        obj([
                            (
                                "max_reading",
                                b.max_reading.map_or(Tree::Null, |r| text(format_ratio(r))),
                            ),
                            (
                                "commands",
                                arr(b.commands.iter().map(|c| text(format_ratio(*c)))),
                            ),
                        ])
                    })),
                ),
            ];
            if let Some(tb) = &wit.two_branch {
                pol.push(("threshold".to_owned(), text(format_ratio(tb.threshold))));
                pol.push((
                    "without_packet".to_owned(),
                    arr(tb.without_packet.iter().map(|r| text(format_ratio(*r)))),
                ));
                pol.push((
                    "reading_le".to_owned(),
                    arr(tb.reading_le.iter().map(|r| text(format_ratio(*r)))),
                ));
                pol.push((
                    "reading_gt".to_owned(),
                    arr(tb.reading_gt.iter().map(|r| text(format_ratio(*r)))),
                ));
            }
            pol.push((
                "separation_margin".to_owned(),
                wit.separation_margin
                    .map_or(Tree::Null, |m| text(format_ratio(m))),
            ));
            pol.push((
                "winning_probe_intervals".to_owned(),
                arr(wit
                    .winning_probe_set
                    .pieces
                    .iter()
                    .map(|&iv| interval_tree(iv))),
            ));
            if certified_range {
                pol.push((
                    "uniform_separation_margin_inf".to_owned(),
                    wit.uniform_separation_margin_inf
                        .map_or(Tree::Null, |m| text(format_ratio(m))),
                ));
                pol.push((
                    "uniform_winning_probe_intervals".to_owned(),
                    arr(wit
                        .uniform_winning_probe_set
                        .pieces
                        .iter()
                        .map(|&iv| interval_tree(iv))),
                ));
            }
            pol.push((
                "trajectories".to_owned(),
                arr(wit.trajectories.iter().map(|t| {
                    obj([
                        ("gain", text(format_ratio(t.gain))),
                        (
                            "commands",
                            arr(t.commands.iter().map(|c| text(format_ratio(*c)))),
                        ),
                        (
                            "reading_interval",
                            arr(t.reading_interval.iter().map(|r| text(format_ratio(*r)))),
                        ),
                        ("terminal_position", text(format_ratio(t.terminal_position))),
                        ("terminal_velocity", text(format_ratio(t.terminal_velocity))),
                    ])
                })),
            ));
            entries.push(("policy".to_owned(), Tree::Obj(pol)));
        }
        DockingPointVerdict::IncludedPerWorld(pw) => {
            entries.push(("status".to_owned(), text("included-per-world")));
            entries.push((
                "per_world_trajectories".to_owned(),
                arr(pw.trajectories.iter().map(|t| {
                    obj([
                        ("gain", text(format_ratio(t.gain))),
                        (
                            "commands",
                            arr(t.commands.iter().map(|c| text(format_ratio(*c)))),
                        ),
                        (
                            "reading_interval",
                            arr(t.reading_interval.iter().map(|r| text(format_ratio(*r)))),
                        ),
                        ("terminal_position", text(format_ratio(t.terminal_position))),
                        ("terminal_velocity", text(format_ratio(t.terminal_velocity))),
                    ])
                })),
            ));
        }
        DockingPointVerdict::Excluded(refut) => {
            entries.push(("status".to_owned(), text("excluded")));
            let mut fields = vec![
                ("reason", text(refut.reason.as_str())),
                ("gain_a", text(format_ratio(refut.gain_a))),
                ("gain_b", text(format_ratio(refut.gain_b))),
                ("witness_probe", text(format_ratio(refut.witness_probe))),
                ("shared_reading", text(format_ratio(refut.shared_reading))),
                (
                    "reading_interval_a",
                    arr([
                        text(format_ratio(refut.reading_interval_a[0])),
                        text(format_ratio(refut.reading_interval_a[1])),
                    ]),
                ),
                (
                    "reading_interval_b",
                    arr([
                        text(format_ratio(refut.reading_interval_b[0])),
                        text(format_ratio(refut.reading_interval_b[1])),
                    ]),
                ),
                (
                    "separation_residual",
                    text(format_ratio(refut.separation_residual)),
                ),
                (
                    "worst_case_position_error_lb_m",
                    text(format_ratio(refut.worst_case_position_error_lb_m)),
                ),
                ("explanation", text(&refut.explanation)),
            ];
            if certified_range {
                fields.push((
                    "cell_worst_case_position_error_lb_m",
                    text(format_ratio(refut.cell_worst_case_position_error_lb_m)),
                ));
            }
            entries.push(("refutation".to_owned(), obj(fields)));
        }
        DockingPointVerdict::Undecided { reason } => {
            entries.push(("status".to_owned(), text("undecided")));
            entries.push(("reason".to_owned(), text(reason)));
        }
    }
    Tree::Obj(entries)
}

fn stance_vertices_to_lemma(verts: &[StanceCornerWitness; 4]) -> [StanceVertex; 4] {
    std::array::from_fn(|i| StanceVertex {
        first_moment: verts[i].first_moment,
        support_torque: verts[i].support_torque,
        forces_newton: verts[i].forces_newton.to_vec(),
    })
}

fn stance_corner_entries(
    first_moment: [Ratio; 2],
    support_torque: [Ratio; 3],
    forces_newton: &[Ratio; 4],
) -> Vec<(String, Tree)> {
    vec![
        (
            "first_moment".to_owned(),
            arr([
                text(format_ratio(first_moment[0])),
                text(format_ratio(first_moment[1])),
            ]),
        ),
        (
            "support_torque".to_owned(),
            arr([
                text(format_ratio(support_torque[0])),
                text(format_ratio(support_torque[1])),
                text(format_ratio(support_torque[2])),
            ]),
        ),
        (
            "forces_newton".to_owned(),
            arr(forces_newton.iter().map(|f| text(format_ratio(*f)))),
        ),
    ]
}

fn stance_vertex_tree(v: &StanceCornerWitness) -> Tree {
    Tree::Obj(stance_corner_entries(
        v.first_moment,
        v.support_torque,
        &v.forces_newton,
    ))
}

fn stance_per_load_witness_tree(w: &StancePerLoadWitness) -> Result<Tree, HandlerFault> {
    let neg_px =
        rat_neg(w.load_corner[0]).map_err(|e| unmapped(format!("stance witness torque: {e}")))?;
    let mut entries = stance_corner_entries(
        w.load_corner,
        [w.load_corner[1], neg_px, Ratio::zero()],
        &w.forces_newton,
    );
    entries.splice(
        2..2,
        [
            (
                "chosen_half_width_m".to_owned(),
                text(format_ratio(w.chosen_half_width_m)),
            ),
            (
                "chosen_center_shift_x_m".to_owned(),
                text(format_ratio(w.chosen_center_shift_x_m)),
            ),
        ],
    );
    Ok(Tree::Obj(entries))
}

// ============================================================================
// Stored answer readers: mission.show, mission.refute, mission.separate
// ============================================================================

fn resolve_answer_path(req: &ResolvedRequest) -> Result<PathBuf, HandlerFault> {
    let raw = req
        .args
        .get("answer")
        .and_then(Tree::as_str)
        .ok_or_else(|| {
            refuse_arg(
                "/answer",
                "<missing>",
                "path to answer.json, answer directory, or answer_id (ma:...)",
                "Pass the answer_path returned by `frob mission synthesize`",
            )
        })?;
    let p = Path::new(raw);
    if p.is_file() {
        return Ok(p.to_path_buf());
    }
    if p.is_dir() && p.join("answer.json").is_file() {
        return Ok(p.join("answer.json"));
    }
    let store = req
        .args
        .get("store")
        .and_then(Tree::as_str)
        .map(PathBuf::from)
        .unwrap_or_else(default_store_dir);
    let by_id = store.join(raw).join("answer.json");
    if by_id.is_file() {
        return Ok(by_id);
    }
    Err(refuse_arg(
        "/answer",
        raw,
        "existing stored mission answer file or answer_id",
        "Run `frob mission synthesize <mission> --key <k> --json` first and pass its `answer_path`",
    ))
}

fn load_stored_answer_tree(path: &Path) -> Result<Tree, HandlerFault> {
    let bytes = fs::read(path).map_err(|e| {
        refuse_arg(
            "/answer",
            path.display().to_string(),
            "readable answer.json",
            format!("Check answer_path (I/O: {e})"),
        )
    })?;
    parse_stored_answer(path, &bytes)
}

fn parse_stored_answer(path: &Path, bytes: &[u8]) -> Result<Tree, HandlerFault> {
    const AUTH_FLAGS: [&str; 3] = [
        "execution_authorized",
        "hardware_safety_signoff",
        "sim_to_real_certified",
    ];
    let refuse_auth = |pointer: String, observed: String, message: String, required: &str| {
        HandlerFault::Refused {
            code: "FROB-REF-816".to_owned(),
            fields: RefusalFields {
                message,
                pointer,
                observed,
                required: required.to_owned(),
                unit: String::new(),
                detail: None,
                affected_claims: vec![],
                retry: RetryPolicy::Never,
                repairs: vec![Repair::new(
                    "Re-generate the answer via `frob mission synthesize`.",
                )],
            },
        }
    };
    let tree = Tree::parse(bytes).map_err(|e| {
        refuse_arg(
            "/answer",
            path.display().to_string(),
            "valid canonical frob.mission.answer/1 JSON",
            format!(
                "Re-run `frob mission synthesize` (parse error: {})",
                e.message
            ),
        )
    })?;
    // Enforce exact constant-false authorization flags on stored answers (FROB-REF-816).
    let auth = tree.get("authorization").ok_or_else(|| {
        refuse_auth(
            "/authorization".to_owned(),
            "missing:authorization".to_owned(),
            "stored answer is missing authorization flags".to_owned(),
            "all three authorization flags false",
        )
    })?;
    let Some(auth_members) = auth.as_object() else {
        return Err(refuse_auth(
            "/authorization".to_owned(),
            "not-false:authorization".to_owned(),
            "stored answer authorization must be a JSON object".to_owned(),
            "object with all three authorization flags false",
        ));
    };
    for flag in AUTH_FLAGS {
        let observed = match auth.get(flag) {
            Some(Tree::Bool(false)) => continue,
            Some(Tree::Bool(true)) => format!("true:{flag}"),
            Some(_) => format!("not-false:{flag}"),
            None => format!("missing:{flag}"),
        };
        return Err(refuse_auth(
            format!("/authorization/{flag}"),
            observed,
            format!("stored answer authorization flag `{flag}` must be false"),
            "false",
        ));
    }
    if let Some((extra, _)) = auth_members
        .iter()
        .find(|(key, _)| !AUTH_FLAGS.contains(&key.as_str()))
    {
        return Err(refuse_auth(
            format!("/authorization/{extra}"),
            format!("extra:{extra}"),
            format!("stored answer authorization contains unexpected field `{extra}`"),
            "only the three constant-false authorization flags",
        ));
    }
    if auth_members.len() != AUTH_FLAGS.len() {
        return Err(refuse_auth(
            "/authorization".to_owned(),
            "extra:duplicate".to_owned(),
            "stored answer authorization contains duplicate or unexpected entries".to_owned(),
            "only the three constant-false authorization flags",
        ));
    }
    if tree.get("schema").and_then(Tree::as_str) != Some(ANSWER_SCHEMA) {
        return Err(refuse_arg(
            "/schema",
            tree.get("schema")
                .and_then(Tree::as_str)
                .unwrap_or("<missing>"),
            ANSWER_SCHEMA,
            "Pass a stored answer produced by `frob mission synthesize`",
        ));
    }
    Ok(tree)
}

fn load_checked_stored_answer(path: &Path) -> Result<Tree, HandlerFault> {
    let stored = load_stored_answer_tree(path)?;
    replay::check_stored_answer_for_reader(&stored).ok_or_else(|| {
        refuse_arg(
            "/answer",
            "inconsistent stored mission answer",
            "self-consistent frob.mission.answer/1 document",
            "Re-run `frob mission synthesize` to regenerate an intact stored answer",
        )
    })?;
    Ok(stored)
}

fn strip_stored_only_fields(tree: &Tree) -> Tree {
    let Some(members) = tree.as_object() else {
        return tree.clone();
    };
    Tree::Obj(
        members
            .iter()
            .filter(|(k, _)| k != "authorization")
            .cloned()
            .collect(),
    )
}

fn mission_show(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    cx.checkpoint().map_err(unmapped)?;
    let path = resolve_answer_path(req)?;
    let stored = load_checked_stored_answer(&path)?;
    let model = stored
        .get("model")
        .and_then(Tree::as_str)
        .unwrap_or("mission:stored");
    let body = strip_stored_only_fields(&stored);
    estimated_envelope(
        "mission.show",
        model,
        &body,
        started.elapsed().as_millis() as u64,
    )
}

fn mission_refute(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    cx.checkpoint().map_err(unmapped)?;
    let path = resolve_answer_path(req)?;
    let stored = load_checked_stored_answer(&path)?;
    let model = stored
        .get("model")
        .and_then(Tree::as_str)
        .unwrap_or("mission:stored");
    let excluded = stored
        .get("excluded")
        .and_then(Tree::as_array)
        .unwrap_or(&[]);
    let certs = stored
        .get("certificates")
        .and_then(Tree::as_array)
        .unwrap_or(&[]);

    let mut refutations = Vec::with_capacity(excluded.len());
    for cell in excluded {
        let cid = cell.get("certificate_id").and_then(Tree::as_str);
        let cert = cid.and_then(|id| {
            certs
                .iter()
                .find(|c| c.get("cell_id").and_then(Tree::as_str) == Some(id))
                .cloned()
        });
        refutations.push(obj([
            ("cell", cell.clone()),
            ("certificate", cert.unwrap_or(Tree::Null)),
        ]));
    }

    let body = obj([
        (
            "answer_id",
            stored.get("answer_id").cloned().unwrap_or(Tree::Null),
        ),
        (
            "template",
            stored.get("template").cloned().unwrap_or(Tree::Null),
        ),
        (
            "quantifiers",
            stored.get("quantifiers").cloned().unwrap_or(Tree::Null),
        ),
        (
            "quantifier_echo",
            stored.get("quantifier_echo").cloned().unwrap_or(Tree::Null),
        ),
        (
            "exact_boundary_m",
            stored
                .get("exact_boundary_m")
                .cloned()
                .unwrap_or(Tree::Null),
        ),
        ("has_refutations", Tree::Bool(!refutations.is_empty())),
        ("excluded_count", num(refutations.len())),
        ("refutations", arr(refutations)),
    ]);
    estimated_envelope(
        "mission.refute",
        model,
        &body,
        started.elapsed().as_millis() as u64,
    )
}

fn field_or_null(tree: Option<&Tree>, key: &str) -> Tree {
    tree.and_then(|t| t.get(key)).cloned().unwrap_or(Tree::Null)
}

fn docking_interval_is_point(interval: Option<&Tree>) -> Option<bool> {
    let iv = interval?;
    let lo = parse_ratio(iv.get("lo")?.as_str()?).ok()?;
    let hi = parse_ratio(iv.get("hi")?.as_str()?).ok()?;
    let lo_closed = iv.get("lo_closed")?.as_bool()?;
    let hi_closed = iv.get("hi_closed")?.as_bool()?;
    RatInterval::new(lo, hi, lo_closed, hi_closed).map(RatInterval::is_point)
}

fn docking_representative_scope(cell: &Tree) -> Tree {
    match docking_interval_is_point(cell.get("interval")) {
        Some(true) => text("point"),
        Some(false) => text("representative-point-only"),
        None => Tree::Null,
    }
}

fn docking_bound_scope(refutation: Option<&Tree>) -> Tree {
    let Some(r) = refutation else {
        return Tree::Null;
    };
    let (Some(ga_raw), Some(gb_raw)) = (
        r.get("gain_a").and_then(Tree::as_str),
        r.get("gain_b").and_then(Tree::as_str),
    ) else {
        return Tree::Null;
    };
    let (Ok(ga), Ok(gb)) = (parse_ratio(ga_raw), parse_ratio(gb_raw)) else {
        return Tree::Null;
    };
    if ga == gb {
        text("selected-point-single-world-rest-terminal")
    } else {
        text("selected-point-pair-rest-terminal-infimum")
    }
}

fn mission_separate(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    let started = Instant::now();
    cx.checkpoint().map_err(unmapped)?;
    let path = resolve_answer_path(req)?;
    let stored = load_checked_stored_answer(&path)?;
    let model = stored
        .get("model")
        .and_then(Tree::as_str)
        .unwrap_or("mission:stored");
    let template = stored
        .get("template")
        .and_then(Tree::as_str)
        .unwrap_or("docking");
    let is_per_world_stance =
        stored.get("quantifiers").and_then(Tree::as_str) == Some("forall-loads-exists-stance");
    let included = stored
        .get("included")
        .and_then(Tree::as_array)
        .unwrap_or(&[]);
    let excluded = stored
        .get("excluded")
        .and_then(Tree::as_array)
        .unwrap_or(&[]);

    let mut separable_cells = Vec::new();
    for cell in included {
        if template == "docking" {
            let policy = cell.get("policy");
            let mut fields = vec![
                ("id", field_or_null(Some(cell), "id")),
                ("parameter", field_or_null(Some(cell), "parameter")),
                ("interval", field_or_null(Some(cell), "interval")),
                (
                    "representative_u",
                    field_or_null(Some(cell), "representative_u"),
                ),
                (
                    "representative_eps",
                    field_or_null(Some(cell), "representative_eps"),
                ),
                (
                    "packet_arrival_time",
                    field_or_null(Some(cell), "packet_arrival_time"),
                ),
                ("gains", field_or_null(Some(cell), "gains")),
                ("status", field_or_null(Some(cell), "status")),
                ("representative_scope", docking_representative_scope(cell)),
                ("probe", field_or_null(policy, "probe")),
                ("threshold", field_or_null(policy, "threshold")),
                (
                    "separation_margin",
                    field_or_null(policy, "separation_margin"),
                ),
                (
                    "trajectories",
                    policy
                        .and_then(|p| p.get("trajectories"))
                        .or_else(|| cell.get("per_world_trajectories"))
                        .cloned()
                        .unwrap_or_else(|| Tree::Arr(Vec::new())),
                ),
            ];
            for key in [
                "uniform_separation_margin_inf",
                "uniform_winning_probe_intervals",
            ] {
                if let Some(value) = policy.and_then(|p| p.get(key)) {
                    fields.push((key, value.clone()));
                }
            }
            separable_cells.push(obj(fields));
        } else {
            let mut entries = vec![
                (
                    "id".to_owned(),
                    cell.get("id").cloned().unwrap_or(Tree::Null),
                ),
                (
                    "interval".to_owned(),
                    cell.get("interval").cloned().unwrap_or(Tree::Null),
                ),
                (
                    "observed_before_decision".to_owned(),
                    arr([text("P_x"), text("P_y")]),
                ),
            ];
            if is_per_world_stance {
                entries.push((
                    "per_load_witnesses".to_owned(),
                    cell.get("per_load_witnesses")
                        .cloned()
                        .unwrap_or(Tree::Null),
                ));
            } else {
                entries.push((
                    "witness_half_width_m".to_owned(),
                    cell.get("witness_half_width_m")
                        .cloned()
                        .unwrap_or(Tree::Null),
                ));
            }
            separable_cells.push(Tree::Obj(entries));
        }
    }

    let mut blocked_cells = Vec::new();
    for cell in excluded {
        if template == "docking" {
            let r = cell.get("refutation");
            let mut fields = vec![
                ("id", field_or_null(Some(cell), "id")),
                ("parameter", field_or_null(Some(cell), "parameter")),
                ("interval", field_or_null(Some(cell), "interval")),
                (
                    "representative_u",
                    field_or_null(Some(cell), "representative_u"),
                ),
                (
                    "representative_eps",
                    field_or_null(Some(cell), "representative_eps"),
                ),
                (
                    "packet_arrival_time",
                    field_or_null(Some(cell), "packet_arrival_time"),
                ),
                ("gains", field_or_null(Some(cell), "gains")),
                ("status", field_or_null(Some(cell), "status")),
                ("representative_scope", docking_representative_scope(cell)),
                ("bound_scope", docking_bound_scope(r)),
                ("reason", field_or_null(r, "reason")),
                (
                    "alias_pair",
                    arr([field_or_null(r, "gain_a"), field_or_null(r, "gain_b")]),
                ),
                ("witness_probe", field_or_null(r, "witness_probe")),
                ("shared_reading", field_or_null(r, "shared_reading")),
                (
                    "separation_residual",
                    field_or_null(r, "separation_residual"),
                ),
                (
                    "worst_case_position_error_lb_m",
                    field_or_null(r, "worst_case_position_error_lb_m"),
                ),
                ("explanation", field_or_null(r, "explanation")),
            ];
            let key = "cell_worst_case_position_error_lb_m";
            if let Some(value) = r.and_then(|r| r.get(key)) {
                fields.push((key, value.clone()));
            }
            blocked_cells.push(obj(fields));
        } else {
            blocked_cells.push(obj([
                ("id", cell.get("id").cloned().unwrap_or(Tree::Null)),
                (
                    "interval",
                    cell.get("interval").cloned().unwrap_or(Tree::Null),
                ),
                (
                    "failing_load_corner",
                    cell.get("failing_load_corner")
                        .cloned()
                        .unwrap_or(Tree::Null),
                ),
                (
                    "multipliers",
                    cell.get("multipliers").cloned().unwrap_or(Tree::Null),
                ),
                ("gap", cell.get("gap").cloned().unwrap_or(Tree::Null)),
                (
                    "explanation",
                    cell.get("explanation").cloned().unwrap_or(Tree::Null),
                ),
            ]));
        }
    }

    let body = obj([
        (
            "answer_id",
            stored.get("answer_id").cloned().unwrap_or(Tree::Null),
        ),
        ("template", text(template)),
        (
            "quantifiers",
            stored.get("quantifiers").cloned().unwrap_or(Tree::Null),
        ),
        (
            "quantifier_echo",
            stored.get("quantifier_echo").cloned().unwrap_or(Tree::Null),
        ),
        (
            "observation_summary",
            stored
                .get("observation_summary")
                .cloned()
                .unwrap_or(Tree::Null),
        ),
        (
            "exact_boundary_m",
            stored
                .get("exact_boundary_m")
                .cloned()
                .unwrap_or(Tree::Null),
        ),
        ("separable_cells", arr(separable_cells)),
        ("blocked_cells", arr(blocked_cells)),
    ]);
    estimated_envelope(
        "mission.separate",
        model,
        &body,
        started.elapsed().as_millis() as u64,
    )
}

#[cfg(test)]
mod synthesis_lock_tests {
    use super::*;
    use crate::dispatch::{
        CommonArgs, Dispatch, DispatchError, InProcess, InputSchema, Pipeline, Request,
    };
    use std::cell::Cell;
    use std::io::ErrorKind;
    use std::time::{SystemTime, UNIX_EPOCH};

    // Only stop the caller after a real nonblocking lock attempt reports contention.
    // Each dispatch runs synchronously on the calling test's thread.
    thread_local! {
        static CANCEL_ON_BUSY: Cell<Option<DispatchCx>> = const { Cell::new(None) };
    }

    pub(super) fn on_contention() {
        if let Some(cx) = CANCEL_ON_BUSY.take() {
            cx.cancel();
        }
    }

    fn fresh_parent() -> PathBuf {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "frob-mission-lock-{}-{}",
            std::process::id(),
            stamp.as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        dir
    }

    fn assert_busy(path: &Path) {
        assert_eq!(
            try_synthesis_lock(path).unwrap_err().kind(),
            ErrorKind::WouldBlock
        );
    }

    fn synthesis(store: &Path, ledger: &Path, table: HandlerTable) -> (InProcess, Request) {
        let verb = "mission.synthesize";
        let entry = crate::registry::lookup(verb).unwrap();
        let raw = crate::registry::lookup_input_schema(verb).unwrap();
        let refusals = crate::envelope::embedded_registry().unwrap();
        let schema = InputSchema::compile_for(entry, raw, refusals).unwrap();
        let schemas = [(verb.to_owned(), schema)].into();
        let pipeline = Pipeline::new(vec![*entry], schemas, refusals.clone());
        let app = InProcess::new(pipeline, table).with_store_path(ledger);
        let mission = ledger.with_extension("fmission");
        let doc = ExactMissionDoc::from_template(MissionTemplate::Stance, &[]).unwrap();
        fs::write(&mission, doc.to_canonical_bytes().unwrap().as_bytes()).unwrap();
        let args = obj([
            ("mission", text(mission.display())),
            ("out_dir", text(store.display())),
        ]);
        let request = Request::new(verb, args).with_common(CommonArgs {
            idempotency_key: Some("retry-after-stop".to_owned()),
            ..CommonArgs::default()
        });
        (app, request)
    }

    fn assert_stopped(app: &InProcess, request: &Request, cx: &DispatchCx) {
        let start = Instant::now();
        let err = app.submit(cx, request).unwrap_err();
        assert!(matches!(err, DispatchError::Cancelled(_)), "{err}");
        assert!(cx.is_cancelled());
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    fn cancel_on_contention(app: &InProcess, request: &Request) {
        let cancel = DispatchCx::new();
        CANCEL_ON_BUSY.set(Some(cancel.clone()));
        assert_stopped(app, request, &cancel);
        assert!(CANCEL_ON_BUSY.take().is_none());
    }

    fn assert_retry(app: &InProcess, request: &Request) {
        for replay in [false, true] {
            let (_, env) = app
                .submit(&DispatchCx::new(), request)
                .unwrap()
                .into_parts()
                .unwrap();
            assert_eq!(env.tree().get("ok"), Some(&Tree::Bool(true)));
            let result = env.tree().get("result").unwrap();
            assert_eq!(result.get("replayed_idempotent"), Some(&Tree::Bool(replay)));
            assert!(Path::new(result.get("answer_path").unwrap().as_str().unwrap()).is_file());
        }
    }

    #[test]
    fn damaged_receipt_is_neither_a_retry_nor_a_key_conflict() {
        let parent = fresh_parent();
        let store = parent.join("proofs");
        let ledger = parent.join("ledger.db");
        let (app, request) = synthesis(&store, &ledger, crate::handlers::handler_table());
        let submit = |req: &Request| {
            let (_, env) = app
                .submit(&DispatchCx::new(), req)
                .unwrap()
                .into_parts()
                .unwrap();
            env.tree().clone()
        };
        let first = submit(&request);
        let result = first.get("result").unwrap();
        assert_eq!(result.get("replayed_idempotent"), Some(&Tree::Bool(false)));
        let answer = result.get("answer_path").unwrap().as_str().unwrap();
        let original = fs::read(answer).unwrap();
        let mut keys = fs::read_dir(store.join("keys")).unwrap();
        let receipt = keys.next().unwrap().unwrap().path();
        assert!(keys.next().is_none());
        let raw = fs::read_to_string(&receipt).unwrap();
        let binding = Tree::parse(raw.as_bytes()).unwrap();
        let replace = |name: &str, value: &str| {
            let mut fields = binding.as_object().unwrap().to_vec();
            fields.retain(|(k, _)| k != name);
            fields.push((name.to_owned(), text(value)));
            Tree::Obj(fields).to_canonical().unwrap()
        };
        let mut changed = request.clone();
        let Tree::Obj(args) = &mut changed.args else {
            panic!("expected mission arguments");
        };
        args.push(("budget_steps".to_owned(), num(0)));
        for damage in [
            replace("extra", "field"),
            replace("request_digest", ""),
            replace("request_digest", &"g".repeat(64)),
            replace("request_digest", &hash_blob(b"unrelated").to_hex()),
            replace("answer_path", "foreign/answer.json"),
            replace("answer_digest", "truncated"),
        ] {
            let damage = damage.as_str();
            fs::write(&receipt, damage).unwrap();
            for req in [&request, &changed] {
                let refused = submit(req);
                assert_eq!(
                    refused.get("refusal").and_then(|r| r.get("code")),
                    Some(&text("FROB-REF-819")),
                    "{damage}: {refused:?}"
                );
                assert_eq!(fs::read_to_string(&receipt).unwrap(), damage);
                assert_eq!(fs::read(answer).unwrap(), original);
            }
        }
        fs::write(&receipt, &raw).unwrap();
        let conflict = submit(&changed);
        let refusal = conflict.get("refusal").unwrap();
        assert_eq!(refusal.get("code"), Some(&text("FROB-REF-803")));
        assert_eq!(refusal.get("required"), binding.get("request_digest"));
        assert_ne!(refusal.get("observed"), refusal.get("required"));
        let retry = submit(&request);
        assert_eq!(retry.get("idempotent_replay"), Some(&Tree::Bool(true)));
        assert_eq!(fs::read_to_string(receipt).unwrap(), raw);
        assert_eq!(fs::read(answer).unwrap(), original);
        #[cfg(feature = "meter")]
        {
            let meter = crate::envelope_meter::Meter::at(&ledger);
            assert_eq!(meter.total("adhoc").unwrap().rows, 1);
        }
    }

    #[test]
    fn stopped_store_and_ancestor_waits_neither_admit_nor_publish() {
        for existing in [true, false] {
            let parent = fresh_parent();
            let store = parent.join("nested/proofs");
            let ledger = parent.join("ledger.db");
            let (app, request) = synthesis(&store, &ledger, crate::handlers::handler_table());
            if existing {
                fs::create_dir_all(&store).unwrap();
            }
            let rival = fs::File::open(if existing { &store } else { &parent }).unwrap();
            rival.try_lock().unwrap();
            cancel_on_contention(&app, &request);
            let deadline = DispatchCx::with_deadline(Instant::now() + Duration::from_millis(50));
            assert_stopped(&app, &request, &deadline);
            assert!(!ledger.try_exists().unwrap());
            if existing {
                assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
            } else {
                assert!(!parent.join("nested").try_exists().unwrap());
            }
            drop(rival);
            assert_retry(&app, &request);
            #[cfg(feature = "meter")]
            {
                let meter = crate::envelope_meter::Meter::at(&ledger);
                assert_eq!(meter.total("adhoc").unwrap().rows, 1);
            }
        }
    }

    // Interpose only between the real reservation and execution. A peer holding the
    // newly created child must not be able to keep the parent locked after cancellation.
    fn contend_at_handoff(
        cx: &DispatchCx,
        req: &ResolvedRequest,
        ctx: &HandlerContext<'_>,
    ) -> Result<Preflight, HandlerFault> {
        let prepared = prepare_mission_synthesize(cx, req, ctx)?;
        if let Preflight::Prepared(work) = prepared {
            return Ok(Preflight::Prepared(Box::new(move |cx, req, ctx, sink| {
                let store = Path::new(req.args.get("out_dir").unwrap().as_str().unwrap());
                if !store.exists() {
                    fs::create_dir_all(store).unwrap();
                    let rival = fs::File::open(store).unwrap();
                    rival.try_lock().unwrap();
                    return work(cx, req, ctx, sink);
                }
                work(cx, req, ctx, sink)
            })));
        }
        Ok(prepared)
    }

    #[test]
    fn cancelled_child_wait_releases_ancestor_and_allows_same_key_retry() {
        let parent = fresh_parent();
        let store = parent.join("nested/proofs");
        let ledger = parent.join("ledger.db");
        let mut table = HandlerTable::new();
        table.register(
            "mission.synthesize",
            Arc::new(CheckedWithCx(contend_at_handoff)),
        );
        let (app, request) = synthesis(&store, &ledger, table);
        cancel_on_contention(&app, &request);
        assert_eq!(fs::read_dir(&store).unwrap().count(), 0);
        fs::File::open(&parent).unwrap().try_lock().unwrap();
        assert!(try_synthesis_lock(&store).is_ok());
        #[cfg(feature = "meter")]
        let meter = crate::envelope_meter::Meter::at(&ledger);
        #[cfg(feature = "meter")]
        assert_eq!(meter.total("adhoc").unwrap().rows, 1);
        assert_retry(&app, &request);
        #[cfg(feature = "meter")]
        assert_eq!(meter.total("adhoc").unwrap().rows, 2);
    }

    #[cfg(feature = "meter")]
    #[test]
    fn cancelled_admission_settles_its_own_permit_as_cancelled() {
        use crate::envelope_meter::{Meter, local};

        let parent = fresh_parent();
        let ledger = parent.join("ledger.db");
        let (app, request) = synthesis(
            &parent.join("proofs"),
            &ledger,
            crate::handlers::handler_table(),
        );
        let resolved = app.pipeline().prepare(&request).unwrap().unwrap();
        let run = local::start(&resolved, None, None, None, Some(&ledger)).unwrap();
        let id = run.admission.permit().id.clone();
        run.finish_cancelled().unwrap();
        let meter = Meter::at(&ledger);
        let row = meter.row(&id).unwrap().unwrap();
        assert_eq!(row.get("outcome"), Some(&text("cancelled")));
        assert_eq!(meter.total("adhoc").unwrap().rows, 1);
    }

    #[test]
    fn handover_excludes_aliases_but_releases_sibling_stores_before_solving() {
        let parent = fresh_parent();
        let store = parent.join("nested/proofs");
        let sibling = parent.join("independent");
        let reservation = try_synthesis_lock(&store).unwrap();
        assert_busy(&sibling);
        // A contender can observe any prefix while create_dir_all runs.
        fs::create_dir(store.parent().unwrap()).unwrap();
        assert_busy(&store);
        fs::create_dir(&store).unwrap();
        assert_busy(&store);
        #[cfg(unix)]
        let alias = {
            let link = parent.join("alias");
            std::os::unix::fs::symlink(&store, &link).unwrap();
            assert_busy(&link);
            link
        };
        let writer = reservation.enter(&store, &DispatchCx::new()).unwrap();
        assert_busy(&store);
        #[cfg(unix)]
        assert_busy(&alias);
        let second = try_synthesis_lock(&sibling)
            .unwrap()
            .enter(&sibling, &DispatchCx::new())
            .unwrap();
        assert_busy(&store);
        assert_busy(&sibling);
        drop(writer);
        assert!(matches!(
            try_synthesis_lock(&store).unwrap(),
            SynthesisLock::Store(_)
        ));
        assert_busy(&sibling);
        drop(second);
        assert!(try_synthesis_lock(&sibling).is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn missing_prefix_cannot_hide_a_store_during_preflight() {
        let parent = fresh_parent();
        let store = parent.join("proofs");
        fs::create_dir(&store).unwrap();
        let _writer = try_synthesis_lock(&store).unwrap();
        assert_busy(&parent.join("proofs/../proofs"));
        let alias = parent.join("missing/../proofs");
        assert_eq!(
            try_synthesis_lock(&alias).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert!(!parent.join("missing").try_exists().unwrap());
    }

    #[test]
    fn cancelled_or_busy_synthesis_does_not_create_the_store() {
        let store = fresh_parent().join("pending");
        let reservation = try_synthesis_lock(&store).unwrap();
        let cx = DispatchCx::new();
        let busy = wait_for_writer(&store, &cx, Duration::ZERO, || try_synthesis_lock(&store));
        let HandlerFault::Unmapped(reason) = busy.unwrap_err() else {
            panic!("wrong writer failure");
        };
        assert!(reason.contains(store.to_str().unwrap()));
        assert!(reason.contains("still busy") && reason.contains("same key"));
        cx.cancel();
        assert!(reservation.enter(&store, &cx).is_err());
        assert!(!store.try_exists().unwrap());
        assert!(try_synthesis_lock(&store).is_ok());
    }
}

#[cfg(test)]
mod docking_separate_tests {
    use super::{docking_bound_scope, docking_representative_scope, obj, text};
    use crate::envelope::Tree;

    #[test]
    fn docking_scope_helpers_fail_closed_on_malformed_intervals_and_gains() {
        let equiv_point = obj([(
            "interval",
            obj([
                ("lo", text("2/4")),
                ("hi", text("1/2")),
                ("lo_closed", Tree::Bool(true)),
                ("hi_closed", Tree::Bool(true)),
            ]),
        )]);
        assert_eq!(docking_representative_scope(&equiv_point), text("point"));

        for malformed in [
            Tree::Obj(Vec::new()),
            obj([(
                "interval",
                obj([
                    ("lo", text("1/2")),
                    ("hi", text("1/2")),
                    ("lo_closed", Tree::Bool(true)),
                    ("hi_closed", Tree::Bool(false)),
                ]),
            )]),
            obj([(
                "interval",
                obj([
                    ("lo", text("2/3")),
                    ("hi", text("1/2")),
                    ("lo_closed", Tree::Bool(true)),
                    ("hi_closed", Tree::Bool(true)),
                ]),
            )]),
            obj([(
                "interval",
                obj([
                    ("lo", text("nan")),
                    ("hi", text("1/2")),
                    ("lo_closed", Tree::Bool(true)),
                    ("hi_closed", Tree::Bool(true)),
                ]),
            )]),
        ] {
            assert_eq!(docking_representative_scope(&malformed), Tree::Null);
        }

        assert_eq!(
            docking_bound_scope(Some(&obj([
                ("gain_a", text("2/4")),
                ("gain_b", text("1/2")),
            ]))),
            text("selected-point-single-world-rest-terminal")
        );
        assert_eq!(
            docking_bound_scope(Some(&obj(
                [("gain_a", text("3/4")), ("gain_b", text("1")),]
            ))),
            text("selected-point-pair-rest-terminal-infimum")
        );
        assert_eq!(docking_bound_scope(None), Tree::Null);
        assert_eq!(
            docking_bound_scope(Some(&obj([
                ("gain_a", text("not-a-ratio")),
                ("gain_b", text("1")),
            ]))),
            Tree::Null
        );
    }
}
