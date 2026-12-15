//! One source of screw and linkage fixtures for G0, G1 and laws_c01.
#[path = "../../../frob-lie/tests/support/c01.rs"]
pub mod law;

use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use law::{BENNETT, Defect, I, Reference, SAMPLES, SARRUS, bennett, classification_law, q, sarrus};

const MARROW: &str = "GATE-MARROW-01";
const ATEL: &str = "GATE-ATEL-02";

fn screws(_: &mut Ctx) -> Outcome {
    if classification_law(&Reference(Defect::None)) {
        Outcome::pass(Measured::exact(
            "closed_classes",
            law::canonical().len().to_string(),
            "classes",
            "== 12",
        ))
    } else {
        Outcome::fail("KA-039: failed a class, a product or its T-11 certificate")
    }
}

fn sarrus_row(_: &mut Ctx) -> Outcome {
    let m = sarrus(Defect::None, false);
    if m != SARRUS {
        return Outcome::fail(format!("docs/derivations/sarrus.md: {m:?} vs {SARRUS:?}"));
    }
    Outcome::pass(Measured::exact(
        "mobility",
        m.mobility.to_string(),
        "DOF",
        "== 1",
    ))
}

fn bennett_row(_: &mut Ctx) -> Outcome {
    let mut admitted = 0;
    for u in SAMPLES {
        let m = bennett(q(u, 1), q(5, u), Defect::None, false);
        if m != Some(BENNETT) {
            return Outcome::fail(format!(
                "docs/derivations/bennett.md at u={u}: {m:?} vs {BENNETT:?}"
            ));
        }
        admitted += 1;
    }
    Outcome::pass(Measured::exact(
        "closed_rank_three",
        admitted.to_string(),
        "samples",
        "== 5",
    ))
}

fn detected(caught: bool) -> ControlRunOutcome {
    if caught {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}

const CONTROLS: &[ControlSpec] = &[
    ControlSpec {
        id: "NC-0464",
        gate: MARROW,
        run: |_| detected(!classification_law(&Reference(Defect::DropLinear))),
    },
    ControlSpec {
        id: "NC-0463",
        gate: ATEL,
        run: |_| {
            detected(
                sarrus(Defect::Count, false).mobility == SARRUS.count
                    && SAMPLES.iter().all(|&u| {
                        bennett(q(u, 1), q(5, u), Defect::Count, false).is_some_and(|m| {
                            m.mobility == BENNETT.count && m.mobility != BENNETT.mobility
                        })
                    }),
            )
        },
    },
    ControlSpec {
        id: "NC-0467",
        gate: ATEL,
        run: |_| {
            detected(
                bennett(I, q(5, 1), Defect::ForceLattice, false)
                    .is_some_and(|m| m.lattice != BENNETT.lattice),
            )
        },
    },
];

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add = |id: &'static str,
                   gates: &'static [&'static str],
                   controls: &'static [&'static str],
                   run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier,
            site: Site::Host,
            gates,
            controls,
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    let controls = match tier {
        Tier::G0Laws => {
            add("ka:KA-039@host", &[MARROW], &["NC-0464"], screws);
            &CONTROLS[..1]
        }
        Tier::G1KnownAnswers => {
            add("ka:KA-037@host", &[ATEL], &["NC-0463"], sarrus_row);
            add(
                "ka:KA-038@host",
                &[ATEL],
                &["NC-0463", "NC-0467"],
                bennett_row,
            );
            &CONTROLS[1..]
        }
        _ => return Ok(base),
    };
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_controls(controls)
        .with_extensions(base.extensions())
}
