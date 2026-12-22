//! Exact planar velocity analysis. Every reported edit is reapplied to
//! the calibrated layout and rediscovered before predicting its effect.

use super::*;
use crate::dispatch::{DispatchCx, ProgressEmit};
use frob_algebra::{
    SignedPermOp,
    group::context::{Anchor, Frame, Placement},
};
use frob_control::symmetry::equivariance::fixed_subspace;

pub(super) const ELEMENTS: [&str; 4] = ["e", "m_lr", "m_fa", "r"];

pub(super) fn field(reason: Breaker) -> &'static str {
    match reason {
        Breaker::Calibration => "front lidar at /calibration/4",
        Breaker::Payload => "one-sided load at /payload/0",
        _ => "task or design evidence",
    }
}

pub(super) fn group(indices: &[usize]) -> Tree {
    let name = match indices.len() {
        4 => "C2xC2",
        2 => "C2",
        _ => "identity",
    };
    let entries = |items: &[usize]| Tree::Arr(items.iter().map(|&g| text(ELEMENTS[g])).collect());
    let generators = if indices.len() == 4 {
        &indices[1..3]
    } else {
        &indices[1..]
    };
    object([
        ("order", num(indices.len())),
        ("name", text(name)),
        ("elements", entries(indices)),
        ("generators", entries(generators)),
    ])
}

fn representation(op: &SignedPermOp, roles: &[&str]) -> Tree {
    object([
        ("roles", Tree::Arr(roles.iter().map(text).collect())),
        ("permutation", Tree::Arr(op.perm.iter().map(num).collect())),
        ("signs", Tree::Arr(op.signs.iter().map(num).collect())),
    ])
}

fn placement(p: Placement) -> Result<Tree, HandlerFault> {
    let Anchor::Grid(xyz) = p.at else {
        return Err(unmapped("non-grid planar placement"));
    };
    let facing = p.facing.map_or(Tree::Null, |axis| {
        object([("axis", num(axis.axis)), ("sign", num(axis.sign))])
    });
    Ok(object([
        ("at_um", Tree::Arr(xyz.into_iter().map(num).collect())),
        ("facing", facing),
        ("card", text(p.card.to_hex())),
    ]))
}

fn edit(
    path: &str,
    frame: Frame,
    old: Placement,
    replacement: Placement,
) -> Result<Tree, HandlerFault> {
    let moved = frame
        .placement(&old)
        .ok_or_else(|| unmapped("non-grid image"))?;
    Ok(object([
        ("op", text("replace")),
        ("path", text(path)),
        ("current", placement(old)?),
        ("image", placement(moved)?),
        ("value", placement(replacement)?),
    ]))
}

fn repair(observed: &ObsGroup, g: usize) -> Result<(usize, Tree), HandlerFault> {
    let frame = Frame::new(observed.elements().parent(), g).map_err(unmapped)?;
    let mut key = observed.key().clone();
    let mut edits = Vec::new();
    let calibration = key
        .calibration
        .as_mut()
        .ok_or_else(|| unmapped("no calibration"))?;
    if !frame.fixes(calibration) {
        let symmetric = observations(Cohort::Symmetric).map_err(unmapped)?;
        let centered = *symmetric
            .key()
            .calibration
            .as_ref()
            .and_then(|c| c.get(4))
            .ok_or_else(|| unmapped("missing centered sensor"))?;
        let current = calibration
            .get_mut(4)
            .ok_or_else(|| unmapped("missing lidar"))?;
        edits.push(edit("/calibration/4", frame, *current, centered)?);
        *current = centered;
    }
    let payload = key
        .payload
        .as_mut()
        .ok_or_else(|| unmapped("unknown load"))?;
    if !frame.fixes(payload) {
        let p = payload
            .first_mut()
            .ok_or_else(|| unmapped("expected load"))?;
        let centered = Placement {
            at: Anchor::Grid([0; 3]),
            ..*p
        };
        edits.push(edit("/payload/0", frame, *p, centered)?);
        *p = centered;
    }
    let fixed = observed
        .mechanical()
        .clone()
        .observe(key)
        .map_err(unmapped)?;
    if edits.is_empty() || !fixed.elements().contains(g) {
        return Err(unmapped(
            "proposed edit does not restore the reported element",
        ));
    }
    let why = observed
        .breaker(g)
        .ok_or_else(|| unmapped("missing exclusion"))?;
    Ok((
        edits.len(),
        object([
            ("element", text(ELEMENTS[g])),
            ("field", text(field(why))),
            ("rank", num(edits.len())),
            ("edits", Tree::Arr(edits)),
            ("predicted_obs", group(fixed.elements().elements())),
        ]),
    ))
}

pub(super) fn inspect(
    _: &DispatchCx,
    req: &ResolvedRequest,
    _: &HandlerContext<'_>,
    _: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    report(req)
}

pub(super) fn report(req: &ResolvedRequest) -> Result<Envelope, HandlerFault> {
    let (cohort, obs) = resolve(req)?;
    let rank = req
        .args
        .get("near_rank")
        .and_then(Tree::as_int53)
        .unwrap_or(2);
    let mut maps = Vec::new();
    let mut ties = Vec::new();
    let mut breakers = Vec::new();
    let mut near = Vec::new();
    let mut route = Vec::new();
    for &g in obs.mechanical().elements().elements() {
        let element = text(ELEMENTS[g]);
        route.push(object([
            ("element", element.clone()),
            ("method", text("exact-field-arithmetic")),
        ]));
        if !obs.elements().contains(g) {
            let (size, report) = repair(&obs, g)?;
            if size as i64 <= rank {
                near.push(report.clone());
            }
            breakers.push(report);
            continue;
        }
        let (o, a) = obs.channels(g).map_err(unmapped)?;
        maps.push(object([
            ("element", element.clone()),
            (
                "observations",
                representation(o, &cohort.observation_names()),
            ),
            ("actions", representation(a, &cohort.action_names())),
        ]));
        if g == 0 {
            continue;
        }
        let basis = fixed_subspace(a).map_err(unmapped)?;
        let vector = |terms: &Vec<(usize, i8)>| {
            Tree::Arr(
                terms
                    .iter()
                    .map(|&(channel, sign)| {
                        object([("channel", num(channel)), ("sign", num(sign))])
                    })
                    .collect(),
            )
        };
        ties.push(object([
            ("element", element),
            ("dimension", num(basis.len())),
            ("basis", Tree::Arr(basis.iter().map(vector).collect())),
        ]));
    }
    let next = Tree::Arr(
        breakers
            .iter()
            .filter_map(|b| b.get("edits").cloned())
            .collect(),
    );
    answer(
        req,
        &obs,
        object([
            ("design", text(cohort.name())),
            ("task", text("flat-velocity")),
            ("mech", group(obs.mechanical().elements().elements())),
            ("obs", group(obs.elements().elements())),
            (
                "obs_scope",
                text("calibrated planar task channels before physical collection"),
            ),
            ("representations", Tree::Arr(maps)),
            ("breakers", Tree::Arr(breakers)),
            ("near_symmetries", Tree::Arr(near)),
            ("forced_ties", Tree::Arr(ties)),
            ("route", Tree::Arr(route)),
            ("next_actions", next),
        ]),
    )
}
