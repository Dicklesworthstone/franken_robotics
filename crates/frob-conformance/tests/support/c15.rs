//! Host reference for C-15. These four rows do not run a qualification campaign.
#[path = "../../../frob-arena/tests/support/c15.rs"]
pub mod law;

use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};
use frob_core::testkit::CmpOp;
use law::{Ignore, Refusal, Study, tie_request};

const QUAL: &str = "GATE-QUAL-01";
const ATEL: &str = "GATE-ATEL-06";
const ARENA: &str = "GATE-ARENA-05";

fn calibrate(ctx: &mut Ctx) -> Outcome {
    let n = law::calibrate(ctx.seed).anytime;
    Outcome::pass(Measured::bounded(
        "null_crossings",
        n.to_string(),
        "studies",
        CmpOp::Le,
        "565",
        n <= 565,
    ))
}

fn promotion(_: &mut Ctx) -> Outcome {
    let found = [0, 1, 2].map(|k| law::promotion(k, 100, false, false));
    let (a, b) = law::odds(3, 2, false, false);
    let [Some(clean), Some(22), Some(29)] = found else {
        return Outcome::fail(format!("promotion={found:?} rejection={b}/{a}"));
    };
    if b < 20 * a {
        return Outcome::fail(format!("rejection={b}/{a}"));
    }
    Outcome::pass(Measured::bounded(
        "clean_pairs",
        clean.to_string(),
        "pairs",
        CmpOp::Eq,
        "16",
        clean == 16,
    ))
}

fn reach(_: &mut Ctx) -> Outcome {
    let counts = law::Rule::new(64, 80).tally();
    let radius = law::radius(64, 80).map(|p| (p * 10000 + law::GRID / 2) / law::GRID);
    if counts != [521, 521, 0, 1103]
        || radius != [662; 2]
        || tie_request(64).admit(Ignore::Nothing) != Err(Refusal::Unreachable(86))
        || tie_request(86).admit(Ignore::Nothing).is_err()
    {
        return Outcome::fail(format!(
            "n=64 counts={counts:?} radius={radius:?}, expected first tie at 86"
        ));
    }
    Outcome::pass(Measured::bounded(
        "reachable_ties",
        counts[2].to_string(),
        "outcomes",
        CmpOp::Eq,
        "0",
        counts[2] == 0,
    ))
}
fn levels(_: &mut Ctx) -> Outcome {
    match law::spend(10000, false) {
        Some((x, y)) if x * 20 * 10001 == 10000 * y && x * 20 < y => {
            Outcome::pass(Measured::bounded(
                "level_numerator",
                x.to_string(),
                "units_of_1_over_200020",
                CmpOp::Eq,
                "10000",
                x == 10000,
            ))
        }
        got => Outcome::fail(format!("invalid level series {got:?}")),
    }
}
fn detect(caught: bool) -> ControlRunOutcome {
    if caught {
        ControlRunOutcome::Caught
    } else {
        ControlRunOutcome::Missed
    }
}
const CONTROL: &[ControlSpec] = &[
    ControlSpec {
        id: "NC-0508",
        gate: QUAL,
        run: |ctx| detect(law::calibrate(ctx.seed).peeking > 565),
    },
    ControlSpec {
        id: "NC-0509",
        gate: QUAL,
        run: |ctx| detect(law::calibrate(ctx.seed).hindsight > 565),
    },
    ControlSpec {
        id: "NC-0519",
        gate: ATEL,
        run: |_| {
            detect(
                tie_request(64).admit(Ignore::Reachability).is_ok()
                    && tie_request(64).admit(Ignore::Nothing) == Err(Refusal::Unreachable(86)),
            )
        },
    },
    ControlSpec {
        id: "NC-0517",
        gate: QUAL,
        run: |_| detect(law::spend(10000, true).is_none()),
    },
    ControlSpec {
        id: "NC-0510",
        gate: ARENA,
        run: |_| detect(law::promotion(1, 100, false, true).is_some_and(|n| n < 22)),
    },
    ControlSpec {
        id: "NC-0523",
        gate: ARENA,
        run: |_| {
            let s = Study::BASE;
            let first = s.observe((0, 0), s.envelope, false, Ignore::Nothing);
            detect(first.is_ok_and(|v| {
                s.observe(v, [2; 32], true, Ignore::Nothing) == Err(Refusal::Envelope)
                    && s.observe(v, [2; 32], true, Ignore::Envelope).is_ok()
            }))
        },
    },
];
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let tier = base.tier();
    let mut entries = base.entries().to_vec();
    let mut add = |id: &'static str,
                   gates: &'static [&'static str],
                   controls: &'static [&'static str],
                   milestone,
                   run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier,
            site: Site::Host,
            gates,
            controls,
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        })
    };
    let controls = match tier {
        Tier::G0Laws => {
            add(
                "ka:KA-088@host",
                &[QUAL],
                &["NC-0508", "NC-0509"],
                Milestone::M3,
                calibrate,
            );
            add(
                "ka:KA-090@host",
                &[ATEL],
                &["NC-0519"],
                Milestone::M1,
                reach,
            );
            add(
                "ka:KA-091@host",
                &[QUAL],
                &["NC-0517"],
                Milestone::M3,
                levels,
            );
            &CONTROL[..4]
        }
        Tier::G1KnownAnswers => {
            add(
                "ka:KA-089@host",
                &[ARENA],
                &["NC-0510", "NC-0523"],
                Milestone::M1,
                promotion,
            );
            &CONTROL[4..]
        }
        _ => return Ok(base),
    };
    TierTable::new(tier, &entries)?
        .with_controls(base.controls())
        .with_controls(controls)
        .with_extensions(base.extensions())
}
