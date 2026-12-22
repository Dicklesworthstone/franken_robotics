//! Read the actual controller intersection. Dynamic event checks use a
//! separately admitted, finite compliant step budget on the CPU.

use super::*;
use crate::handlers::sim_run::stack_guard::{num, object, text};
use frob_control::symmetry::{
    equivariance::EquivarianceMode,
    event::{Landing, LandingMode, Laws, Pair, Side, Verdict},
    fixtures::{Scene, leg_design},
    use_group::{Stabilizer, UseGroup},
};
use frob_core::evidence::FastTier;
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use std::{cell::Cell, path::Path};

#[cfg(test)]
#[path = "symmetry/tests.rs"]
mod tests;

const ELEMENTS: [&str; 4] = ["e", "m_lr", "m_fa", "r"];

fn group(gs: &[usize]) -> Tree {
    Tree::Arr(gs.iter().map(|&g| text(ELEMENTS[g])).collect())
}

fn physical() -> Result<Tree, HandlerFault> {
    let base = leg_design("quad-sym").map_err(unmapped)?;
    let mut maps = Vec::new();
    let gs = base.mechanical().elements().elements();
    for &g in gs {
        let map = frob_control::symmetry::parity::Action::new(&base, g).map_err(unmapped)?;
        let p = map.cartesian().map_err(unmapped)?;
        let mut rows = [[0i64; 3]; 3];
        for (j, e) in [[1, 0, 0], [0, 1, 0], [0, 0, 1]].into_iter().enumerate() {
            let col = p
                .polar_exact(e)
                .ok_or_else(|| unmapped("non-grid mirror"))?;
            for i in 0..3 {
                rows[i][j] = col[i];
            }
        }
        let joints = map.positions();
        maps.push(object([
            ("name", text(ELEMENTS[g])),
            ("det", num(p.parity().sign())),
            (
                "matrix",
                Tree::Arr(
                    rows.iter()
                        .map(|row| Tree::Arr(row.iter().map(num).collect()))
                        .collect(),
                ),
            ),
            (
                "body_perm",
                Tree::Arr(map.sites().iter().map(num).collect()),
            ),
            (
                "joint_perm",
                Tree::Arr(joints.perm.iter().map(num).collect()),
            ),
            (
                "joint_signs",
                Tree::Arr(joints.signs.iter().map(num).collect()),
            ),
        ]));
    }
    Ok(object([
        ("order", num(gs.len())),
        ("elements", group(gs)),
        ("generators", group(&[1, 2])),
        ("actions", Tree::Arr(maps)),
    ]))
}

fn observation(p: &UseGroup) -> Result<Tree, HandlerFault> {
    let obs = p.observed().group();
    let mut broken = Vec::new();
    for &g in obs.mechanical().elements().elements() {
        if obs.elements().contains(g) {
            continue;
        }
        let cause = obs
            .breaker(g)
            .ok_or_else(|| unmapped("missing observation breaker"))?;
        let cause = format!("{cause:?}");
        let (component, edit) = match cause.as_str() {
            "Soles" => ("sole", "match-contact-cards"),
            "Calibration" => ("lidar", "add-reflected-mount"),
            "Payload" => ("payload", "center-payload"),
            _ => return Err(unmapped("unexpected fixture observation breaker")),
        };
        broken.push(object([
            ("element", text(ELEMENTS[g])),
            ("breaker", text(component)),
            (
                "edit",
                object([("op", text(edit)), ("component", text(component))]),
            ),
        ]));
    }
    Ok(object([
        ("elements", group(obs.elements().elements())),
        ("breakers", Tree::Arr(broken)),
    ]))
}

fn stages(p: &UseGroup) -> Tree {
    Tree::Obj(
        p.stages()
            .iter()
            .map(|stage| {
                let name = match stage.stabilizer {
                    Stabilizer::Gravity => "gravity",
                    Stabilizer::Boundary => "boundary",
                    Stabilizer::Contact => "contact",
                    Stabilizer::ContactSequence => "sequence",
                    Stabilizer::Twist => "twist",
                };
                let removed: Vec<_> = stage.removed.iter().map(|&(g, _)| g).collect();
                let witnesses = stage
                    .removed
                    .iter()
                    .map(|&(g, w)| {
                        object([
                            ("element", text(ELEMENTS[g])),
                            ("reason", text(format!("{w:?}"))),
                        ])
                    })
                    .collect();
                (
                    name.into(),
                    object([
                        ("elements", group(stage.fixed.elements())),
                        ("remaining", group(stage.remaining.elements())),
                        ("removed", group(&removed)),
                        ("witnesses", Tree::Arr(witnesses)),
                    ]),
                )
            })
            .collect(),
    )
}

fn event(p: Pair) -> Tree {
    let mut record = vec![
        ("generator".into(), text(p.generator)),
        ("event".into(), text("touchdown")),
        ("source".into(), text(p.source)),
        ("image".into(), text(p.image)),
        ("source_law".into(), text(p.source_law)),
        ("image_law".into(), text(p.image_law)),
        ("original_norm".into(), num(p.original_norm.value())),
        ("image_norm".into(), num(p.image_norm.value())),
    ];
    match p.verdict {
        Verdict::Flagged {
            side,
            transversality_norm,
        } => record.extend([
            ("status".into(), text("flagged")),
            ("reason".into(), text("grazing")),
            (
                "side".into(),
                text(match side {
                    Side::Original => "original",
                    Side::Image => "image",
                }),
            ),
            (
                "transversality_norm".into(),
                num(transversality_norm.value()),
            ),
        ]),
        Verdict::Pass(m) | Verdict::Fail(m) => record.extend([
            (
                "status".into(),
                text(if matches!(p.verdict, Verdict::Pass(_)) {
                    "pass"
                } else {
                    "fail"
                }),
            ),
            ("residual".into(), num(m.residual.value())),
            ("tolerance".into(), num(m.tolerance.value())),
            ("predicted".into(), num(m.predicted.value())),
            ("realized".into(), num(m.realized.value())),
            (
                "largest".into(),
                object([
                    ("row", num(m.largest.row)),
                    ("column", num(m.largest.column)),
                    ("value", num(m.largest.value.value())),
                ]),
            ),
        ]),
    }
    Tree::Obj(record)
}

fn landing(
    cx: &DispatchCx,
    model: &Landing,
    path: &Path,
    steps: &Cell<u64>,
) -> Result<Vec<Pair>, HandlerFault> {
    let result = model.check_metered(Laws::Exchange, LandingMode::Physical, &|| {
        if steps.get() >= Landing::MAX_STEPS || cx.is_cancelled() {
            return false;
        }
        steps.set(steps.get() + 1);
        true
    });
    if steps.get() > 0 {
        let mut ledger = frob_chronicle::m0::open(path).map_err(unmapped)?;
        let mut txn = ledger.begin().map_err(unmapped)?;
        crate::envelope_meter::stepped(&mut txn, steps.get()).map_err(unmapped)?;
        txn.commit().map_err(unmapped)?;
    }
    result.map_err(unmapped)
}

struct PreparedSymmetry {
    design: String,
    task: String,
    model: Option<Landing>,
    context: UseGroup,
    mode: &'static str,
}

fn prepare_parts(req: &ResolvedRequest) -> Result<PreparedSymmetry, HandlerFault> {
    if req.common.estimate_only {
        return Err(invalid("estimate_only", "true", "a symmetry read"));
    }
    let arg = |key| req.args.get(key).and_then(Tree::as_str);
    let design = arg("design").unwrap_or_default();
    let task = arg("task").unwrap_or("stand");
    let model = if arg("events") == Some("landing") {
        check_budget(req).map_err(|r| HandlerFault::Refused {
            code: r.code.as_str().into(),
            fields: RefusalFields::of(&r),
        })?;
        Some(Landing::load(design, task).map_err(|e| invalid("task", task, &e.to_string()))?)
    } else {
        None
    };
    let context = if let Some(m) = &model {
        m.context().map_err(unmapped)?
    } else {
        Scene {
            name: arg("scene"),
            mode: arg("mode"),
            gravity: arg("gravity"),
            slope: arg("slope"),
            twist_linear: arg("twist_linear"),
            twist_angular: arg("twist_angular"),
        }
        .inspect(design, task)
        .map_err(|e| invalid("design", design, &e.to_string()))?
    };
    let mode = if let Some(spec) = arg("controller") {
        let f = controller(req)?;
        if f.design() != design || f.task() != task {
            return Err(invalid(
                "controller",
                spec,
                "a fixture bound to this design and task",
            ));
        }
        match f.mode() {
            EquivarianceMode::None => "none",
            EquivarianceMode::Pathwise => "pathwise",
            EquivarianceMode::InLaw { .. } => "in-law",
        }
    } else {
        "none declared"
    };
    Ok(PreparedSymmetry {
        design: design.to_owned(),
        task: task.to_owned(),
        model,
        context,
        mode,
    })
}

pub(super) fn prepare(
    req: &ResolvedRequest,
    ctx: &HandlerContext<'_>,
) -> Result<Preflight, HandlerFault> {
    let prepared = prepare_parts(req)?;
    let path = ctx.meter().path().to_path_buf();
    Ok(Preflight::Prepared(Box::new(move |cx, req, _, _| {
        finish_query(cx, req, prepared, &path)
    })))
}

#[cfg(test)]
fn query(cx: &DispatchCx, req: &ResolvedRequest, path: &Path) -> Result<Envelope, HandlerFault> {
    let prepared = prepare_parts(req)?;
    finish_query(cx, req, prepared, path)
}

fn finish_query(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    prepared: PreparedSymmetry,
    path: &Path,
) -> Result<Envelope, HandlerFault> {
    let PreparedSymmetry {
        design,
        task,
        model,
        context,
        mode,
    } = prepared;
    let live = object([
        ("id", text(context.id().0)),
        ("context_id", text(context.context_id())),
        ("elements", group(context.selected().elements())),
        ("mode", text(mode)),
    ]);
    let mut result = vec![
        ("design".into(), text(&design)),
        ("task".into(), text(&task)),
        ("mech".into(), physical()?),
        ("obs".into(), observation(&context)?),
        ("stabilizers".into(), stages(&context)),
        ("use".into(), live),
    ];
    let (tier, det) = if let Some(m) = model {
        let steps = Cell::new(0);
        let pairs = landing(cx, &m, path, &steps)?;
        result.extend([
            (
                "events".into(),
                Tree::Arr(pairs.into_iter().map(event).collect()),
            ),
            ("steps".into(), num(steps.get())),
            ("method".into(), text("coupled-compliant-richardson")),
            (
                "strict".into(),
                object([
                    ("status", text("not-run")),
                    (
                        "reason",
                        text("rigid simultaneous impact derivatives unavailable"),
                    ),
                ]),
            ),
        ]);
        (TierMeet::fast(FastTier::BatchCpu), DetClass::D2PerBackend)
    } else {
        let det = if context.gravity().tolerance.is_some() {
            DetClass::D2PerBackend
        } else {
            DetClass::D0Exact
        };
        (TierMeet::Static, det)
    };
    let result = Tree::Obj(result);
    let claims = ClaimProduct::synthetic_leaf(
        ClaimKind::Parity,
        InputRef::new(run::digest(&result)?, "/result"),
        Scope::default(),
        tier,
        det,
        FlagSet::new(),
    );
    let model_id = context.observed().group().key().model.as_str();
    let evidence = EvidenceBlock::from_claim_product(&claims, model_id).map_err(unmapped)?;
    Envelope::completed(
        &req.verb,
        JsonBody::from_term(&result).map_err(unmapped)?,
        evidence,
        Cost::ZERO,
    )
    .map_err(unmapped)
}

/// Fail an insufficient caller cap before admission and before any step.
fn check_budget(req: &ResolvedRequest) -> Result<(), Box<Refusal>> {
    let limit = [req.args.get("budget"), req.common.budget.as_ref()]
        .into_iter()
        .flatten()
        .map(|b| {
            b.get("steps")
                .and_then(Tree::as_int53)
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0)
        })
        .min()
        .unwrap_or(Landing::MAX_STEPS);
    if limit < Landing::MAX_STEPS {
        return Err(Box::new(Refusal::new(
            RefusalCode::FrobRef701,
            "landing exceeds the supplied physical step budget",
            "/budget/steps",
            Landing::MAX_STEPS.to_string(),
            limit.to_string(),
            "steps",
            RetryPolicy::AfterChange,
            vec![Repair::new(
                "Allow the coupled landing step count or omit events",
            )],
        )));
    }
    Ok(())
}
