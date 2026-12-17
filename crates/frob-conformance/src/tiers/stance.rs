//! Exact BD-042 pilot carriers for the G1 registry. The auditor verifies
//! primal and dual certificates independently of the host interval decision.
use frob_cert::rational::Rational as Q;
use frob_core::registry::toml::{self, Table};
use frob_core::testkit::registry::Control;
use std::sync::OnceLock;

use super::{Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable};
use crate::control_runner::ControlEval;
use crate::pilots::stance::{
    self, AuthorityModel, StanceDesign, StancePilotReport, StanceWrench, WitnessError,
};

fn family() -> &'static StancePilotReport {
    static REPORT: OnceLock<StancePilotReport> = OnceLock::new();
    REPORT.get_or_init(stance::run_stance_pilot)
}

fn standard() -> StanceWrench {
    StanceWrench::from_ints(400, 60, 30)
}

fn boundary() -> StanceDesign {
    let mut d = StanceDesign::from_ints(3, 1, [160; 4]);
    d.v = Q::from_i64_pair(14, 3).unwrap();
    d
}

fn synthetic(measured: Measured) -> Outcome {
    Outcome::Pass {
        measured: Some(measured),
        determinism: Some(frob_core::evidence::DetClass::D0Exact),
        synthetic: true,
    }
}

fn witness(ctx: &mut Ctx) -> Outcome {
    let design = boundary();
    let w = standard();
    let forces = [160, 130, 110, 0].map(Q::from_i64);
    if ctx.site == Site::Auditor {
        if let Err(e) = stance::verify_primal_witness(&design, &w, &forces) {
            return Outcome::fail(e.to_string());
        }
        let h = Q::from_i64_pair(1, 2).unwrap();
        if stance::dual_rhs_value(&design, &w, &[Q::zero(), h.clone(), h]) != Q::from_i64(160) {
            return Outcome::fail("positive corner does not saturate the dual bound");
        }
    } else if stance::interval_feasible_allocation(&design, &w) != Some(forces)
        || !stance::exact_covers_mission(&design, &stance::standard_mission_vertices())
    {
        return Outcome::fail("boundary allocation or corner coverage differs");
    }
    let (_, b) = stance::solve_exact_boundary();
    if b != Q::from_i64_pair(3, 14).unwrap() {
        return Outcome::fail(format!("minimum b = {b}"));
    }
    synthetic(Measured::exact(
        "minimum_halftrack",
        b.to_string(),
        "m",
        "== 3/14",
    ))
}

fn exclusion(_: &mut Ctx) -> Outcome {
    let d = StanceDesign::from_ints(3, 5, [160; 4]);
    let h = Q::from_i64_pair(1, 2).unwrap();
    match stance::verify_exclusion_dual(
        &d,
        &standard(),
        &[Q::zero(), h.clone(), h],
        &[1, 0, 0, -1].map(Q::from_i64),
    ) {
        Ok((rhs, cap)) if rhs == Q::from_i64(165) && cap == Q::from_i64(160) => {
            synthetic(Measured::exact(
                "force_difference",
                rhs.to_string(),
                "N",
                format!("== 165 > {cap}"),
            ))
        }
        other => Outcome::fail(format!("b = 1/5 exclusion: {other:?}")),
    }
}

fn admission(ctx: &mut Ctx) -> Outcome {
    let at_limit = witness(ctx);
    if !matches!(at_limit, Outcome::Pass { .. }) {
        return at_limit;
    }
    if ctx.site == Site::Auditor {
        let outside = exclusion(ctx);
        if !matches!(outside, Outcome::Pass { .. }) {
            return outside;
        }
    } else if stance::interval_feasible(&StanceDesign::from_ints(3, 5, [160; 4]), &standard()) {
        return Outcome::fail("admitted at b = 1/5");
    }
    at_limit
}

fn allocation(_: &mut Ctx) -> Outcome {
    let d = StanceDesign::from_ints(3, 4, [160; 4]);
    let w = standard();
    let active = stance::interval_feasible_allocation(&d, &w);
    let passive = stance::passive_spring_forces(&d, &w);
    if active != Some([155, 135, 105, 5].map(Q::from_i64))
        || passive != [175, 115, 85, 25].map(Q::from_i64)
    {
        return Outcome::fail(format!("active={active:?} passive={passive:?}"));
    }
    synthetic(Measured::exact(
        "passive_peak",
        passive[0].to_string(),
        "N",
        "== 175 > 160",
    ))
}

fn torque(_: &mut Ctx) -> Outcome {
    let offered = [30, -60, 0].map(Q::from_i64);
    match stance::verify_support_torque(&boundary(), &[160, 130, 110, 0].map(Q::from_i64), &offered)
    {
        Ok(v) => synthetic(Measured::exact(
            "support_torque",
            format!("{},{},{}", v[0], v[1], v[2]),
            "N m",
            "== 30,-60,0",
        )),
        Err(e) => Outcome::fail(e.to_string()),
    }
}

fn grid(_: &mut Ctx) -> Outcome {
    let r = family();
    let values = (
        r.feasible_states_primal_verified,
        r.states,
        r.robust_feasible_designs,
        r.designs,
        r.exact_mismatches,
    );
    if values != (2254, 11520, 114, 2304, 0) {
        return Outcome::fail(format!("stance grid {values:?}"));
    }
    synthetic(Measured::exact(
        "feasible_states_and_designs",
        format!("{}/{} {}/{}", values.0, values.1, values.2, values.3),
        "counts",
        "== 2254/11520 114/2304",
    ))
}

// The interval and zonotope tests run here. The HiGHS comparisons are
// observations from the two pinned archive runs, never a live solver claim.
fn classifier_parity(ctx: &mut Ctx) -> Outcome {
    use crate::parity::{Comparison, ParityResult, ParityStatus};
    use crate::pilots::{
        self, PilotStatus, evaluate_result_against_expected, result_is_cited_revision,
        result_is_working_tree_revision,
    };
    let register = match pilots::load_register(&ctx.workspace_root) {
        Ok(register) => register,
        Err(e) => return Outcome::fail(e.to_string()),
    };
    let Some(pilot) = register.get("PILOT-PT-01") else {
        return Outcome::fail("missing PILOT-PT-01");
    };
    if pilot.status != PilotStatus::Reproduced {
        return Outcome::fail("PILOT-PT-01 not reproduced");
    }
    let r = family();
    let agreed = r.states - r.exact_mismatches;
    let mut pins = Vec::new();
    for (revision, select) in [
        (
            pilots::CITED_ARCHIVE_COMMIT,
            result_is_cited_revision as fn(&pilots::PilotResult) -> bool,
        ),
        (
            pilots::WORKING_TREE_ARCHIVE_COMMIT,
            result_is_working_tree_revision,
        ),
    ] {
        let Some(run) = pilot.results.iter().rev().find(|run| select(run)) else {
            return Outcome::fail(format!("missing solver observations for {revision}"));
        };
        let observed = |key| {
            run.values
                .iter()
                .find(|v| v.name == key)
                .and_then(|v| v.observed.parse::<usize>().ok())
        };
        if run.verdict != PilotStatus::Reproduced
            || !run.synthetic
            || run.receipt_hash().is_none()
            || !evaluate_result_against_expected(pilot, run).reproduced
            || observed("states_agreed") != Some(agreed)
            || observed("states_total") != Some(r.states)
            || observed("solver_spot_checks_agreed") != Some(102)
            || observed("solver_spot_checks_total") != Some(102)
        {
            return Outcome::fail(format!(
                "PILOT-PT-01 classifier or solver disagreement at {revision}"
            ));
        }
        pins.push(format!("{revision} {}", run.receipt));
    }
    let source = Comparison::new(
        ParityStatus::Synthetic,
        "PILOT-PT-01 recorded HiGHS checks",
        pins.join(", "),
        "stance-family",
    )
    .expect("pinned synthetic comparison");
    ParityResult::new(
        source,
        Measured::bounded(
            "classifier_agreement",
            format!("{agreed}/{}", r.states),
            "states",
            frob_core::testkit::CmpOp::Eq,
            "11520/11520",
            agreed == 11520 && r.states == 11520,
        ),
    )
    .into_outcome()
}

pub fn extend_parity(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "ka:bd042-ka-658@host",
        tier: Tier::G2Parity,
        site: Site::Host,
        // Only the full pilot register can measure the funding gate. The
        // aggregate G1 runner supplies GATE-GAUNT-02 and the registry NCs.
        gates: &[],
        controls: &["NC-0431"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: classifier_parity,
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, site, controls, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            site,
            controls,
            run,
            tier: Tier::G1KnownAnswers,
            gates: &[],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
        });
    };
    add(
        "ka:bd042-ka-157@auditor",
        Site::Auditor,
        &["NC-0432"],
        witness,
    );
    add(
        "ka:bd042-ka-158@auditor",
        Site::Auditor,
        &["NC-0431"],
        exclusion,
    );
    add("ka:bd042-ka-159@host", Site::Host, &["NC-0432"], allocation);
    add(
        "ka:bd042-ka-160@auditor",
        Site::Auditor,
        &["NC-0431"],
        torque,
    );
    add("ka:bd042-ka-624@host", Site::Host, &["NC-0431"], admission);
    add(
        "ka:bd042-ka-624@auditor",
        Site::Auditor,
        &["NC-0431"],
        admission,
    );
    add("ka:bd042-ka-625@host", Site::Host, &["NC-0431"], grid);
    add("ka:bd042-ka-626@host", Site::Host, &["NC-0432"], allocation);
    // Share the computations, not the BD-042 pilot's scope or credit.
    // The construction rows have their own milestone and NC allocations.
    for (id, site, run) in [
        (
            "ka:KA-157@auditor",
            Site::Auditor,
            witness as fn(&mut Ctx) -> Outcome,
        ),
        ("ka:KA-158@auditor", Site::Auditor, exclusion),
        ("ka:KA-159@host", Site::Host, allocation),
        ("ka:KA-160@auditor", Site::Auditor, torque),
    ] {
        entries.push(Entry {
            id,
            site,
            run,
            tier: Tier::G1KnownAnswers,
            gates: &["GATE-AUGUR-02"],
            controls: &[],
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
        });
    }
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

fn four(t: &Table, key: &str) -> Option<[i64; 4]> {
    let values = t.get(key)?.as_array()?;
    let [a, b, c, d] = values else { return None };
    Some([
        a.value.as_int()?,
        b.value.as_int()?,
        c.value.as_int()?,
        d.value.as_int()?,
    ])
}

fn observe_plant(c: &Control, t: &Table) -> Option<ControlEval> {
    let string = |key| t.get(key)?.as_str();
    let int = |key| t.get(key)?.as_int();
    if string("schema")? != "frob.pilot.stance.control/1" || string("control_id")? != c.id {
        return None;
    }
    let caps = four(t, "capacities")?;
    let d = StanceDesign::from_ints(int("u")?, int("v")?, caps);
    let w = StanceWrench::from_ints(int("weight_n")?, int("px_nm")?, int("py_nm")?);
    let missed = || ControlEval::DidNotFail {
        detail: format!("{} defect was not detected", c.id),
    };
    match (c.id.as_str(), string("defect")?) {
        ("NC-0431", "weak-screen-classifier")
            if c.target.ends_with("::weak_screen_covers_mission") =>
        {
            let (lo, hi) = stance::interval_bounds(&d, &w);
            let report = family();
            let n = report.weak_false_approvals;
            if !stance::weak_screen_covers_mission(&d, &stance::standard_mission_vertices())
                || lo <= hi
                || lo != Q::from_i64(int("expected_t_lo")?)
                || hi != Q::from_i64(int("expected_t_hi")?)
                || i64::try_from(n).ok()? != int("expected_grid_false_accepts")?
                || report.weak_counterexample.design != d
                || report.weak_counterexample.wrench != w
            {
                return Some(missed());
            }
            Some(ControlEval::Failed {
                observed: format!(
                    "weak screen falsely accepts {},{:03} bodies (first counterexample u=v={}, capacities [{},{},{},{}] N at ({},{},{}) where exact bounds conflict t_lo={lo} > t_hi={hi}) and fails exact agreement",
                    n / 1000,
                    n % 1000,
                    d.u,
                    caps[0],
                    caps[1],
                    caps[2],
                    caps[3],
                    int("weight_n")?,
                    int("px_nm")?,
                    int("py_nm")?
                ),
            })
        }
        ("NC-0432", "passive-authority-claimed-from-active-certificate")
            if c.target.ends_with("::verify_authority_inclusion") =>
        {
            if string("certified_authority")? != "independent-commanded"
                || string("claimed_authority")? != "passive-equal-springs"
            {
                return None;
            }
            let passive = stance::passive_spring_forces(&d, &w);
            let excess = passive[0].sub(&d.capacities[0]).ok()?;
            if !matches!(
                stance::verify_authority_inclusion(
                    &d,
                    &w,
                    AuthorityModel::IndependentCommanded,
                    AuthorityModel::PassiveEqualSprings
                ),
                Err(WitnessError::AuthorityMismatch { .. })
            ) || stance::interval_feasible_allocation(&d, &w)
                != Some(four(t, "active_midpoint_n")?.map(Q::from_i64))
                || passive != four(t, "passive_forces_n")?.map(Q::from_i64)
                || !excess.is_positive()
                || excess != Q::from_i64(int("passive_excess_n")?)
            {
                return Some(missed());
            }
            Some(ControlEval::Failed {
                observed: format!(
                    "verify_authority_inclusion rejects the authority mismatch and direct passive solve reports {} N > {} N rating ({excess} N excess) on foot ++",
                    passive[0], caps[0]
                ),
            })
        }
        ("NC-0620", "nominal-center-load-comparator")
            if c.target.ends_with("::nominal_center_load_comparator") =>
        {
            let nominal_forces = four(t, "nominal_forces_n")?.map(Q::from_i64);
            let exp_b =
                Q::from_i64_pair(int("expected_boundary_num")?, int("expected_boundary_den")?)
                    .ok()?;
            let (_, b_star) = stance::solve_exact_boundary();
            let b_nominal = Q::from_i64_pair(1, int("v")?).ok()?;
            if b_star != exp_b
                || b_nominal >= b_star
                || stance::verify_primal_witness(&d, &w, &nominal_forces).is_err()
            {
                return Some(missed());
            }
            Some(ControlEval::Failed {
                observed: format!(
                    "nominal centre-load program admits b = {b_nominal} m with [{},{},{},{}] N (no positive minimum) and disagrees with exact projection optimum {b_star} m on KA-033",
                    nominal_forces[0], nominal_forces[1], nominal_forces[2], nominal_forces[3]
                ),
            })
        }
        ("NC-0621", "weak-arm-comparator-aa") if c.target.ends_with("::weak_arm_comparator") => {
            let (lo, hi) = stance::interval_bounds(&d, &w);
            let report = family();
            let n = report.weak_false_approvals;
            if !stance::weak_screen_covers_mission(&d, &stance::standard_mission_vertices())
                || lo <= hi
                || lo != Q::from_i64(int("expected_t_lo")?)
                || hi != Q::from_i64(int("expected_t_hi")?)
                || i64::try_from(n).ok()? != int("expected_grid_false_accepts")?
                || report.weak_counterexample.design != d
                || report.weak_counterexample.wrench != w
            {
                return Some(missed());
            }
            Some(ControlEval::Failed {
                observed: format!(
                    "a-a comparison against weak support-polygon arm falsely accepts {},{:03} bodies (first counterexample u=v={}, t_lo={lo} > t_hi={hi}): flagged as not the strongest conventional alternative on KA-033",
                    n / 1000,
                    n % 1000,
                    d.u
                ),
            })
        }
        _ => None,
    }
}

pub(crate) fn plant(ctrl: &Control, text: &str) -> ControlEval {
    toml::parse(text.as_bytes())
        .ok()
        .and_then(|t| observe_plant(ctrl, &t))
        .unwrap_or_else(|| ControlEval::Stale {
            detail: format!("{} invalid stance plant", ctrl.id),
        })
}
