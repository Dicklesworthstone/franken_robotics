//! `frob sim run` on the referee (BD-024, RC2-01) and the CPU batch tier (RC2-03).

// The handler returns frob-core's public `Refusal` envelope (248 bytes) unboxed, as frob-core does.
#![allow(clippy::result_large_err)]

use std::sync::Arc;

use frob_core::refusal::{Repair, RetryPolicy};

use crate::dispatch::{
    HandlerContext, HandlerTable, Preflight, ResolvedRequest,
    in_process::{CheckedHandler, EstimatingHandler},
};
use crate::envelope::{HandlerFault, RefusalFields};
use crate::operator::argument_fields;

pub(super) fn register(table: &mut HandlerTable) {
    let mission = |req: &ResolvedRequest| req.args.get("mission").is_some();
    let handler = EstimatingHandler(CheckedHandler(prepare), mission);
    table.register("sim.run", Arc::new(handler));
}

#[cfg(feature = "referee")]
pub(super) fn covers_fixture_horizon(seconds: &str) -> bool {
    referee::whole_steps(seconds).is_some_and(|n| n >= 480)
}

fn refused(code: &str, fields: RefusalFields) -> HandlerFault {
    HandlerFault::Refused {
        code: code.into(),
        fields,
    }
}

fn unavailable(parameter: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(parameter, "not implemented in this build");
    fields.observed = observed.into();
    fields.required = required.into();
    fields.retry = RetryPolicy::Never;
    fields.repairs = vec![Repair::new("Use frob sim run g1 --tier referee --worlds 1")];
    refused("FROB-REF-724", fields)
}

const DESIGNS: &str =
    "g1, quadruped-12, or a relative path to a .fbot, MJCF (.xml or .mjcf), or .urdf file";

pub(super) fn is_robot_file(design: &str) -> bool {
    [".xml", ".mjcf", ".urdf", ".fbot"]
        .iter()
        .any(|suffix| design.ends_with(suffix))
}

/// On the referee, `--contact-profile` sets the contact of a robot scene: a robot file,
/// quadruped-12, or g1 with `--scene` or `--hold` (RC2-12). g1 alone solves no contact, and a
/// controller fixture brings its own world, which the profiles do not apply to. Either would ignore
/// the profile, so it is refused instead.
fn contact_profile_applies(req: &ResolvedRequest) -> Result<(), HandlerFault> {
    let string = |name| req.args.get(name).and_then(crate::envelope::Tree::as_str);
    let Some(name) = string("contact_profile") else {
        return Ok(());
    };
    let auto = string("controller") == Some("auto");
    let fixture = (string("controller").is_some() && !auto) || string("task").is_some();
    let g1_alone = string("design") == Some("g1")
        && !auto
        && string("scene").is_none()
        && string("hold").is_none();
    if !(fixture || g1_alone) {
        return Ok(());
    }
    let mut fields = argument_fields(
        "contact_profile",
        "only a robot scene runs under a contact profile; this run would ignore it",
    );
    fields.observed = name.into();
    fields.required =
        "a robot scene: a robot file, quadruped-12, or g1 with --scene or --hold".into();
    Err(refused("FROB-REF-802", fields))
}

fn prepare(req: &ResolvedRequest, ctx: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    let string = |name| req.args.get(name).and_then(crate::envelope::Tree::as_str);
    // A mission says where the robot runs and what it has to do there, and its runs are evaluation cells (RC2-22).
    #[cfg(feature = "referee")]
    if string("mission").is_some() {
        let tier = string("tier").unwrap_or_default();
        if !matches!(tier, "referee" | "batch-cpu") {
            return Err(unavailable("tier", tier, "referee or batch-cpu"));
        }
        return super::cells::study::prepare(req, ctx);
    }
    #[cfg(not(feature = "referee"))]
    if string("mission").is_some() {
        return Err(refused(
            "FROB-REF-790",
            RefusalFields::of(&referee_group_absent()),
        ));
    }
    // Every batch member uses the contact solver, including g1 without a pose.
    // Its optional task specifies draws, not a controller fixture.
    if string("tier") == Some("batch-cpu") {
        #[cfg(feature = "referee")]
        {
            frob_fsim::require(&[frob_fsim::Group::Referee])
                .map_err(|r| refused("FROB-REF-790", RefusalFields::of(&r)))?;
            return batch::prepare(req, ctx);
        }
        #[cfg(not(feature = "referee"))]
        return Err(refused(
            "FROB-REF-790",
            RefusalFields::of(&referee_group_absent()),
        ));
    }
    contact_profile_applies(req)?;
    // `auto` drives a robot scene (RC2-14). Every other controller is a fixture with its own world.
    let auto = string("controller") == Some("auto") && string("task").is_none();
    if (string("controller").is_some() && !auto) || string("task").is_some() {
        #[cfg(feature = "referee")]
        return super::control::prepare(req, ctx);
        #[cfg(not(feature = "referee"))]
        {
            let _ = ctx;
            return Err(refused(
                "FROB-REF-790",
                RefusalFields::of(&referee_group_absent()),
            ));
        }
    }
    let tier = string("tier").unwrap_or_default();
    if tier != "referee" {
        return Err(unavailable("tier", tier, "referee or batch-cpu"));
    }
    let design = string("design").unwrap_or_default();
    if !matches!(design, "g1" | "quadruped-12") && !is_robot_file(design) {
        return Err(unavailable("design", design, DESIGNS));
    }
    if let Some(worlds) = req
        .args
        .get("worlds")
        .and_then(crate::envelope::Tree::as_int53)
        && worlds != 1
    {
        return Err(unavailable("worlds", &worlds.to_string(), "1"));
    }
    if req.common.estimate_only {
        return Err(unavailable("estimate_only", "true", "false"));
    }
    #[cfg(feature = "referee")]
    frob_fsim::require(&[frob_fsim::Group::Referee])
        .map_err(|r| refused("FROB-REF-790", RefusalFields::of(&r)))?;
    #[cfg(feature = "referee")]
    return if design == "g1" && !auto && string("scene").is_none() && string("hold").is_none() {
        referee::prepare(req, ctx)
    } else {
        scene::prepare_run(req, ctx)
    };
    #[cfg(not(feature = "referee"))]
    {
        let _ = ctx;
        Err(refused(
            "FROB-REF-790",
            RefusalFields::of(&referee_group_absent()),
        ))
    }
}

/// `FROB-REF-790` for a build without the `referee` feature (UBR-03).
///
/// Such a build links neither `frob-fsim` nor `frob-chronicle`, so no airlock group is compiled
/// into the verb layer: the fields are the ones `frob_fsim::group_absent_refusal(Group::Referee)`
/// writes, with `observed = "none"`.
#[cfg(not(feature = "referee"))]
fn referee_group_absent() -> frob_core::refusal::Refusal {
    frob_core::refusal::Refusal::new(
        frob_core::refusal::RefusalCode::FrobRef790,
        "airlock feature group `referee` is not compiled into this binary",
        "foundation/referee/compiled",
        "none",
        "referee",
        "airlock-group",
        RetryPolicy::AfterChange,
        Vec::new(),
    )
}

#[cfg(all(test, not(feature = "referee")))]
mod without_referee_tests {
    use frob_core::refusal::{RefusalCode, RetryPolicy};

    #[test]
    fn sim_run_without_referee_feature_returns_790() {
        let r = super::referee_group_absent();
        assert_eq!(r.code, RefusalCode::FrobRef790);
        assert_eq!(r.pointer, "foundation/referee/compiled");
        assert_eq!(r.observed, "none");
        assert_eq!(r.required, "referee");
        assert_eq!(r.unit, "airlock-group");
        assert_eq!(r.retry, RetryPolicy::AfterChange);
    }
}

/// Durable stack-identity binding and replay/comparison enforcement for `sim.run`
/// (`N33a-06`, `N33-REF`, `BD-024`, `frob-g1-stack-replay-0bv4t`).
#[cfg(any(feature = "referee", test))]
pub(super) mod stack_guard {
    use frob_core::evidence::{
        ClaimKind, ClaimProduct, DetClass, FastTier, FlagSet, InputRef, RealityScope, Scope,
        TierMeet,
    };
    use frob_core::id::{Blake3, CanonicalBytes};
    use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
    use frob_core::stack::{StackIdentity, StackLockDigest, StackReceiptHash, require_same_stack};

    use super::{HandlerFault, RefusalFields, argument_fields, refused};
    use crate::dispatch::ResolvedRequest;
    use crate::envelope::{Cost, Envelope, EvidenceBlock, JsonBody, Tree};

    #[derive(Debug)]
    pub(super) enum EpisodeComparison {
        Reproduced,
        Mismatch(Tree),
    }

    pub(in crate::handlers) fn unmapped(error: impl ToString) -> HandlerFault {
        HandlerFault::Unmapped(error.to_string())
    }

    pub(in crate::handlers) fn object<const N: usize>(members: [(&str, Tree); N]) -> Tree {
        Tree::Obj(members.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    pub(in crate::handlers) fn text(s: impl ToString) -> Tree {
        Tree::Str(s.to_string())
    }

    pub(in crate::handlers) fn num(n: impl ToString) -> Tree {
        Tree::Num(n.to_string())
    }

    pub(in crate::handlers) fn stack_identity_tree(stack: &StackIdentity) -> Tree {
        object([
            ("dev", Tree::Bool(stack.dev)),
            ("lock", text(stack.lock)),
            ("receipt", text(stack.receipt)),
        ])
    }

    fn stack_repairs() -> Vec<Repair> {
        vec![
            Repair::with_detail(
                "result.revalidate",
                "Revalidate the older evidence under the current stack",
            ),
            Repair::with_detail("rerun", "Re-run the computation under the current stack"),
            Repair::with_detail(
                "present-separately",
                "Present the two as separate results, each labelled with its stack",
            ),
        ]
    }

    pub(in crate::handlers) fn conflict_803(
        message: &str,
        observed: impl Into<String>,
        required: impl Into<String>,
    ) -> HandlerFault {
        let mut fields = argument_fields("idempotency_key", message);
        fields.observed = observed.into();
        fields.required = required.into();
        fields.retry = RetryPolicy::AfterChange;
        fields.repairs = vec![
            Repair::new("Use a new idempotency key for the new request"),
            Repair::new("Resend the original content returned by job.find"),
        ];
        refused("FROB-REF-803", fields)
    }

    fn legacy_stack_refusal(
        current: &StackIdentity,
        what: &str,
        missing: &str,
        raw_receipt: Option<&str>,
    ) -> HandlerFault {
        let observed = raw_receipt
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
            .map_or_else(
                || "legacy:missing-stack-identity".to_owned(),
                |s| format!("legacy:{s}"),
            );
        let refusal = Refusal::new(
            RefusalCode::FrobRef890,
            format!(
                "cannot treat `{what}` as same-stack evidence: stored record lacks a complete canonical stack identity ({missing})"
            ),
            "/evidence/stack_receipt",
            observed,
            current.receipt.to_string(),
            "stack-receipt",
            RetryPolicy::AfterChange,
            stack_repairs(),
        )
        .with_detail(format!(
            "what={what}; origin=legacy-incomplete; missing={missing}; required_dev={}; required_lock={}",
            current.dev, current.lock
        ));
        refused("FROB-REF-890", RefusalFields::of(&refusal))
    }

    /// Parse the canonical durable [`StackIdentity`] from a stored ledger JSON record.
    ///
    /// Never infers that an absent, partial, or legacy stack block is a clean build;
    /// every missing or malformed field fails closed with `FROB-REF-890`.
    pub(in crate::handlers) fn parse_stored_stack(
        record: &Tree,
        current: &StackIdentity,
        what: &str,
    ) -> Result<StackIdentity, HandlerFault> {
        let legacy_receipt = record.get("stack_receipt").and_then(Tree::as_str);
        let Some(stack_val) = record.get("stack") else {
            return Err(legacy_stack_refusal(
                current,
                what,
                "missing-stack",
                legacy_receipt,
            ));
        };
        let Some(obj) = stack_val.as_object() else {
            return Err(legacy_stack_refusal(
                current,
                what,
                "stack-not-object",
                legacy_receipt,
            ));
        };
        let raw_receipt = stack_val
            .get("receipt")
            .and_then(Tree::as_str)
            .or(legacy_receipt);
        if obj.len() != 3 {
            return Err(legacy_stack_refusal(
                current,
                what,
                "stack-field-count",
                raw_receipt,
            ));
        }
        let Some(dev) = stack_val.get("dev").and_then(Tree::as_bool) else {
            return Err(legacy_stack_refusal(
                current,
                what,
                "invalid-or-missing-dev",
                raw_receipt,
            ));
        };
        let Some(receipt_str) = stack_val.get("receipt").and_then(Tree::as_str) else {
            return Err(legacy_stack_refusal(
                current,
                what,
                "missing-receipt",
                legacy_receipt,
            ));
        };
        let receipt = StackReceiptHash::parse(receipt_str).map_err(|_| {
            legacy_stack_refusal(current, what, "malformed-receipt", Some(receipt_str))
        })?;
        let Some(lock_str) = stack_val.get("lock").and_then(Tree::as_str) else {
            return Err(legacy_stack_refusal(
                current,
                what,
                "missing-lock",
                Some(receipt_str),
            ));
        };
        let lock = StackLockDigest::parse(lock_str).map_err(|_| {
            legacy_stack_refusal(current, what, "malformed-lock", Some(receipt_str))
        })?;
        if let Some(alt_receipt) = legacy_receipt
            && alt_receipt != receipt.to_string()
            && alt_receipt != receipt.to_hex()
        {
            return Err(legacy_stack_refusal(
                current,
                what,
                "inconsistent-stack-receipt",
                Some(alt_receipt),
            ));
        }
        Ok(StackIdentity::new(receipt, lock, dev))
    }

    /// Enforce `N33a-06` `require_same_stack` and exact lock-digest agreement before any
    /// comparison, substitution, or cached replay.
    pub(in crate::handlers) fn enforce_same_stack(
        stored: &StackIdentity,
        current: &StackIdentity,
        what: &str,
    ) -> Result<(), HandlerFault> {
        if let Err(refusal) = require_same_stack(stored, current, what) {
            return Err(refused("FROB-REF-890", RefusalFields::of(&refusal)));
        }
        if stored.lock != current.lock {
            let refusal = Refusal::new(
                RefusalCode::FrobRef890,
                format!("cannot treat `{what}` as same-stack evidence: stack lock digests differ"),
                "/evidence/stack_receipt",
                stored.receipt.to_string(),
                current.receipt.to_string(),
                "stack-receipt",
                RetryPolicy::AfterChange,
                stack_repairs(),
            )
            .with_detail(format!(
                "what={what}; observed_dev={}; required_dev={}; observed_lock={}; required_lock={}",
                stored.dev, current.dev, stored.lock, current.lock
            ));
            return Err(refused("FROB-REF-890", RefusalFields::of(&refusal)));
        }
        Ok(())
    }

    pub(super) fn first_mismatch(stored: &[Tree], actual: &[Tree]) -> Option<Tree> {
        (0..stored.len().max(actual.len())).find_map(|index| {
            let digest = |chunks: &[Tree]| {
                chunks
                    .get(index)
                    .and_then(|c| c.get("state_digest"))
                    .cloned()
                    .unwrap_or(Tree::Null)
            };
            let expected = digest(stored);
            let observed = digest(actual);
            (expected != observed).then(|| {
                object([
                    ("code", text("digest-mismatch")),
                    ("chunk", num(index)),
                    ("expected_digest", expected),
                    ("observed_digest", observed),
                ])
            })
        })
    }

    pub(super) fn build_answer(
        result: &Tree,
        seed: u64,
        model_id: &str,
        run_digest: Blake3,
        stack: StackIdentity,
    ) -> Result<Envelope, HandlerFault> {
        // N34-07 reserves Tested for the sanctioned evidence issuers.
        let claims = ClaimProduct::estimated(
            ClaimKind::KnownAnswer,
            InputRef::new(run_digest, "/result"),
            Scope::default(),
            if result.get("batch").is_some() {
                TierMeet::fast(FastTier::BatchCpu)
            } else {
                TierMeet::Referee
            },
            DetClass::D2PerBackend,
            RealityScope::NoClaim,
            FlagSet::new(),
        );
        let evidence = EvidenceBlock::from_claim_product(&claims, model_id)
            .map_err(unmapped)?
            .with_seed(seed);
        let build = if result
            .get("findings")
            .and_then(Tree::as_array)
            .is_some_and(|r| !r.is_empty())
        {
            Envelope::completed_with_findings
        } else {
            Envelope::completed
        };
        let env = build(
            "sim.run",
            JsonBody::from_term(result).map_err(unmapped)?,
            evidence,
            Cost::ZERO,
        )
        .map_err(unmapped)?;
        #[cfg(test)]
        let env = env.restamped(stack);
        #[cfg(not(test))]
        debug_assert_eq!(stack, frob_core::stack::BUILT_UNDER);
        Ok(env)
    }

    pub(super) fn encode_meta_receipt(
        req_digest: Blake3,
        stack: StackIdentity,
        model_id: &str,
        seed: u64,
        run_id: &str,
        result: Tree,
    ) -> Result<CanonicalBytes, HandlerFault> {
        object([
            ("model_id", text(model_id)),
            ("request_digest", text(req_digest)),
            ("result", result),
            ("run_id", text(run_id)),
            ("seed", text(seed)),
            ("stack", stack_identity_tree(&stack)),
        ])
        .to_canonical()
        .map_err(unmapped)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn encode_episode_row(
        run_id: &str,
        model_id: &str,
        stack: StackIdentity,
        completed_steps: i64,
        seed: u64,
        sim_seconds: Tree,
        chunks: Tree,
        final_digest: &str,
        t0: Tree,
    ) -> Result<CanonicalBytes, HandlerFault> {
        object([
            ("run_id", text(run_id)),
            ("model_id", text(model_id)),
            ("stack", stack_identity_tree(&stack)),
            ("world", num(0)),
            ("episode", num(0)),
            ("steps", num(completed_steps)),
            ("seed", text(seed)),
            ("sim_seconds", sim_seconds),
            ("chunks", chunks),
            ("final_state_digest", text(final_digest)),
            ("outcome", text("completed")),
            ("t0", t0),
        ])
        .to_canonical()
        .map_err(unmapped)
    }

    /// Validate a stored idempotency receipt before returning it as an idempotent replay.
    ///
    /// 1. Changed request digest under the same key -> `FROB-REF-803` (exit 7).
    /// 2. Missing/incomplete legacy stack or failed `require_same_stack` -> `FROB-REF-890` (exit 3).
    /// 3. Changed resolved catalog/run identity under the same clean stack -> `FROB-REF-803` (exit 7).
    /// 4. Valid same-stack clean replay -> original receipt and original provenance with
    ///    `idempotent_replay: true`.
    pub(super) fn verify_and_build_replay(
        stored: &[u8],
        req: &ResolvedRequest,
        current_stack: StackIdentity,
        current_model_id: &str,
        current_seed: u64,
        current_run_digest: Blake3,
    ) -> Result<Envelope, HandlerFault> {
        let receipt = Tree::parse(stored).map_err(|e| unmapped(e.message))?;
        let expected = receipt
            .get("request_digest")
            .and_then(Tree::as_str)
            .ok_or_else(|| unmapped("stored request digest is missing"))?;
        if expected != req.digest.to_hex() {
            return Err(conflict_803(
                "key already binds a different request",
                req.digest.to_hex(),
                expected,
            ));
        }

        let stored_stack =
            parse_stored_stack(&receipt, &current_stack, "sim.run idempotent replay")?;
        enforce_same_stack(&stored_stack, &current_stack, "sim.run idempotent replay")?;

        let result = receipt
            .get("result")
            .ok_or_else(|| unmapped("stored result is missing"))?;
        #[cfg(feature = "referee")]
        super::batch::verify_replay(&req.args, result)?;
        let original_run = result
            .get("run")
            .and_then(Tree::as_str)
            .ok_or_else(|| unmapped("stored run ID is missing"))?;
        if let Some(stored_run_id) = receipt.get("run_id").and_then(Tree::as_str)
            && stored_run_id != original_run
        {
            return Err(unmapped(
                "stored receipt run_id disagrees with stored result.run",
            ));
        }
        let stored_model_id = receipt.get("model_id").and_then(Tree::as_str);
        if let Some(model_id) = stored_model_id
            && model_id != current_model_id
        {
            return Err(conflict_803(
                "key already binds a different catalog model identity",
                current_model_id,
                model_id,
            ));
        }
        let expected_run = format!("r:{current_run_digest}");
        if original_run != expected_run {
            return Err(conflict_803(
                "key already binds a different resolved run identity",
                expected_run,
                original_run,
            ));
        }
        let provenance_seed = match receipt.get("seed").and_then(Tree::as_str) {
            Some(raw) => {
                let parsed = raw
                    .parse::<u64>()
                    .map_err(|_| unmapped("stored receipt seed is malformed"))?;
                if parsed != current_seed {
                    return Err(conflict_803(
                        "key already binds a different seed",
                        current_seed.to_string(),
                        raw,
                    ));
                }
                parsed
            }
            None => current_seed,
        };
        let original_run_digest = original_run
            .strip_prefix("r:")
            .and_then(|hex| Blake3::from_hex(hex).ok())
            .ok_or_else(|| unmapped("stored run ID is malformed"))?;
        let provenance_model_id = stored_model_id.unwrap_or(current_model_id);
        for flag in [
            "execution_authorized",
            "hardware_safety_signoff",
            "sim_to_real_certified",
        ] {
            if result.get(flag).and_then(Tree::as_bool) != Some(false) {
                return Err(unmapped(format!(
                    "stored result violates constant-false authorization flag `{flag}`"
                )));
            }
        }
        Ok(build_answer(
            result,
            provenance_seed,
            provenance_model_id,
            original_run_digest,
            stored_stack,
        )?
        .replayed())
    }

    /// Validate a stored episode row before comparing its chunk digests against a fresh run.
    pub(super) fn verify_episode_for_comparison(
        stored: &[u8],
        expected_run_id: &str,
        expected_model_id: &str,
        current_stack: StackIdentity,
        actual_chunks: &[Tree],
    ) -> Result<EpisodeComparison, HandlerFault> {
        let episode = Tree::parse(stored).map_err(|e| unmapped(e.message))?;
        let stored_stack =
            parse_stored_stack(&episode, &current_stack, "sim.run episode comparison")?;
        enforce_same_stack(&stored_stack, &current_stack, "sim.run episode comparison")?;

        if episode.get("run_id").and_then(Tree::as_str) != Some(expected_run_id) {
            return Err(unmapped("stored episode run_id disagrees with lookup key"));
        }
        if let Some(stored_model_id) = episode.get("model_id").and_then(Tree::as_str)
            && stored_model_id != expected_model_id
        {
            return Err(unmapped(
                "stored episode model_id disagrees with resolved catalog",
            ));
        }
        let stored_chunks = episode
            .get("chunks")
            .and_then(Tree::as_array)
            .ok_or_else(|| unmapped("stored episode has no chunks"))?;
        Ok(match first_mismatch(stored_chunks, actual_chunks) {
            Some(finding) => EpisodeComparison::Mismatch(finding),
            None => EpisodeComparison::Reproduced,
        })
    }
}

#[cfg(feature = "referee")]
#[path = "sim_run/batch.rs"]
pub(super) mod batch;
#[cfg(feature = "referee")]
#[path = "sim_run/scene.rs"]
pub(super) mod scene;
#[cfg(feature = "referee")]
pub(super) use scene::replay_for_export;

#[cfg(feature = "referee")]
pub(super) mod referee {
    use frob_chronicle::m0::{
        self, CHUNK_STEPS, DEFAULT_STEPS, Manifest, TICKS_PER_SECOND, TableId,
    };
    use frob_core::canon::{CanonError, CanonicalBytes};
    use frob_core::graph_id::TraceId;
    use frob_core::id::{Blake3, hash_blob};
    use frob_core::json::INT53_MAX;
    use frob_core::registry::toml::{self, Table};
    use frob_core::stack::{BUILT_UNDER, StackIdentity};
    use frob_fsim::referee::{
        CatalogRobot, CoordEntry, InProcRefereeDynamics, ModelFacts, Rational, RefereeDynamics,
        RefereeModel, STANDARD_GRAVITY_M_S2, digest, new_referee_dynamics,
    };

    use super::stack_guard::{
        EpisodeComparison, build_answer, encode_episode_row, encode_meta_receipt,
        enforce_same_stack, num, object, parse_stored_stack, text, unmapped,
        verify_and_build_replay, verify_episode_for_comparison,
    };
    use super::{HandlerFault, argument_fields, refused};
    use crate::dispatch::{DispatchCx, HandlerContext, Preflight, ResolvedRequest};
    use crate::envelope::{Envelope, Tree};

    const LOCK: &[u8] = include_bytes!("../../../../franken-stack.lock");
    const ORACLE: &[u8] =
        include_bytes!("../../../../tests/fixtures/oracle/fsim/g1_fd_digest.toml");

    pub(in crate::handlers) fn bad_input(
        field: &str,
        value: &str,
        requirement: &str,
    ) -> HandlerFault {
        let mut fields = argument_fields(field, requirement);
        fields.observed = value.into();
        fields.required = requirement.into();
        refused("FROB-REF-802", fields)
    }

    fn is_ascii_digits(s: &str) -> bool {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    }

    pub(super) fn whole_steps(seconds: &str) -> Option<i64> {
        steps_of(seconds, (1, TICKS_PER_SECOND as u128))
    }

    /// Number of steps of length `step` (a fraction of a second) in `seconds`, if it is whole.
    pub(in crate::handlers) fn steps_of(seconds: &str, step: (u128, u128)) -> Option<i64> {
        let (n, d) = exact_fraction(seconds)?;
        let (p, q) = reduced(step.0, step.1)?;
        // n/d divided by p/q; reducing crosswise first keeps the products small.
        let (n, p) = reduced(n, p)?;
        let (q, d) = reduced(q, d)?;
        let steps = n.checked_mul(q).filter(|_| d == 1 && p == 1)?;
        (steps <= INT53_MAX as u128).then_some(steps as i64)
    }

    /// A positive decimal or fraction in lowest terms.
    pub(super) fn exact_fraction(number: &str) -> Option<(u128, u128)> {
        let (numerator, denominator): (u128, u128) = if let Some((n, d)) = number.split_once('/') {
            if !is_ascii_digits(n) || !is_ascii_digits(d) {
                return None;
            }
            (n.parse().ok()?, d.parse().ok()?)
        } else if let Some((n, raw_decimal)) = number.split_once('.') {
            if !is_ascii_digits(n) || !is_ascii_digits(raw_decimal) {
                return None;
            }
            let decimal = raw_decimal.trim_end_matches('0');
            let denominator = 10_u128.checked_pow(decimal.len().try_into().ok()?)?;
            (
                n.parse::<u128>()
                    .ok()?
                    .checked_mul(denominator)?
                    .checked_add(if decimal.is_empty() {
                        0
                    } else {
                        decimal.parse().ok()?
                    })?,
                denominator,
            )
        } else {
            if !is_ascii_digits(number) {
                return None;
            }
            (number.parse().ok()?, 1)
        };
        reduced(numerator, denominator)
    }

    /// Both divided by their greatest common divisor. `None` if either is 0.
    pub(super) fn reduced(a: u128, b: u128) -> Option<(u128, u128)> {
        let g = gcd(a, b);
        (a != 0 && b != 0).then(|| (a / g, b / g))
    }

    fn gcd(mut a: u128, mut b: u128) -> u128 {
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    }

    pub(in crate::handlers) fn model_identity(facts: &ModelFacts) -> Result<String, HandlerFault> {
        fn coords(entries: &[CoordEntry]) -> Tree {
            Tree::Arr(
                entries
                    .iter()
                    .map(|e| {
                        object([
                            ("index", num(e.index)),
                            ("name", text(&e.name)),
                            ("kind", text(e.kind.as_str())),
                            ("unit", text(e.unit)),
                        ])
                    })
                    .collect(),
            )
        }
        let description = object([
            ("catalog", text("g1")),
            ("links", num(facts.links)),
            ("nq", num(facts.nq)),
            ("nv", num(facts.nv)),
            ("mass_kg", num(facts.mass_kg)),
            ("positions", coords(&facts.layout.position)),
            ("velocities", coords(&facts.layout.velocity)),
            (
                "orientation",
                text(facts.layout.orientation_parameterization),
            ),
            (
                "actuators",
                Tree::Arr(facts.layout.actuators.iter().map(text).collect()),
            ),
            (
                "link_names",
                Tree::Arr(facts.layout.link_names.iter().map(text).collect()),
            ),
        ]);
        Ok(format!(
            "m:{}",
            hash_blob(description.to_canonical().map_err(unmapped)?.as_bytes())
        ))
    }

    /// FrankenSim revision this binary was built against.
    pub(in crate::handlers) fn foundation_pin() -> Result<String, HandlerFault> {
        let lock = toml::parse(LOCK).map_err(unmapped)?;
        lock_pin(&lock)
            .map(str::to_owned)
            .ok_or_else(|| unmapped("FrankenSim pin missing from stack lock"))
    }

    fn lock_pin(lock: &Table) -> Option<&str> {
        lock.get("foundation")?
            .as_array()?
            .iter()
            .filter_map(|entry| entry.value.as_table())
            .find(|entry| entry.get("id").and_then(toml::Value::as_str) == Some("FD-FSIM"))?
            .get("git_rev")?
            .as_str()
    }

    pub(super) fn compare_oracle<'a>(
        oracle: &'a Table,
        pin: &str,
        field: &str,
        actual: &str,
    ) -> (&'static str, Option<&'a str>) {
        let payload = oracle
            .get("payload")
            .and_then(toml::Value::as_table)
            .unwrap_or(oracle);
        let expected = payload
            .get(field)
            .and_then(toml::Value::as_str)
            .filter(|hex| Blake3::from_hex(hex).is_ok())
            .filter(|_| oracle.get("pin").and_then(toml::Value::as_str) == Some(pin));
        match expected {
            Some(hex) if hex == actual => ("equal", expected),
            Some(_) => ("different", expected),
            None => ("no-fixture", None),
        }
    }

    pub(in crate::handlers) fn chunk_ranges(steps: i64) -> impl Iterator<Item = (i64, i64)> {
        (0..steps)
            .step_by(CHUNK_STEPS as usize)
            .map(move |start| (start, (start + CHUNK_STEPS).min(steps)))
    }

    /// Shift a joint coordinate by one ULP at its own magnitude, floored at
    /// unit radian scale (`f64::EPSILON = 1.0_f64.next_up() - 1.0`).
    ///
    /// The G1 reference state initializes every revolute joint to `0.0`, where
    /// `0.0_f64.next_up()` is the `5e-324` subnormal absorbed by the first
    /// integration step. Flooring the ULP scale at `1.0` rad keeps the
    /// one-ULP control perturbation observable across the full 960-step
    /// rollout (`BD-024`).
    #[cfg(any(feature = "conformance", test))]
    pub(in crate::handlers) fn perturb_one_ulp(value: f64) -> f64 {
        let scale = value.abs().max(1.0);
        value + (scale.next_up() - scale)
    }

    struct PreparedReferee {
        seconds: String,
        steps: i64,
        seed: u64,
        perturbed: bool,
        dyns: InProcRefereeDynamics,
        model: RefereeModel,
        facts: ModelFacts,
        model_id: String,
        pin: String,
        run_digest: Blake3,
        stack: StackIdentity,
        path: std::path::PathBuf,
    }

    enum PreparedOrReplay {
        Prepared(Box<PreparedReferee>),
        Replay(Box<Envelope>),
    }

    fn prepare_parts(
        req: &ResolvedRequest,
        path: &std::path::Path,
        stack: StackIdentity,
    ) -> Result<PreparedOrReplay, HandlerFault> {
        let string = |name| req.args.get(name).and_then(Tree::as_str);
        let seconds = string("seconds").unwrap_or("2");
        let steps = whole_steps(seconds).ok_or_else(|| {
            bad_input(
                "seconds",
                seconds,
                "positive seconds with a whole int53 step count at 480 Hz",
            )
        })?;
        let seed = string("seed").unwrap_or("0");
        let seed = seed
            .parse()
            .map_err(|_| bad_input("seed", seed, "a decimal u64 string"))?;
        let dyns = new_referee_dynamics().map_err(unmapped)?;
        let model = dyns.catalog_model(CatalogRobot::G1).map_err(unmapped)?;
        let facts = dyns.describe(&model);
        let model_id = model_identity(&facts)?;
        let pin = foundation_pin()?;
        let perturbed = cfg!(feature = "conformance") && string("perturb_ulp") == Some("q0");
        let manifest = Manifest {
            model_id: &model_id,
            foundation_pin: &pin,
            steps,
            seed,
            perturbed,
            stack,
        };
        let run_digest = manifest.digest().map_err(unmapped)?;
        let run = RunIdentity {
            digest: run_digest,
            model_id: &model_id,
            seed,
            stack,
        };
        if let Some(replayed) = peek_existing(req, path, &run)? {
            return Ok(PreparedOrReplay::Replay(replayed));
        }
        Ok(PreparedOrReplay::Prepared(Box::new(PreparedReferee {
            seconds: seconds.to_owned(),
            steps,
            seed,
            perturbed,
            dyns,
            model,
            facts,
            model_id,
            pin,
            run_digest,
            stack,
            path: path.to_path_buf(),
        })))
    }

    pub(super) fn prepare(
        req: &ResolvedRequest,
        ctx: &HandlerContext<'_>,
    ) -> Result<Preflight, HandlerFault> {
        let meter = ctx.meter();
        match prepare_parts(req, meter.path(), BUILT_UNDER)? {
            PreparedOrReplay::Replay(env) => Ok(Preflight::Replay(env)),
            PreparedOrReplay::Prepared(prepared) => {
                let oracle = toml::parse(ORACLE).unwrap_or_default();
                Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
                    run_prepared(cx, req, *prepared, &oracle, || {})
                })))
            }
        }
    }

    #[cfg(test)]
    pub(super) fn execute_at(
        cx: &DispatchCx,
        req: &ResolvedRequest,
        path: &std::path::Path,
        after_chunk: impl FnMut(),
    ) -> Result<Envelope, HandlerFault> {
        let oracle = toml::parse(ORACLE).unwrap_or_default();
        execute_with_oracle_and_stack(cx, req, path, &oracle, BUILT_UNDER, after_chunk)
    }

    #[cfg(test)]
    pub(super) fn execute_with_oracle(
        cx: &DispatchCx,
        req: &ResolvedRequest,
        path: &std::path::Path,
        oracle: &Table,
        after_chunk: impl FnMut(),
    ) -> Result<Envelope, HandlerFault> {
        execute_with_oracle_and_stack(cx, req, path, oracle, BUILT_UNDER, after_chunk)
    }

    #[cfg(test)]
    pub(super) fn execute_with_oracle_and_stack(
        cx: &DispatchCx,
        req: &ResolvedRequest,
        path: &std::path::Path,
        oracle: &Table,
        stack: StackIdentity,
        after_chunk: impl FnMut(),
    ) -> Result<Envelope, HandlerFault> {
        match prepare_parts(req, path, stack)? {
            PreparedOrReplay::Replay(env) => Ok(*env),
            PreparedOrReplay::Prepared(prepared) => {
                run_prepared(cx, req, *prepared, oracle, after_chunk)
            }
        }
    }

    fn run_prepared(
        cx: &DispatchCx,
        req: &ResolvedRequest,
        prepared: PreparedReferee,
        oracle: &Table,
        after_chunk: impl FnMut(),
    ) -> Result<Envelope, HandlerFault> {
        finish_outcome(
            cx,
            run_prepared_inner(cx, req, prepared, oracle, after_chunk),
        )
    }

    fn run_prepared_inner(
        cx: &DispatchCx,
        req: &ResolvedRequest,
        prepared: PreparedReferee,
        oracle: &Table,
        mut after_chunk: impl FnMut(),
    ) -> Result<Envelope, HandlerFault> {
        let PreparedReferee {
            seconds,
            steps,
            seed,
            perturbed,
            dyns,
            model,
            facts,
            model_id,
            pin,
            run_digest,
            stack,
            path,
        } = prepared;
        let manifest = Manifest {
            model_id: &model_id,
            foundation_pin: &pin,
            steps,
            seed,
            perturbed,
            stack,
        };
        let run = RunIdentity {
            digest: run_digest,
            model_id: &model_id,
            seed,
            stack,
        };
        let record = match begin(cx, req, &path, &run)? {
            Begun::New(record) => record,
            Begun::Replayed(envelope) => return Ok(*envelope),
        };

        let start = m0::unix_ms();
        let wall_start = std::time::Instant::now();
        let trace = m0::new_trace(start).map_err(unmapped)?;
        let mut state = dyns.reference_state(&model);
        #[cfg(feature = "conformance")]
        if manifest.perturbed {
            let q0 = facts
                .layout
                .position
                .iter()
                .find(|e| e.kind == frob_fsim::referee::CoordKind::RevoluteJoint)
                .ok_or_else(|| unmapped("G1 has no revolute joint"))?
                .index as usize;
            state.q[q0] = perturb_one_ulp(state.q[q0]);
        }
        let tau = vec![0.0; facts.actuators as usize];
        let accel = dyns
            .forward_dynamics(&model, &state, &tau)
            .map_err(unmapped)?;
        let fd = digest::forward_dynamics_digest_hex(facts.links, &state.q, &state.v, &accel);
        let (initial_z, _) = dyns
            .vertical_observables(&model, &state)
            .map_err(unmapped)?;
        let mut chunks = Vec::new();
        let mut completed_steps = 0;
        let mut final_digest = String::new();
        for (index, (begin, end)) in chunk_ranges(steps).enumerate() {
            if cx.admission_expired() {
                break;
            }
            for _ in begin..end {
                state = dyns
                    .step_free(&model, &state, &tau, Rational::ONE_OVER_480)
                    .map_err(unmapped)?;
            }
            completed_steps = end;
            final_digest = digest::state_digest_hex(facts.links, &state.q, &state.v);
            chunks.push(object([
                ("index", num(index)),
                ("tick_range", Tree::Arr(vec![num(begin), num(end)])),
                ("state_digest", text(&final_digest)),
            ]));
            after_chunk();
            if cx.is_cancelled() {
                break;
            }
        }
        if cx.admission_expired() {
            return record.budget_stop(
                cx,
                req,
                &run,
                trace,
                m0::unix_ms(),
                u64::try_from(completed_steps).unwrap_or(0),
            );
        }
        let cancelled = completed_steps < steps;
        let end = m0::unix_ms();
        let (final_z, momentum) = dyns
            .vertical_observables(&model, &state)
            .map_err(unmapped)?;
        let (oracle_match, oracle_fd) = compare_oracle(oracle, &pin, "fd_digest", &fd);
        let (rollout_match, oracle_final) = if !cancelled && completed_steps == DEFAULT_STEPS {
            compare_oracle(oracle, &pin, "rollout_2s_digest", &final_digest)
        } else {
            ("no-fixture", None)
        };
        let optional_text = |s: Option<&str>| s.map(text).unwrap_or(Tree::Null);
        let mut findings = Vec::new();
        if oracle_match != "equal" {
            findings.push(object([
                ("code", text("oracle-match")),
                ("match", text(oracle_match)),
            ]));
        }
        if cancelled {
            findings.push(object([
                ("code", text("cancelled")),
                ("last_completed_chunk", num(chunks.len() - 1)),
            ]));
        } else if rollout_match != "equal" {
            findings.push(object([
                ("code", text("rollout-match")),
                ("match", text(rollout_match)),
            ]));
        }
        let ticks = gcd(completed_steps as u128, TICKS_PER_SECOND as u128) as i64;
        let sim_seconds = Tree::Arr(vec![
            num(completed_steps / ticks),
            num(TICKS_PER_SECOND / ticks),
        ]);
        let elapsed = wall_start.elapsed().as_secs_f64();
        let t0 = object([
            ("links", num(facts.links)),
            ("nq", num(facts.nq)),
            ("nv", num(facts.nv)),
            ("mass_kg", num(facts.mass_kg)),
            ("gravity_m_s2", num(STANDARD_GRAVITY_M_S2)),
            ("com_drop_m", num(final_z - initial_z)),
            ("vertical_momentum_kg_m_s", num(momentum)),
            ("forward_dynamics_digest", text(&fd)),
        ]);
        let mut argv = [
            "frob",
            "sim",
            "run",
            "g1",
            "--tier",
            "referee",
            "--seconds",
            &seconds,
            "--seed",
        ]
        .into_iter()
        .map(text)
        .collect::<Vec<_>>();
        argv.extend([text(seed), text("--worlds"), text("1"), text("--json")]);
        if manifest.perturbed {
            argv.extend([text("--perturb-ulp"), text("q0")]);
        }

        let produced = Produced {
            source: None,
            trace,
            end_ms: end,
            steps: completed_steps,
            cancelled,
            sim_seconds,
            chunks,
            final_digest: &final_digest,
            observables: t0,
            findings,
        };
        let row = |state: &str| manifest.run_row(&format!("r:{run_digest}"), state);
        record.commit(cx, req, &run, produced, row, |recorded| {
            object([
                ("run", text(format!("r:{run_digest}"))),
                ("trace", text(trace)),
                ("final_state_digest", text(&final_digest)),
                ("chunks", recorded.chunks),
                ("steps", num(completed_steps)),
                ("sim_seconds", recorded.sim_seconds),
                ("oracle_match", text(oracle_match)),
                ("rollout_match", text(rollout_match)),
                ("oracle_fd_digest", optional_text(oracle_fd)),
                ("oracle_rollout_digest", optional_text(oracle_final)),
                ("oracle_pin", text(&pin)),
                (
                    "outcome",
                    text(if cancelled { "cancelled" } else { "completed" }),
                ),
                ("reproduced", Tree::Bool(recorded.reproduced)),
                ("recorded_command", Tree::Arr(argv)),
                ("execution_authorized", Tree::Bool(false)),
                ("hardware_safety_signoff", Tree::Bool(false)),
                ("sim_to_real_certified", Tree::Bool(false)),
                ("t0", recorded.observables),
                (
                    "wall_s_per_sim_s",
                    num(elapsed * TICKS_PER_SECOND as f64 / completed_steps as f64),
                ),
                ("findings", recorded.findings),
            ])
        })
    }

    /// What decides a run, for looking it up and recording it.
    pub(super) struct RunIdentity<'a> {
        pub digest: Blake3,
        pub model_id: &'a str,
        pub seed: u64,
        pub stack: StackIdentity,
    }

    /// What a run produced.
    pub(super) struct Produced<'a> {
        pub source: Option<frob_chronicle::replay::SceneSource<'a>>,
        pub trace: TraceId,
        pub end_ms: u64,
        pub steps: i64,
        pub cancelled: bool,
        pub sim_seconds: Tree,
        pub chunks: Vec<Tree>,
        pub final_digest: &'a str,
        pub observables: Tree,
        pub findings: Vec<Tree>,
    }

    /// The parts of a result that recording decides or passes on.
    pub(super) struct Recorded {
        pub chunks: Tree,
        pub sim_seconds: Tree,
        pub observables: Tree,
        pub findings: Tree,
        /// An earlier run with the same identity had the same state digests.
        pub reproduced: bool,
    }

    /// An open ledger and the key of the request.
    pub(super) struct Record {
        ledger: m0::FsqliteLedger,
        request_key: Option<String>,
    }

    pub(super) enum Begun {
        New(Box<Record>),
        /// The same request was answered before.
        Replayed(Box<Envelope>),
    }

    /// Read-only preflight check against an already-existing ledger.
    ///
    /// Never opens or creates `path` when it does not exist yet. When `path` exists, resolves
    /// idempotent replays (`Ok(Some(env))`), key conflicts (`FROB-REF-803`), and cross-stack
    /// replay/comparison refusals (`FROB-REF-890`) before the envelope meter reserves.
    pub(super) fn peek_existing(
        req: &ResolvedRequest,
        path: &std::path::Path,
        run: &RunIdentity<'_>,
    ) -> Result<Option<Box<Envelope>>, HandlerFault> {
        if !path.exists() {
            return Ok(None);
        }
        let request_key = req
            .common
            .idempotency_key
            .as_deref()
            .map(|key| m0::request_key(&req.principal, key))
            .transpose()
            .map_err(unmapped)?;
        let ledger = m0::open(path).map_err(unmapped)?;
        if let Some(key) = &request_key
            && let Some(stored) = ledger
                .get_committed(TableId::Meta, key.as_bytes())
                .map_err(unmapped)?
        {
            return run.replay(&stored, req).map(Box::new).map(Some);
        }
        let run_id = format!("r:{}", run.digest);
        let episode_key = m0::episode_key(&run_id);
        if let Some(stored) = ledger
            .get_committed(TableId::Episode, episode_key.as_bytes())
            .map_err(unmapped)?
        {
            let episode = Tree::parse(&stored).map_err(|e| unmapped(e.message))?;
            let stored_stack =
                parse_stored_stack(&episode, &run.stack, "sim.run episode comparison")?;
            enforce_same_stack(&stored_stack, &run.stack, "sim.run episode comparison")?;
        }
        Ok(None)
    }

    /// Record a non-budget failure once on `cx` when a handler returns `Err`, preserving
    /// an earlier `BudgetStopped` decision via `AdmissionControl::record_decision`.
    pub(in crate::handlers) fn finish_outcome(
        cx: &DispatchCx,
        outcome: Result<Envelope, HandlerFault>,
    ) -> Result<Envelope, HandlerFault> {
        if outcome.is_err() {
            cx.record_failed();
        }
        outcome
    }

    /// Record an idempotent replay as a completed publication for this call.
    pub(in crate::handlers) fn finish_replay(
        cx: &DispatchCx,
        outcome: Result<Envelope, HandlerFault>,
    ) -> Result<Envelope, HandlerFault> {
        if outcome.is_ok() {
            cx.record_published(false);
        }
        outcome
    }

    /// Parameters for recording a budget-stopped local execution without publishing a result.
    pub(in crate::handlers) struct BudgetStop<'a> {
        pub request_key: Option<&'a str>,
        pub run_id: &'a str,
        pub trace: TraceId,
        pub end_ms: u64,
        pub stack: StackIdentity,
        pub steps: u64,
    }

    /// Record stepped work and an execution row for a wall-budget stop without publishing
    /// partial run, episode, or idempotency-receipt rows. Preserves a concurrent writer's
    /// already-committed receipt under `stop.request_key`.
    pub(in crate::handlers) fn commit_budget_stop(
        ledger: &mut m0::FsqliteLedger,
        cx: &DispatchCx,
        stop: BudgetStop<'_>,
        replay: impl FnOnce(&[u8]) -> Result<Envelope, HandlerFault>,
    ) -> Result<Envelope, HandlerFault> {
        let mut txn = ledger.begin().map_err(unmapped)?;
        if let Some(key) = stop.request_key
            && let Some(stored) = txn.get(TableId::Meta, key.as_bytes()).map_err(unmapped)?
        {
            return finish_replay(cx, replay(&stored));
        }
        if stop.steps > 0 {
            crate::envelope_meter::stepped(&mut txn, stop.steps).map_err(unmapped)?;
        }
        let execution =
            m0::execution_row_with_stack(stop.run_id, stop.trace, stop.end_ms, stop.stack)
                .map_err(unmapped)?;
        txn.put(
            TableId::Execution,
            stop.trace.to_string().as_bytes(),
            execution.as_bytes(),
        )
        .map_err(unmapped)?;
        txn.commit().map_err(unmapped)?;
        cx.record_budget_stopped();
        Err(crate::envelope_meter::local::wall_budget_fault())
    }

    pub(super) fn begin(
        cx: &DispatchCx,
        req: &ResolvedRequest,
        path: &std::path::Path,
        run: &RunIdentity<'_>,
    ) -> Result<Begun, HandlerFault> {
        let request_key = req
            .common
            .idempotency_key
            .as_deref()
            .map(|key| m0::request_key(&req.principal, key))
            .transpose()
            .map_err(unmapped)?;
        let ledger = m0::open(path).map_err(unmapped)?;
        if let Some(key) = &request_key
            && let Some(stored) = ledger
                .get_committed(TableId::Meta, key.as_bytes())
                .map_err(unmapped)?
        {
            return finish_replay(cx, run.replay(&stored, req))
                .map(Box::new)
                .map(Begun::Replayed);
        }
        Ok(Begun::New(Box::new(Record {
            ledger,
            request_key,
        })))
    }

    impl RunIdentity<'_> {
        fn replay(&self, stored: &[u8], req: &ResolvedRequest) -> Result<Envelope, HandlerFault> {
            let Self {
                digest,
                model_id,
                seed,
                stack,
            } = *self;
            verify_and_build_replay(stored, req, stack, model_id, seed, digest)
        }
    }

    impl Record {
        /// Record already-executed steps when a run aborts on a real non-budget failure.
        pub(super) fn record_failed_steps(&mut self, steps: u64) -> Result<(), HandlerFault> {
            if steps == 0 {
                return Ok(());
            }
            let mut txn = self.ledger.begin().map_err(unmapped)?;
            crate::envelope_meter::stepped(&mut txn, steps).map_err(unmapped)?;
            txn.commit().map_err(unmapped)?;
            Ok(())
        }

        /// Stop on an exhausted admission wall limit without publishing a partial answer,
        /// run row, comparable episode, or idempotency receipt. If a concurrent writer already
        /// committed a receipt under this key, preserve that replay or conflict check.
        pub(super) fn budget_stop(
            mut self,
            cx: &DispatchCx,
            req: &ResolvedRequest,
            run: &RunIdentity<'_>,
            trace: TraceId,
            end_ms: u64,
            steps: u64,
        ) -> Result<Envelope, HandlerFault> {
            let run_id = format!("r:{}", run.digest);
            commit_budget_stop(
                &mut self.ledger,
                cx,
                BudgetStop {
                    request_key: self.request_key.as_deref(),
                    run_id: &run_id,
                    trace,
                    end_ms,
                    stack: run.stack,
                    steps,
                },
                |stored| run.replay(stored, req),
            )
        }

        /// Compare with an earlier run of the same identity and write everything in one transaction.
        pub(super) fn commit(
            self,
            cx: &DispatchCx,
            req: &ResolvedRequest,
            run: &RunIdentity<'_>,
            produced: Produced<'_>,
            run_row: impl FnOnce(&str) -> Result<CanonicalBytes, CanonError>,
            result: impl FnOnce(Recorded) -> Tree,
        ) -> Result<Envelope, HandlerFault> {
            self.commit_with_rows(cx, req, run, produced, &[], run_row, result)
        }

        /// Publish per-world episodes in the same transaction as the aggregate,
        /// execution, meter and key. A repeated run keeps the first observation.
        #[allow(clippy::too_many_arguments)]
        pub(super) fn commit_with_rows(
            mut self,
            cx: &DispatchCx,
            req: &ResolvedRequest,
            run: &RunIdentity<'_>,
            produced: Produced<'_>,
            world_rows: &[(String, CanonicalBytes)],
            run_row: impl FnOnce(&str) -> Result<CanonicalBytes, CanonError>,
            result: impl FnOnce(Recorded) -> Tree,
        ) -> Result<Envelope, HandlerFault> {
            let Produced {
                source,
                trace,
                end_ms,
                steps,
                cancelled,
                sim_seconds,
                chunks,
                final_digest,
                observables,
                mut findings,
            } = produced;
            let RunIdentity {
                digest,
                model_id,
                seed,
                stack,
            } = *run;
            let run_id = format!("r:{digest}");
            let mut txn = self.ledger.begin().map_err(unmapped)?;
            if let Some(key) = &self.request_key
                && let Some(stored) = txn.get(TableId::Meta, key.as_bytes()).map_err(unmapped)?
            {
                return finish_replay(cx, run.replay(&stored, req));
            }
            if steps > 0 {
                crate::envelope_meter::stepped(&mut txn, u64::try_from(steps).unwrap_or(0))
                    .map_err(unmapped)?;
            }
            let episode_key = m0::episode_key(&run_id);
            let previous = txn
                .get(TableId::Episode, episode_key.as_bytes())
                .map_err(unmapped)?;
            let mut reproduced = false;
            let mut state = if cancelled { "cancelled" } else { "completed" };
            if !cancelled && let Some(bytes) = &previous {
                match verify_episode_for_comparison(bytes, &run_id, model_id, stack, &chunks)? {
                    EpisodeComparison::Reproduced => reproduced = true,
                    EpisodeComparison::Mismatch(finding) => {
                        state = "determinism-violated";
                        findings.push(finding);
                    }
                }
            }
            if previous.is_none() || state == "determinism-violated" {
                let row = run_row(state).map_err(unmapped)?;
                txn.put(TableId::Run, run_id.as_bytes(), row.as_bytes())
                    .map_err(unmapped)?;
            }
            let chunks = Tree::Arr(chunks);
            if !cancelled && previous.is_none() {
                let episode = encode_episode_row(
                    &run_id,
                    model_id,
                    stack,
                    steps,
                    seed,
                    sim_seconds.clone(),
                    chunks.clone(),
                    final_digest,
                    observables.clone(),
                )?;
                txn.put(TableId::Episode, episode_key.as_bytes(), episode.as_bytes())
                    .map_err(unmapped)?;
                if let Some(source) = source {
                    source.store(&mut txn, &run_id).map_err(unmapped)?;
                }
                for (address, world) in world_rows {
                    txn.put(TableId::Episode, address.as_bytes(), world.as_bytes())
                        .map_err(unmapped)?;
                }
            }
            let result = result(Recorded {
                chunks,
                sim_seconds,
                observables,
                findings: Tree::Arr(findings),
                reproduced,
            });
            let envelope = build_answer(&result, seed, model_id, digest, stack)?;
            if let Some(key) = &self.request_key {
                let receipt =
                    encode_meta_receipt(req.digest, stack, model_id, seed, &run_id, result)?;
                txn.put(TableId::Meta, key.as_bytes(), receipt.as_bytes())
                    .map_err(unmapped)?;
            }
            let execution =
                m0::execution_row_with_stack(&run_id, trace, end_ms, stack).map_err(unmapped)?;
            txn.put(
                TableId::Execution,
                trace.to_string().as_bytes(),
                execution.as_bytes(),
            )
            .map_err(unmapped)?;
            #[cfg(test)]
            if cx.run_before_commit_hook() {
                assert!(
                    txn.get(TableId::Execution, trace.to_string().as_bytes())
                        .map_err(unmapped)?
                        .is_some()
                );
                if let Some(key) = &self.request_key {
                    assert!(
                        txn.get(TableId::Meta, key.as_bytes())
                            .map_err(unmapped)?
                            .is_some()
                    );
                }
                if previous.is_none() {
                    assert!(
                        txn.get(TableId::Run, run_id.as_bytes())
                            .map_err(unmapped)?
                            .is_some()
                    );
                }
                if !cancelled && previous.is_none() {
                    assert!(
                        txn.get(TableId::Episode, episode_key.as_bytes())
                            .map_err(unmapped)?
                            .is_some()
                    );
                    for (address, _) in world_rows {
                        assert!(
                            txn.get(TableId::Episode, address.as_bytes())
                                .map_err(unmapped)?
                                .is_some()
                        );
                    }
                }
            }
            if cx.admission_expired() {
                // Roll back every staged write (stepped, Run, Episode, source, world_rows, Meta,
                // Execution) before re-checking the key race and recording budget-only accounting.
                drop(txn);
                return self.budget_stop(
                    cx,
                    req,
                    run,
                    trace,
                    end_ms,
                    u64::try_from(steps).unwrap_or(0),
                );
            }
            txn.commit().map_err(unmapped)?;
            cx.record_published(cancelled);
            Ok(envelope)
        }
    }

    #[cfg(test)]
    mod tests {
        use std::path::PathBuf;
        include!("sim_run_tests.rs");
    }
}

#[cfg(test)]
mod stack_guard_tests {
    use std::collections::BTreeMap;

    use frob_core::id::{Blake3, hash_blob};
    use frob_core::stack::{StackIdentity, StackLockDigest, StackReceiptHash};

    use super::HandlerFault;
    use super::stack_guard::{
        EpisodeComparison, build_answer, encode_episode_row, encode_meta_receipt,
        parse_stored_stack, stack_identity_tree, verify_and_build_replay,
        verify_episode_for_comparison,
    };
    use crate::dispatch::{CommonArgs, InputSchema, Pipeline, Request, ResolvedRequest};
    use crate::envelope::{Cost, Envelope, Schema, Tree, embedded_registry, read_envelope};
    use crate::registry::{lookup, lookup_schema};

    const HEX_A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const HEX_B: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaab";
    const LOCK_A: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const LOCK_B: &str = "2222222222222222222222222222222222222222222222222222222222222222";
    const DIGEST_0: &str = "3333333333333333333333333333333333333333333333333333333333333333";
    const DIGEST_1: &str = "4444444444444444444444444444444444444444444444444444444444444444";
    const DIGEST_FD: &str = "5555555555555555555555555555555555555555555555555555555555555555";
    const TRACE_1: &str = "018f0000000070008000000000000001";
    const TRACE_2: &str = "018f0000000070008000000000000002";

    fn obj<const N: usize>(members: [(&str, Tree); N]) -> Tree {
        Tree::Obj(members.into_iter().map(|(k, v)| (k.into(), v)).collect())
    }

    fn s(v: impl ToString) -> Tree {
        Tree::Str(v.to_string())
    }

    fn n(v: impl ToString) -> Tree {
        Tree::Num(v.to_string())
    }

    fn stack_id(receipt_hex: &str, lock_hex: &str, dev: bool) -> StackIdentity {
        StackIdentity::new(
            StackReceiptHash::parse(&format!("sr:{receipt_hex}")).unwrap(),
            StackLockDigest::parse(&format!("sl:{lock_hex}")).unwrap(),
            dev,
        )
    }

    fn resolved_request(key: Option<&str>, seconds: &str) -> ResolvedRequest {
        let entry = lookup("sim.run").unwrap();
        let refusals = embedded_registry().unwrap();
        let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
        let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
        let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
        let pipeline = Pipeline::new(
            vec![*entry],
            [("sim.run".to_owned(), schema)].into(),
            refusals.clone(),
        );
        let req = Request::new(
            "sim.run",
            obj([
                ("design", s("g1")),
                ("tier", s("referee")),
                ("seconds", s(seconds)),
            ]),
        )
        .with_common(CommonArgs {
            idempotency_key: key.map(str::to_owned),
            ..Default::default()
        });
        pipeline.prepare(&req).unwrap().unwrap()
    }

    fn synthetic_run_digest(model_id: &str, stack: StackIdentity) -> Blake3 {
        let bytes = obj([
            ("design", s("g1")),
            ("model_id", s(model_id)),
            ("stack", stack_identity_tree(&stack)),
            ("stack_receipt", s(stack.receipt.to_hex())),
        ])
        .to_canonical()
        .unwrap();
        hash_blob(bytes.as_bytes())
    }

    fn sample_chunks(digest0: &str, digest1: &str) -> Vec<Tree> {
        vec![
            obj([
                ("index", n(0)),
                ("tick_range", Tree::Arr(vec![n(0), n(256)])),
                ("state_digest", s(digest0)),
            ]),
            obj([
                ("index", n(1)),
                ("tick_range", Tree::Arr(vec![n(256), n(512)])),
                ("state_digest", s(digest1)),
            ]),
        ]
    }

    fn sample_t0() -> Tree {
        obj([
            ("links", n(30)),
            ("nq", n(36)),
            ("nv", n(35)),
            ("mass_kg", n(35)),
            ("gravity_m_s2", n("9.81")),
            ("com_drop_m", n("-19.6")),
            ("vertical_momentum_kg_m_s", n("-686")),
            ("forward_dynamics_digest", s(DIGEST_FD)),
        ])
    }

    fn sample_result(
        run_id: &str,
        trace: &str,
        reproduced: bool,
        cancelled: bool,
        chunks: Vec<Tree>,
    ) -> Tree {
        let mut findings = Vec::new();
        if cancelled {
            findings.push(obj([
                ("code", s("cancelled")),
                ("last_completed_chunk", n(chunks.len() - 1)),
            ]));
        }
        let final_digest = chunks
            .last()
            .and_then(|c| c.get("state_digest"))
            .and_then(Tree::as_str)
            .unwrap_or(DIGEST_1)
            .to_owned();
        obj([
            ("run", s(run_id)),
            ("trace", s(trace)),
            ("final_state_digest", s(&final_digest)),
            ("chunks", Tree::Arr(chunks)),
            ("steps", n(512)),
            ("sim_seconds", Tree::Arr(vec![n(16), n(15)])),
            ("oracle_match", s("equal")),
            ("rollout_match", s("equal")),
            ("oracle_fd_digest", s(DIGEST_FD)),
            ("oracle_rollout_digest", s(&final_digest)),
            ("oracle_pin", s("08e9195c")),
            (
                "outcome",
                s(if cancelled { "cancelled" } else { "completed" }),
            ),
            ("reproduced", Tree::Bool(reproduced)),
            (
                "recorded_command",
                Tree::Arr(vec![
                    s("frob"),
                    s("sim"),
                    s("run"),
                    s("g1"),
                    s("--tier"),
                    s("referee"),
                    s("--seconds"),
                    s("2"),
                    s("--seed"),
                    s("0"),
                    s("--worlds"),
                    s("1"),
                    s("--json"),
                ]),
            ),
            ("execution_authorized", Tree::Bool(false)),
            ("hardware_safety_signoff", Tree::Bool(false)),
            ("sim_to_real_certified", Tree::Bool(false)),
            ("t0", sample_t0()),
            ("wall_s_per_sim_s", n("0.1")),
            ("findings", Tree::Arr(findings)),
        ])
    }

    fn fault_to_envelope(fault: HandlerFault, stack: StackIdentity) -> Envelope {
        let HandlerFault::Refused { code, fields } = fault else {
            panic!("expected typed refusal, got {fault:?}");
        };
        Envelope::from_code_in(
            embedded_registry().unwrap(),
            "sim.run",
            &code,
            fields,
            Cost::ZERO,
        )
        .unwrap()
        .restamped(stack)
    }

    fn assert_refusal_890_envelope(
        fault: HandlerFault,
        caller_stack: StackIdentity,
        expected_observed: &str,
        expected_required: &str,
    ) {
        let env = fault_to_envelope(fault, caller_stack);
        assert_eq!(env.exit().code(), 3);
        assert!(!env.ok());
        let bytes = env.to_canonical().unwrap();
        let read = read_envelope(bytes.as_bytes()).unwrap();
        assert_eq!(read.stack_receipt(), caller_stack.receipt);
        assert_eq!(read.stack_dev(), caller_stack.dev);
        let root = read.tree();
        assert_eq!(root.get("exit").and_then(Tree::as_int53), Some(3));
        assert_eq!(root.get("ok").and_then(Tree::as_bool), Some(false));
        let refusal = root.get("refusal").unwrap();
        assert_eq!(
            refusal.get("code").and_then(Tree::as_str),
            Some("FROB-REF-890")
        );
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some("/evidence/stack_receipt")
        );
        assert_eq!(
            refusal.get("observed").and_then(Tree::as_str),
            Some(expected_observed)
        );
        assert_eq!(
            refusal.get("required").and_then(Tree::as_str),
            Some(expected_required)
        );
        assert_eq!(
            refusal.get("unit").and_then(Tree::as_str),
            Some("stack-receipt")
        );
        assert_eq!(
            refusal.get("retry").and_then(Tree::as_str),
            Some("after-change")
        );
        let repair_actions: Vec<&str> = refusal
            .get("repairs")
            .and_then(Tree::as_array)
            .unwrap()
            .iter()
            .filter_map(|r| r.get("action").and_then(Tree::as_str))
            .collect();
        assert_eq!(
            repair_actions,
            vec!["result.revalidate", "rerun", "present-separately"]
        );
    }

    fn assert_refusal_803_envelope(fault: HandlerFault, caller_stack: StackIdentity) {
        let env = fault_to_envelope(fault, caller_stack);
        assert_eq!(env.exit().code(), 7);
        assert!(!env.ok());
        let bytes = env.to_canonical().unwrap();
        let read = read_envelope(bytes.as_bytes()).unwrap();
        let refusal = read.tree().get("refusal").unwrap();
        assert_eq!(
            refusal.get("code").and_then(Tree::as_str),
            Some("FROB-REF-803")
        );
        assert_eq!(
            refusal.get("pointer").and_then(Tree::as_str),
            Some("/idempotency_key")
        );
    }

    #[test]
    fn stack_identity_tree_matches_canonical_stack_identity_json() {
        for dev in [false, true] {
            let st = stack_id(HEX_A, LOCK_A, dev);
            assert_eq!(
                stack_identity_tree(&st).to_canonical().unwrap(),
                st.to_canonical_json().unwrap()
            );
        }
    }

    #[test]
    fn replay_and_episode_guard_enforce_clean_dev_receipt_legacy_and_catalog_rules() {
        let clean_a = stack_id(HEX_A, LOCK_A, false);
        let dev_a = stack_id(HEX_A, LOCK_A, true);
        let clean_b_same_lock = stack_id(HEX_B, LOCK_A, false);
        let clean_a_other_lock = stack_id(HEX_A, LOCK_B, false);

        let model_g1 = "m:1111111111111111111111111111111111111111111111111111111111111111";
        let model_other = "m:2222222222222222222222222222222222222222222222222222222222222222";
        let req = resolved_request(Some("k1"), "2");
        let req_conflict = resolved_request(Some("k1"), "1");

        let digest_clean_a = synthetic_run_digest(model_g1, clean_a);
        let run_clean_a = format!("r:{digest_clean_a}");
        let digest_dev_a = synthetic_run_digest(model_g1, dev_a);
        let run_dev_a = format!("r:{digest_dev_a}");
        assert_ne!(
            run_clean_a, run_dev_a,
            "clean and dev runs must have distinct RunIds even when hashes match"
        );

        let chunks = sample_chunks(DIGEST_0, DIGEST_1);
        let clean_result = sample_result(&run_clean_a, TRACE_1, false, false, chunks.clone());
        let dev_result = sample_result(&run_dev_a, TRACE_2, false, false, chunks.clone());

        // Validate output schema and all three constant-false authorization flags.
        let out_schema = lookup_schema("frob.sim.run.out/1").unwrap();
        Schema::compile(Tree::parse(out_schema.as_bytes()).unwrap())
            .unwrap()
            .validate(&clean_result)
            .unwrap();

        let meta_clean = encode_meta_receipt(
            req.digest,
            clean_a,
            model_g1,
            0,
            &run_clean_a,
            clean_result.clone(),
        )
        .unwrap();
        let meta_dev = encode_meta_receipt(
            req.digest,
            dev_a,
            model_g1,
            0,
            &run_dev_a,
            dev_result.clone(),
        )
        .unwrap();

        // 1. Matching clean replay succeeds, marks idempotent_replay=true, keeps original trace & provenance.
        let replayed = verify_and_build_replay(
            meta_clean.as_bytes(),
            &req,
            clean_a,
            model_g1,
            0,
            digest_clean_a,
        )
        .unwrap();
        let replayed_bytes = replayed.to_canonical().unwrap();
        let replayed_read = read_envelope(replayed_bytes.as_bytes()).unwrap();
        assert_eq!(replayed_read.stack_receipt(), clean_a.receipt);
        assert!(!replayed_read.stack_dev());
        assert_eq!(
            replayed_read
                .tree()
                .get("idempotent_replay")
                .and_then(Tree::as_bool),
            Some(true)
        );
        assert_eq!(
            replayed_read
                .tree()
                .get("result")
                .and_then(|r| r.get("trace"))
                .and_then(Tree::as_str),
            Some(TRACE_1)
        );
        assert_eq!(
            replayed_read
                .tree()
                .get("evidence")
                .and_then(|e| e.get("model_id"))
                .and_then(Tree::as_str),
            Some(model_g1)
        );

        // 2. Equal hash with either or both dev bits refused with FROB-REF-890 exit 3.
        let err_c2d = verify_and_build_replay(
            meta_clean.as_bytes(),
            &req,
            dev_a,
            model_g1,
            0,
            digest_dev_a,
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_c2d,
            dev_a,
            &clean_a.receipt.to_string(),
            &dev_a.receipt.to_string(),
        );

        let err_d2c = verify_and_build_replay(
            meta_dev.as_bytes(),
            &req,
            clean_a,
            model_g1,
            0,
            digest_clean_a,
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_d2c,
            clean_a,
            &dev_a.receipt.to_string(),
            &clean_a.receipt.to_string(),
        );

        let err_d2d =
            verify_and_build_replay(meta_dev.as_bytes(), &req, dev_a, model_g1, 0, digest_dev_a)
                .unwrap_err();
        assert_refusal_890_envelope(
            err_d2d,
            dev_a,
            &dev_a.receipt.to_string(),
            &dev_a.receipt.to_string(),
        );

        // 3. Changed receipt with equal lock -> FROB-REF-890 exit 3.
        let digest_clean_b = synthetic_run_digest(model_g1, clean_b_same_lock);
        let err_receipt = verify_and_build_replay(
            meta_clean.as_bytes(),
            &req,
            clean_b_same_lock,
            model_g1,
            0,
            digest_clean_b,
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_receipt,
            clean_b_same_lock,
            &clean_a.receipt.to_string(),
            &clean_b_same_lock.receipt.to_string(),
        );

        // 4. Equal receipt with changed lock -> FROB-REF-890 exit 3.
        let digest_other_lock = synthetic_run_digest(model_g1, clean_a_other_lock);
        let err_lock = verify_and_build_replay(
            meta_clean.as_bytes(),
            &req,
            clean_a_other_lock,
            model_g1,
            0,
            digest_other_lock,
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_lock,
            clean_a_other_lock,
            &clean_a.receipt.to_string(),
            &clean_a_other_lock.receipt.to_string(),
        );

        // 5. Incomplete/legacy identity rows (no stack, partial stack, bad types/prefixes) -> FROB-REF-890.
        let legacy_meta = obj([
            ("request_digest", s(req.digest)),
            ("result", clean_result.clone()),
        ])
        .to_canonical()
        .unwrap();
        let err_legacy = verify_and_build_replay(
            legacy_meta.as_bytes(),
            &req,
            clean_a,
            model_g1,
            0,
            digest_clean_a,
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_legacy,
            clean_a,
            "legacy:missing-stack-identity",
            &clean_a.receipt.to_string(),
        );

        let partial_stacks = [
            obj([("stack", Tree::Null)]),
            obj([(
                "stack",
                obj([("lock", s(clean_a.lock)), ("receipt", s(clean_a.receipt))]),
            )]),
            obj([(
                "stack",
                obj([
                    ("dev", s("false")),
                    ("lock", s(clean_a.lock)),
                    ("receipt", s(clean_a.receipt)),
                ]),
            )]),
            obj([(
                "stack",
                obj([
                    ("dev", Tree::Bool(false)),
                    ("lock", s(clean_a.lock)),
                    ("receipt", s(HEX_A)),
                ]),
            )]),
            obj([(
                "stack",
                obj([
                    ("dev", Tree::Bool(false)),
                    ("lock", s(clean_a.receipt)),
                    ("receipt", s(clean_a.receipt)),
                ]),
            )]),
            obj([
                ("stack", stack_identity_tree(&clean_a)),
                ("stack_receipt", s(HEX_B)),
            ]),
        ];
        for broken in partial_stacks {
            let err = parse_stored_stack(&broken, &clean_a, "legacy-test").unwrap_err();
            let env = fault_to_envelope(err, clean_a);
            assert_eq!(env.exit().code(), 3);
            assert_eq!(env.refusal().unwrap().code(), "FROB-REF-890");
        }

        // 6. Different catalog under same key and same clean stack -> FROB-REF-803 exit 7.
        let digest_other_cat = synthetic_run_digest(model_other, clean_a);
        let err_catalog = verify_and_build_replay(
            meta_clean.as_bytes(),
            &req,
            clean_a,
            model_other,
            0,
            digest_other_cat,
        )
        .unwrap_err();
        assert_refusal_803_envelope(err_catalog, clean_a);

        // 7. Conflicting request under same key retains FROB-REF-803 exit 7 (even across stacks).
        for caller in [clean_a, dev_a] {
            let err_conflict = verify_and_build_replay(
                meta_clean.as_bytes(),
                &req_conflict,
                caller,
                model_g1,
                0,
                digest_clean_a,
            )
            .unwrap_err();
            assert_refusal_803_envelope(err_conflict, caller);
        }

        // 8. Episode comparisons: matching clean reproduces, altered chunk gives digest-mismatch,
        // dev/changed-receipt/legacy episodes refuse with FROB-REF-890.
        let ep_clean = encode_episode_row(
            &run_clean_a,
            model_g1,
            clean_a,
            512,
            0,
            Tree::Arr(vec![n(16), n(15)]),
            Tree::Arr(chunks.clone()),
            DIGEST_1,
            sample_t0(),
        )
        .unwrap();
        assert!(matches!(
            verify_episode_for_comparison(
                ep_clean.as_bytes(),
                &run_clean_a,
                model_g1,
                clean_a,
                &chunks,
            )
            .unwrap(),
            EpisodeComparison::Reproduced
        ));

        let altered_chunks = sample_chunks(DIGEST_0, HEX_B);
        let EpisodeComparison::Mismatch(finding) = verify_episode_for_comparison(
            ep_clean.as_bytes(),
            &run_clean_a,
            model_g1,
            clean_a,
            &altered_chunks,
        )
        .unwrap() else {
            panic!("expected digest mismatch on chunk 1");
        };
        assert_eq!(
            finding.get("code").and_then(Tree::as_str),
            Some("digest-mismatch")
        );
        assert_eq!(finding.get("chunk").and_then(Tree::as_int53), Some(1));
        assert_eq!(
            finding.get("expected_digest").and_then(Tree::as_str),
            Some(DIGEST_1)
        );
        assert_eq!(
            finding.get("observed_digest").and_then(Tree::as_str),
            Some(HEX_B)
        );

        let ep_dev = encode_episode_row(
            &run_dev_a,
            model_g1,
            dev_a,
            512,
            0,
            Tree::Arr(vec![n(16), n(15)]),
            Tree::Arr(chunks.clone()),
            DIGEST_1,
            sample_t0(),
        )
        .unwrap();
        for (ep_bytes, ep_run, caller, exp_obs) in [
            (
                ep_clean.as_bytes(),
                run_clean_a.as_str(),
                dev_a,
                clean_a.receipt.to_string(),
            ),
            (
                ep_dev.as_bytes(),
                run_dev_a.as_str(),
                clean_a,
                dev_a.receipt.to_string(),
            ),
            (
                ep_dev.as_bytes(),
                run_dev_a.as_str(),
                dev_a,
                dev_a.receipt.to_string(),
            ),
            (
                ep_clean.as_bytes(),
                run_clean_a.as_str(),
                clean_b_same_lock,
                clean_a.receipt.to_string(),
            ),
        ] {
            let err = verify_episode_for_comparison(ep_bytes, ep_run, model_g1, caller, &chunks)
                .unwrap_err();
            assert_refusal_890_envelope(err, caller, &exp_obs, &caller.receipt.to_string());
        }

        // Legacy episode with no stack field refuses with FROB-REF-890.
        let legacy_ep = obj([
            ("run_id", s(&run_clean_a)),
            ("chunks", Tree::Arr(chunks.clone())),
        ])
        .to_canonical()
        .unwrap();
        let err_legacy_ep = verify_episode_for_comparison(
            legacy_ep.as_bytes(),
            &run_clean_a,
            model_g1,
            clean_a,
            &chunks,
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_legacy_ep,
            clean_a,
            "legacy:missing-stack-identity",
            &clean_a.receipt.to_string(),
        );
    }

    #[test]
    fn transactional_race_cancelled_writer_nokey_and_dev_first_run_leave_store_clean() {
        let clean_a = stack_id(HEX_A, LOCK_A, false);
        let dev_a = stack_id(HEX_A, LOCK_A, true);
        let model_g1 = "m:1111111111111111111111111111111111111111111111111111111111111111";
        let chunks = sample_chunks(DIGEST_0, DIGEST_1);

        // Minimal transactional store exercising both fast-path lookup and in-transaction second lookup.
        #[derive(Clone, Default, PartialEq, Eq)]
        struct Store {
            meta: BTreeMap<String, Vec<u8>>,
            episode: BTreeMap<String, Vec<u8>>,
            run: BTreeMap<String, Vec<u8>>,
        }

        let run_step = |store: &mut Store,
                        req: &ResolvedRequest,
                        stack: StackIdentity,
                        trace: &str,
                        cancelled: bool,
                        mut race_hook: Box<dyn FnMut(&mut Store)>|
         -> Result<Envelope, HandlerFault> {
            let run_digest = synthetic_run_digest(model_g1, stack);
            let run_id = format!("r:{run_digest}");
            let ep_key = format!("{run_id}/0/0");
            let meta_key = req.common.idempotency_key.clone();

            // Committed fast path.
            if let Some(k) = &meta_key
                && let Some(stored) = store.meta.get(k)
            {
                return verify_and_build_replay(stored, req, stack, model_g1, 0, run_digest);
            }

            // Simulate competing writer committing between fast path and write transaction.
            race_hook(store);

            // In-transaction staging (commit only if all checks pass).
            let mut staged = store.clone();
            if let Some(k) = &meta_key
                && let Some(stored) = staged.meta.get(k)
            {
                return verify_and_build_replay(stored, req, stack, model_g1, 0, run_digest);
            }
            let previous = staged.episode.get(&ep_key).cloned();
            let mut reproduced = false;
            let mut state = if cancelled { "cancelled" } else { "completed" };
            if !cancelled && let Some(bytes) = &previous {
                match verify_episode_for_comparison(bytes, &run_id, model_g1, stack, &chunks)? {
                    EpisodeComparison::Reproduced => reproduced = true,
                    EpisodeComparison::Mismatch(_) => state = "determinism-violated",
                }
            }
            if previous.is_none() || state == "determinism-violated" {
                staged.run.insert(
                    run_id.clone(),
                    obj([
                        ("run_id", s(&run_id)),
                        ("stack", stack_identity_tree(&stack)),
                        ("state", s(state)),
                    ])
                    .to_canonical()
                    .unwrap()
                    .as_bytes()
                    .to_vec(),
                );
            }
            if !cancelled && previous.is_none() {
                let ep = encode_episode_row(
                    &run_id,
                    model_g1,
                    stack,
                    512,
                    0,
                    Tree::Arr(vec![n(16), n(15)]),
                    Tree::Arr(chunks.clone()),
                    DIGEST_1,
                    sample_t0(),
                )?;
                staged.episode.insert(ep_key, ep.as_bytes().to_vec());
            }
            let res = sample_result(&run_id, trace, reproduced, cancelled, chunks.clone());
            let env = build_answer(&res, 0, model_g1, run_digest, stack)?;
            if let Some(k) = meta_key {
                let rec = encode_meta_receipt(req.digest, stack, model_g1, 0, &run_id, res)?;
                staged.meta.insert(k, rec.as_bytes().to_vec());
            }
            *store = staged;
            Ok(env)
        };

        // A. Dev-only first run succeeds and is clearly marked stack_dev=true.
        let mut store = Store::default();
        let req_dev1 = resolved_request(Some("k-dev"), "2");
        let dev_first = run_step(
            &mut store,
            &req_dev1,
            dev_a,
            TRACE_1,
            false,
            Box::new(|_| {}),
        )
        .unwrap();
        let dev_first_read = read_envelope(dev_first.to_canonical().unwrap().as_bytes()).unwrap();
        assert!(dev_first_read.stack_dev());
        assert_eq!(dev_first_read.stack_receipt(), dev_a.receipt);
        assert_eq!(
            dev_first_read
                .tree()
                .get("result")
                .and_then(|r| r.get("reproduced"))
                .and_then(Tree::as_bool),
            Some(false)
        );

        // B. Second dev run (no-key path!) hits dev episode -> FROB-REF-890, store unchanged.
        let before_dev2 = store.clone();
        let req_nokey = resolved_request(None, "2");
        let err_dev_nokey = run_step(
            &mut store,
            &req_nokey,
            dev_a,
            TRACE_2,
            false,
            Box::new(|_| {}),
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_dev_nokey,
            dev_a,
            &dev_a.receipt.to_string(),
            &dev_a.receipt.to_string(),
        );
        assert!(
            store == before_dev2,
            "refused dev-to-dev no-key run must not mutate store"
        );

        // C. Clean no-key run gets its own RunId (reproduced=false), then second clean no-key reproduces.
        let clean_nokey_1 = run_step(
            &mut store,
            &req_nokey,
            clean_a,
            TRACE_1,
            false,
            Box::new(|_| {}),
        )
        .unwrap();
        assert_eq!(
            read_envelope(clean_nokey_1.to_canonical().unwrap().as_bytes())
                .unwrap()
                .tree()
                .get("result")
                .and_then(|r| r.get("reproduced"))
                .and_then(Tree::as_bool),
            Some(false)
        );
        let clean_nokey_2 = run_step(
            &mut store,
            &req_nokey,
            clean_a,
            TRACE_2,
            false,
            Box::new(|_| {}),
        )
        .unwrap();
        assert_eq!(
            read_envelope(clean_nokey_2.to_canonical().unwrap().as_bytes())
                .unwrap()
                .tree()
                .get("result")
                .and_then(|r| r.get("reproduced"))
                .and_then(Tree::as_bool),
            Some(true)
        );

        // D. Cancelled writer: leaves no episode for its fresh run, tags receipt with stack,
        // refuses cross-stack replay, and replays cleanly on same stack with exit 2.
        let mut cancel_store = Store::default();
        let req_cancel = resolved_request(Some("k-cancel"), "2");
        let cancelled_env = run_step(
            &mut cancel_store,
            &req_cancel,
            clean_a,
            TRACE_1,
            true,
            Box::new(|_| {}),
        )
        .unwrap();
        assert_eq!(cancelled_env.exit().code(), 2);
        assert!(cancel_store.episode.is_empty());
        let before_cross = cancel_store.clone();
        let err_cross_cancel = run_step(
            &mut cancel_store,
            &req_cancel,
            dev_a,
            TRACE_2,
            false,
            Box::new(|_| {}),
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_cross_cancel,
            dev_a,
            &clean_a.receipt.to_string(),
            &dev_a.receipt.to_string(),
        );
        assert!(cancel_store == before_cross);
        let replayed_cancel = run_step(
            &mut cancel_store,
            &req_cancel,
            clean_a,
            TRACE_2,
            false,
            Box::new(|_| {}),
        )
        .unwrap();
        assert_eq!(replayed_cancel.exit().code(), 2);
        assert_eq!(
            read_envelope(replayed_cancel.to_canonical().unwrap().as_bytes())
                .unwrap()
                .tree()
                .get("idempotent_replay")
                .and_then(Tree::as_bool),
            Some(true)
        );

        // E. Transaction race: fast path misses, racing DEV writer commits same key before txn,
        // CLEAN caller hits in-transaction second lookup -> FROB-REF-890 and winner stays intact.
        let mut race_store = Store::default();
        let req_race = resolved_request(Some("k-race"), "2");
        let dev_run_id = format!("r:{}", synthetic_run_digest(model_g1, dev_a));
        let dev_winner_meta = encode_meta_receipt(
            req_race.digest,
            dev_a,
            model_g1,
            0,
            &dev_run_id,
            sample_result(&dev_run_id, TRACE_1, false, false, chunks.clone()),
        )
        .unwrap();
        let expected_winner_bytes = dev_winner_meta.as_bytes().to_vec();
        let injected = expected_winner_bytes.clone();
        let err_race = run_step(
            &mut race_store,
            &req_race,
            clean_a,
            TRACE_2,
            false,
            Box::new(move |s| {
                s.meta.insert("k-race".to_owned(), injected.clone());
            }),
        )
        .unwrap_err();
        assert_refusal_890_envelope(
            err_race,
            clean_a,
            &dev_a.receipt.to_string(),
            &clean_a.receipt.to_string(),
        );
        assert_eq!(race_store.meta.get("k-race"), Some(&expected_winner_bytes));
        assert!(race_store.run.is_empty());
        assert!(race_store.episode.is_empty());
    }
}
