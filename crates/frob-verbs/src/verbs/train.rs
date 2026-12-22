//! Static policy admission for the native flat-velocity task. This handler
//! builds the actual architecture without a rollout, a device or a job.
#![allow(clippy::result_large_err)]

#[path = "train/symmetry.rs"]
mod symmetry;
#[cfg(test)]
#[path = "train/tests.rs"]
mod tests;

use crate::dispatch::{
    HandlerContext, HandlerTable, Preflight, ResolvedRequest,
    in_process::{CheckedHandler, FnHandler},
};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, RefusalFields, Tree};
use crate::handlers::sim_run::stack_guard::{num, object, text, unmapped};
use crate::operator::argument_fields;
use frob_algebra::group::{
    context::{Breaker, ObsGroup},
    quad::{Cohort, observations},
};
use frob_core::evidence::{ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, Scope, TierMeet};
use frob_core::id::hash_blob;
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use frob_learn::policy::augmentation::{self, Trivial, Tying, velocity};
#[cfg(feature = "frontier-equivariant")]
use frob_learn::policy::equivariant::{self, Architecture, Request};
use std::sync::Arc;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("train.start", Arc::new(CheckedHandler(prepare)));
    table.register("analyze.symmetry", Arc::new(FnHandler(symmetry::inspect)));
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

fn refused(r: Refusal) -> HandlerFault {
    HandlerFault::Refused {
        code: r.code.as_str().into(),
        fields: RefusalFields::of(&r),
    }
}

fn unavailable(mechanism: &str) -> HandlerFault {
    refused(Refusal::new(
        RefusalCode::FrobRef724,
        format!("not-linked: {mechanism} (Solid)"),
        "/mechanism",
        mechanism,
        "a linked CPU implementation",
        "",
        RetryPolicy::Never,
        vec![
            Repair::new("frob capabilities --json"),
            Repair::new("Use --dry-run with the native flat-velocity task"),
        ],
    ))
}

fn trivial(cohort: Cohort, tying: Tying) -> HandlerFault {
    refused(Refusal::new(
        Trivial::CODE,
        format!("{}: no nontrivial symmetry remains to tie", Trivial::SLUG),
        Trivial::POINTER,
        if tying == Tying::Augmentation {
            Trivial::OBSERVED
        } else {
            "obs order 1"
        },
        Trivial::REQUIRED,
        "",
        RetryPolicy::AfterChange,
        vec![
            Repair::new(Trivial::REPAIRS[0]),
            Repair::with_detail(
                format!(
                    "frob analyze symmetry {} --task flat-velocity --json",
                    cohort.name()
                ),
                "Remove the reported design or task asymmetry, then repeat the training request.",
            ),
        ],
    ))
}

#[cfg(feature = "frontier-equivariant")]
fn check_group(cohort: Cohort, observed: &ObsGroup, request: Request) -> Result<(), HandlerFault> {
    equivariant::admit(observed, request).map_err(|reason| match reason {
        equivariant::Error::Trivial => trivial(cohort, Tying::Equivariant),
        equivariant::Error::NotObserved { generator, requested, observed: order, breaker } => {
            let field = symmetry::field(breaker);
            refused(Refusal::new(
                RefusalCode::FrobRef161,
                format!("{} moves {field}. Requested {} of order {requested}, observation group {} of order {order}.",
                    symmetry::ELEMENTS[generator],
                    equivariant::group_name(observed.mechanical().elements()),
                    equivariant::group_name(observed.elements())),
                "group", requested.to_string(), order.to_string(), "group order",
                RetryPolicy::AfterChange,
                vec![
                    Repair::with_detail("Use --group obs", "Restrict tying to the observation group Γ_obs."),
                    Repair::new("Declare the invariance on the design with assert-symmetry and check it with the metamorphic equivariance test"),
                ],
            ))
        }
        e => unmapped(e),
    })
}

fn resolve(req: &ResolvedRequest) -> Result<(Cohort, ObsGroup), HandlerFault> {
    let name = req
        .args
        .get("design")
        .and_then(Tree::as_str)
        .unwrap_or_default();
    let task = req
        .args
        .get("task")
        .and_then(Tree::as_str)
        .unwrap_or("flat-velocity");
    if task != "flat-velocity" {
        return Err(unavailable("task outside the native flat-velocity profile"));
    }
    let cohort = Cohort::named(name).ok_or_else(|| unavailable("unsupported planar design"))?;
    Ok((cohort, observations(cohort).map_err(unmapped)?))
}

fn answer(req: &ResolvedRequest, obs: &ObsGroup, result: Tree) -> Result<Envelope, HandlerFault> {
    let digest = hash_blob(result.to_canonical().map_err(unmapped)?.as_bytes());
    let claims = ClaimProduct::synthetic_leaf(
        ClaimKind::Parity,
        InputRef::new(digest, "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    let evidence =
        EvidenceBlock::from_claim_product(&claims, obs.key().model.as_str()).map_err(unmapped)?;
    Envelope::completed(
        &req.verb,
        JsonBody::from_term(&result).map_err(unmapped)?,
        evidence,
        Cost::ZERO,
    )
    .map_err(unmapped)
}

fn widths(network: &str, order: usize) -> Result<Vec<usize>, HandlerFault> {
    let bad = || {
        invalid(
            "network",
            network,
            "mlp:<positive widths> with at most 16 layers of width at most 1024 after expansion",
        )
    };
    let raw = network.strip_prefix("mlp:").ok_or_else(bad)?;
    if raw.len() > 80 {
        return Err(bad());
    }
    let widths = raw
        .split(',')
        .map(|item| {
            if !item.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            item.parse::<usize>()
                .ok()
                .filter(|x| (1..=1024 / order).contains(x))
                .ok_or_else(bad)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if widths.len() > 16 {
        return Err(bad());
    }
    Ok(widths)
}

fn counts(
    obs: &ObsGroup,
    copies: &[usize],
    tying: Tying,
    sigma: f64,
) -> Result<(usize, Vec<usize>, Vec<usize>), HandlerFault> {
    #[cfg(not(feature = "frontier-equivariant"))]
    let _ = (tying, sigma);
    #[cfg(feature = "frontier-equivariant")]
    if tying.tied() {
        let net = Architecture::new(obs, obs, &velocity::action_law(sigma), copies)
            .map_err(|e| invalid("network", "mlp", &e.to_string()))?;
        let layers = net.actor().layers();
        let weights = layers[1..layers.len() - 1]
            .iter()
            .map(|layer| layer.weights())
            .collect();
        return Ok((
            net.manifest().free_parameters,
            weights,
            copies
                .iter()
                .map(|k| k * obs.elements().elements().len())
                .collect(),
        ));
    }
    let mut total = 0;
    let mut previous = obs.key().sensors.len();
    for &size in copies {
        total += 2 * (previous + 1) * size;
        previous = size;
    }
    total += (previous + 1) * (obs.key().actuators.len() + 1);
    Ok((
        total,
        copies.windows(2).map(|w| w[0] * w[1]).collect(),
        copies.to_vec(),
    ))
}

struct PreparedTrain {
    cohort: Cohort,
    obs: ObsGroup,
    tying: Tying,
    group_label: String,
    network: String,
    copies: Vec<usize>,
    sigma: f64,
    training_elements: Vec<usize>,
    defaults: Vec<Tree>,
}

fn prepare_parts(req: &ResolvedRequest) -> Result<PreparedTrain, HandlerFault> {
    let arg = |key| req.args.get(key).and_then(Tree::as_str);
    let (cohort, obs) = resolve(req)?;
    // Cargo can unify learner features through a different workspace
    // dependency. Only the verb's own Frontier switch authorizes this row.
    #[cfg(not(feature = "frontier-equivariant"))]
    if arg("tying") == Some("equivariant") {
        return Err(unavailable("equivariant network"));
    }
    let tying = arg("tying")
        .unwrap_or("none")
        .parse::<Tying>()
        .map_err(|e| invalid("tying", arg("tying").unwrap_or_default(), &e.to_string()))?;
    if let Some(group) = arg("group")
        && !tying.tied()
    {
        return Err(invalid("group", group, "--tying equivariant"));
    }
    #[cfg(feature = "frontier-equivariant")]
    if tying.tied() {
        check_group(
            cohort,
            &obs,
            if arg("group") == Some("mech") {
                Request::Mech
            } else {
                Request::Obs
            },
        )?;
    }
    let network = arg("network").unwrap_or("mlp:24");
    let order = if tying.tied() {
        obs.elements().elements().len()
    } else {
        1
    };
    let copies = widths(network, order)?;
    let plan = velocity::Plan {
        cohort,
        hidden: copies[0] * order,
        ..Default::default()
    };
    let admitted = velocity::preview(0, tying, &plan).map_err(|e| match e {
        augmentation::Error::Trivial(_) => trivial(cohort, tying),
        other => invalid("tying", tying.as_str(), &other.to_string()),
    })?;
    if !req
        .args
        .get("dry_run")
        .and_then(Tree::as_bool)
        .unwrap_or(false)
    {
        return Err(unavailable("train.start job execution"));
    }
    let mut defaults = Vec::new();
    for k in ["algo", "tying", "network"] {
        if req.args.get(k).is_none() {
            defaults.push(text(k));
        }
    }
    if tying.tied() && arg("group").is_none() {
        defaults.push(text("group"));
    }
    let group_label = arg("group")
        .unwrap_or(if tying.tied() { "obs" } else { "none" })
        .to_owned();
    Ok(PreparedTrain {
        cohort,
        obs,
        tying,
        group_label,
        network: network.to_owned(),
        copies,
        sigma: plan.sigma,
        training_elements: admitted.elements().to_vec(),
        defaults,
    })
}

fn prepare(req: &ResolvedRequest, _: &HandlerContext<'_>) -> Result<Preflight, HandlerFault> {
    let prepared = prepare_parts(req)?;
    Ok(Preflight::Prepared(Box::new(move |_, req, _, _| {
        finish_admit(req, prepared)
    })))
}

#[cfg(test)]
fn admit(req: &ResolvedRequest) -> Result<Envelope, HandlerFault> {
    let prepared = prepare_parts(req)?;
    finish_admit(req, prepared)
}

fn finish_admit(req: &ResolvedRequest, prepared: PreparedTrain) -> Result<Envelope, HandlerFault> {
    let PreparedTrain {
        cohort,
        obs,
        tying,
        group_label,
        network,
        copies,
        sigma,
        training_elements,
        defaults,
    } = prepared;
    let (free, hidden_weights, expanded_widths) = counts(&obs, &copies, tying, sigma)?;
    answer(
        req,
        &obs,
        object([
            ("design", text(cohort.name())),
            ("task", text("flat-velocity")),
            ("algo", text("ppo")),
            ("network", text(&network)),
            ("tying", text(tying.as_str())),
            ("group", text(&group_label)),
            ("obs", symmetry::group(obs.elements().elements())),
            (
                "mech",
                symmetry::group(obs.mechanical().elements().elements()),
            ),
            (
                "training_elements",
                Tree::Arr(training_elements.iter().map(num).collect()),
            ),
            ("free_parameters", num(free)),
            (
                "hidden_weights",
                Tree::Arr(hidden_weights.iter().map(num).collect()),
            ),
            (
                "expanded_widths",
                Tree::Arr(expanded_widths.iter().map(num).collect()),
            ),
            ("defaults", Tree::Arr(defaults)),
            ("empirical_check", text("pending-physical-collection")),
            ("dry_run", Tree::Bool(true)),
            ("job_created", Tree::Bool(false)),
        ]),
    )
}
