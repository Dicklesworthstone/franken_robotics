//! Run the C-05 reference at its actual execution sites only.
#[path = "../../../frob-lie/tests/support/c05_flight.rs"]
pub mod flight;
#[path = "../../../frob-lie/tests/support/c05.rs"]
pub mod law;
use flight::Step;
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use frob_core::testkit::CmpOp;

const MARROW: &str = "GATE-MARROW-01";
const KIN: &str = "GATE-KIN-01";

fn retraction(ctx: &mut Ctx) -> Outcome {
    let mut count = 0;
    for (w, n, v) in law::samples(ctx.seed) {
        let c = law::exact(w, n, v);
        if !c.proper() || !c.translation(w, n, v) || !law::compare::<law::Host>(w, n, v) {
            return Outcome::fail(format!("KA-052 {w:?}/{n}, {v:?}: {c:?}"));
        }
        count += 1;
    }
    if law::refused_substeps(0.61) != Some(4)
        || law::pre_projection(0.125, false) > 4. * f64::EPSILON
        || (law::planar_angle(false) - 2. * 0.1_f64.atan()).abs() > f64::EPSILON
    {
        return Outcome::fail("KA-052: step refusal, additive defect or incorrect Cayley angle");
    }
    Outcome::pass(Measured::bounded(
        "proper_steps",
        count.to_string(),
        "samples",
        CmpOp::Eq,
        "1000",
        count == 1000,
    ))
}

fn residual(ctx: &mut Ctx) -> Outcome {
    let mut peak: f64 = 0.;
    for single in [true, false] {
        match law::membership(single, true, ctx.seed) {
            Ok(m) => peak = peak.max(m.peak_ulp),
            Err(reason) => return Outcome::fail(format!("KA-053 single={single} {reason}")),
        }
    }
    Outcome::pass(Measured::bounded(
        "membership",
        peak.to_string(),
        "ulp",
        CmpOp::Le,
        "4",
        peak <= 4.,
    ))
}

fn free_body(_: &mut Ctx) -> Outcome {
    match flight::sweep(Step::Cayley) {
        Ok(s)
            if s.second_order()
                && s.reverse <= 1e-10
                && s.momentum <= 1e-12
                && s.energy_span <= 4e-6 =>
        {
            ()
        }
        other => return Outcome::fail(format!("KA-054 step halving: {other:?}")),
    }
    match flight::million_steps() {
        Ok(f) => Outcome::pass(Measured::bounded(
            "spatial_momentum",
            f.max_momentum.to_string(),
            "relative",
            CmpOp::Le,
            "1e-12",
            f.max_momentum <= 1e-12,
        )),
        Err(reason) => Outcome::fail(reason),
    }
}

fn detect(caught: bool) -> ControlRunOutcome {
    if caught {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}

const CONTROLS: &[ControlSpec] = &[
    ControlSpec {
        id: "NC-0471",
        gate: MARROW,
        run: |_| detect(law::pre_projection(0.125, true) == 0.125_f64.powi(2) / 4.),
    },
    ControlSpec {
        id: "NC-0475",
        gate: MARROW,
        run: |_| detect((law::planar_angle(true) - 2. * 0.1_f64.atan()).abs() > 0.0006),
    },
    ControlSpec {
        id: "NC-0476",
        gate: MARROW,
        run: |_| {
            detect(
                law::refused_substeps(0.61) == Some(4)
                    && law::refused_substeps(0.2_f64.next_down()).is_none(),
            )
        },
    },
    ControlSpec {
        id: "NC-0472",
        gate: MARROW,
        run: |_| {
            detect(
                law::membership(false, false, 0).is_err_and(|e| e.starts_with("projection step=")),
            )
        },
    },
    ControlSpec {
        id: "NC-0473",
        gate: KIN,
        run: |_| {
            detect(flight::sweep(Step::WrongSign).is_ok_and(|s| {
                s.momentum <= 1e-12
                    && !s.second_order()
                    && s.energy_span > 4e-6
                    && s.reverse > 1e-10
            }))
        },
    },
    ControlSpec {
        id: "NC-0474",
        gate: KIN,
        run: |_| detect(flight::sweep(Step::OffGroup).is_ok_and(|s| s.momentum > 1e-12)),
    },
];

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let controls = match tier {
        Tier::G0Laws => {
            entries.push(Entry {
                id: "ka:KA-052@host",
                tier,
                site: Site::Host,
                gates: &[MARROW],
                controls: &["NC-0471", "NC-0475", "NC-0476"],
                milestone: Milestone::M0,
                budget: Budget::DEFAULT,
                target_count: None,
                run: retraction,
            });
            &CONTROLS[..3]
        }
        Tier::G1KnownAnswers => {
            entries.push(Entry {
                id: "ka:KA-053@host",
                tier,
                site: Site::Host,
                gates: &[MARROW],
                controls: &["NC-0472"],
                milestone: Milestone::M0,
                budget: Budget::DEFAULT,
                target_count: None,
                run: residual,
            });
            entries.push(Entry {
                id: "ka:KA-054@referee",
                tier,
                site: Site::Referee,
                gates: &[KIN],
                controls: &["NC-0473", "NC-0474"],
                milestone: Milestone::M1,
                budget: Budget::DEFAULT,
                target_count: None,
                run: free_body,
            });
            &CONTROLS[3..]
        }
        _ => return Ok(base),
    };
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_controls(controls)
        .with_extensions(base.extensions())
}
