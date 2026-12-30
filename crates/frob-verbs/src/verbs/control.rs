//! Embedded synthetic controllers and single-task evaluations.
//! Every rollout is admitted and metered using the local referee path.

// Refusals cross the handler ABI by value, matching sim.run.
#![allow(clippy::result_large_err)]

#[path = "control/auto.rs"]
pub(super) mod auto;
#[path = "control/episodes.rs"]
mod episodes;
#[path = "control/plant.rs"]
mod plant;
#[path = "control/run.rs"]
mod run;
#[path = "control/symmetry.rs"]
pub(super) mod symmetry;
#[path = "control/synth.rs"]
mod synth;
#[cfg(test)]
#[path = "control/tests.rs"]
mod tests;

use frob_control::symmetry::{Error, fixtures::Fixture};
use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, Scope, TierMeet};
use frob_core::id::Blake3;
use std::sync::Arc;

use super::sim_run::stack_guard::unmapped;
use crate::dispatch::{
    DispatchCx, HandlerContext, HandlerTable, Preflight, ProgressEmit, ResolvedRequest,
    in_process::{CheckedHandler, EstimatingHandler, FnHandler},
};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::operator::argument_fields;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("control.show", Arc::new(FnHandler(show)));
    table.register(
        "control.symmetry",
        Arc::new(CheckedHandler(symmetry::prepare)),
    );
    table.register("control.synth", Arc::new(CheckedHandler(synth::prepare)));
    let plan = |req: &ResolvedRequest| {
        let given = |name| req.args.get(name).is_some();
        given("cells") || given("mission")
    };
    let handler = EstimatingHandler(CheckedHandler(prepare), plan);
    table.register("eval.run", Arc::new(handler));
}

fn invalid(field: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(field, required);
    fields.observed = observed.into();
    fields.required = required.into();
    HandlerFault::Refused {
        code: "FROB-REF-802".into(),
        fields,
    }
}

fn controller(req: &ResolvedRequest) -> Result<Fixture, HandlerFault> {
    let spec = req
        .args
        .get("controller")
        .and_then(Tree::as_str)
        .unwrap_or_default();
    if spec.starts_with("c:") {
        Fixture::lookup(spec)
    } else {
        Fixture::load(spec)
    }
    .map_err(|e| match e {
        Error::Refused(r) => HandlerFault::Refused {
            code: r.code.as_str().into(),
            fields: RefusalFields::of(&r),
        },
        e => unmapped(e),
    })
}

fn answer(
    verb: &str,
    fixture: &Fixture,
    digest: Blake3,
    seed: Option<u64>,
    result: JsonBody,
) -> Result<Envelope, HandlerFault> {
    let tier = if seed.is_some() {
        TierMeet::Referee
    } else {
        TierMeet::Static
    };
    let det = if seed.is_some() && fixture.terrain().is_some() {
        DetClass::D2PerBackend
    } else {
        DetClass::D0Exact
    };
    let claims = ClaimProduct::synthetic_leaf(
        ClaimKind::KnownAnswer,
        InputRef::new(digest, "/result"),
        Scope::default(),
        tier,
        det,
        FlagSet::new(),
    );
    let mut evidence = EvidenceBlock::from_claim_product(&claims, &fixture.model_id().to_string())
        .map_err(unmapped)?;
    if let Some(seed) = seed {
        evidence = evidence.with_seed(seed);
    }
    Envelope::completed(verb, result, evidence, Cost::ZERO).map_err(unmapped)
}

fn show(
    _: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    inspect(req)
}

fn inspect(req: &ResolvedRequest) -> Result<Envelope, HandlerFault> {
    let fixture = controller(req)?;
    answer(
        &req.verb,
        &fixture,
        fixture.id().0,
        None,
        JsonBody::from_term(&fixture).map_err(unmapped)?,
    )
}

pub(super) fn prepare(
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    frob_fsim::require(&[frob_fsim::Group::Referee]).map_err(|r| HandlerFault::Refused {
        code: "FROB-REF-790".into(),
        fields: RefusalFields::of(&r),
    })?;
    if req.args.get("cells").is_some() {
        return super::cells::prepare(req, ctx);
    }
    if req.args.get("mission").is_some() {
        return super::cells::study::prepare(req, ctx);
    }
    let meter = ctx.meter();
    run::prepare_at(req, meter.path())
}
