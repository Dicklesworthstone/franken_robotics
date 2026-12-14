//! C-02 host entries. Keep frob-lie in the test dependency graph only.
#[path = "../../../frob-lie/tests/support/c02.rs"]
mod law;

use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use frob_lie::{RotationChart, Se3};
use law::Maps;

const GATE: &str = "GATE-MARROW-01";

fn functor(_: &mut Ctx) -> Outcome {
    if law::functor(Se3::motion) {
        Outcome::pass(Measured::exact("composition_residual", "0", "ulp", "== 0"))
    } else {
        Outcome::fail("Ad(g h)x differs from Ad(g)Ad(h)x on the cyclic rotation")
    }
}
fn power(_: &mut Ctx) -> Outcome {
    if law::power(Se3::motion, Se3::load) {
        Outcome::pass(Measured::exact("power_residual", "0", "W", "== 0"))
    } else {
        Outcome::fail("force at +x lost its -y moment or changed power")
    }
}
fn charts(_: &mut Ctx) -> Outcome {
    if !law::refuses_cut(RotationChart::transition_pose) {
        return Outcome::fail("missing FROB-REF-213 or invalid covering chart");
    }
    let (_, g, _, _) = law::fixtures();
    match law::chart_loop(g) {
        Ok(Some(e)) if e <= 128. => Outcome::pass(Measured::exact(
            "chart_loop",
            e.to_string(),
            "ulp",
            "<= 128",
        )),
        other => Outcome::fail(format!("chart loop outside overlap or budget: {other:?}")),
    }
}
fn detected(mutant_passed: bool) -> ControlRunOutcome {
    if mutant_passed {
        ControlRunOutcome::Missed
    } else {
        ControlRunOutcome::Caught
    }
}
const CONTROLS: &[ControlSpec] = &[
    ControlSpec {
        id: "NC-0454",
        gate: GATE,
        run: |_| detected(law::functor(|g, x| g.inverse().unwrap().motion(x))),
    },
    ControlSpec {
        id: "NC-0455",
        gate: GATE,
        run: |_| detected(law::power(Se3::motion, law::wrong_map)),
    },
    ControlSpec {
        id: "NC-0456",
        gate: GATE,
        run: |_| detected(law::refuses_cut(RotationChart::log_pose)),
    },
];

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add =
        |id: &'static str, controls: &'static [&'static str], run: fn(&mut Ctx) -> Outcome| {
            entries.push(Entry {
                id,
                tier,
                site: Site::Host,
                gates: &[GATE],
                controls,
                milestone: Milestone::M0,
                budget: Budget::DEFAULT,
                target_count: None,
                run,
            });
        };
    let controls = match tier {
        Tier::G0Laws => {
            add("ka:KA-040@host", &["NC-0454"], functor);
            add("ka:KA-041@host", &["NC-0455"], power);
            &CONTROLS[..2]
        }
        Tier::G3Metamorphic => {
            add("ka:KA-042@host", &["NC-0456"], charts);
            &CONTROLS[2..]
        }
        _ => return Ok(base),
    };
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_controls(controls)
        .with_extensions(base.extensions())
}
