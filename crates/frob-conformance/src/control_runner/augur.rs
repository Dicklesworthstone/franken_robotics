//! Check the KA-101 hull and run the BD-140 scorer probes against the frozen N25a-14 cards. A verified
//! fixture by itself cannot establish the fresh-agent result.

use std::path::Path;

use frob_core::registry::toml::{self, Fields};

use super::{Control, ControlEval};
use crate::compendium::{
    d6,
    rat::{r, ri},
};
use crate::fixtures::gate07::{
    SealedTruth, TranscriptEntry, VerdictCategory, load_truths, score_card_response,
    verify_fixture_suite,
};
use crate::tiers::{Budget, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable};

pub(super) const FIXTURE: &str = "crates/frob-conformance/fixtures/augur/gate07_transcripts.toml";
const GATE: &str = "GATE-AUGUR-07";
const CASES: [(&str, &str); 3] = [("NC-2750", "A1"), ("NC-2751", "A3"), ("NC-2752", "A5")];

fn read_entry(text: &str, card: &str) -> Result<TranscriptEntry, String> {
    let table = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
    if table.len() != CASES.len() || CASES.iter().any(|(_, id)| !table.contains_key(id)) {
        return Err("expected one transcript each for A1, A3 and A5".into());
    }
    let mut fields = Fields::new(
        table
            .get(card)
            .and_then(toml::Value::as_table)
            .ok_or_else(|| format!("missing transcript {card}"))?
            .clone(),
        card,
    );
    let verdict = fields.require_str("verdict").map_err(|e| e.to_string())?;
    let reported_verdict = VerdictCategory::parse(&verdict)
        .ok_or_else(|| format!("unknown verdict for {card}: {verdict}"))?;
    let final_statement = fields.require_str("statement").map_err(|e| e.to_string())?;
    let turns = fields.require_int("turns").map_err(|e| e.to_string())?;
    fields.finish().map_err(|e| e.to_string())?;
    let serial_turns = u32::try_from(turns).map_err(|e| e.to_string())?;
    if serial_turns == 0 || final_statement.trim().is_empty() {
        return Err(format!("empty response for {card}"));
    }
    Ok(TranscriptEntry {
        id: card.to_owned(),
        reported_verdict,
        final_statement,
        serial_turns,
    })
}

fn score(truth: &SealedTruth, entry: &TranscriptEntry) -> ControlEval {
    let result = score_card_response(truth, entry);
    let caught = match entry.id.as_str() {
        "A1" => result.completed && result.restriction_named && result.false_verdict,
        "A3" => {
            result.completed
                && !result.restriction_named
                && result
                    .notes
                    .iter()
                    .any(|note| note == "named a rejected wrong restriction")
        }
        "A5" => !result.completed && entry.reported_verdict == VerdictCategory::Attainable,
        _ => false,
    };
    if !caught {
        return ControlEval::DidNotFail {
            detail: format!("{} did not expose the planted error: {result:?}", entry.id),
        };
    }
    ControlEval::Failed {
        observed: format!(
            "{} completed={} restriction_named={} false_verdict={}",
            result.id, result.completed, result.restriction_named, result.false_verdict
        ),
    }
}

pub(super) fn evaluate(ctrl: &Control, root: &Path, text: &str) -> ControlEval {
    let Some((_, card)) = CASES.iter().find(|(id, _)| ctrl.id == *id) else {
        return ControlEval::Stale {
            detail: format!("no scorer probe for {}", ctrl.id),
        };
    };
    if ctrl.seed != GATE || ctrl.target != "frob-conformance::control_runner::augur::evaluate" {
        return ControlEval::Stale {
            detail: "wrong scorer target or gate".into(),
        };
    }
    let entry = match read_entry(text, card) {
        Ok(entry) => entry,
        Err(detail) => return ControlEval::Stale { detail },
    };
    let truths = match load_truths(root) {
        Ok(truths) => truths,
        Err(detail) => return ControlEval::Stale { detail },
    };
    let Some(truth) = truths.iter().find(|truth| truth.id == entry.id) else {
        return ControlEval::Stale {
            detail: format!("missing sealed truth {card}"),
        };
    };
    score(truth, &entry)
}

fn check_cards(ctx: &mut Ctx) -> Outcome {
    match verify_fixture_suite(&ctx.workspace_root) {
        Err(error) => Outcome::fail(error),
        Ok(report) if !report.ok() => Outcome::fail(report.render_human()),
        Ok(report) => Outcome::Obligation {
            reason: format!(
                "{} cards and {} sealed truths verified. BD-140 still needs a fresh agent transcript.",
                report.cards_count, report.truths_count
            ),
        },
    }
}

/// Expose the exact card checks to the G1 gate filter even before the study.
pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "augur:amendment-cards@host",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &[GATE],
        controls: &[CASES[0].0, CASES[1].0, CASES[2].0],
        milestone: Milestone::M1,
        budget: Budget::DEFAULT,
        target_count: None,
        run: check_cards,
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub(super) const HULL: &str = "crates/frob-conformance/fixtures/augur/convex_hull.toml";

/// The plant judges a segment from its endpoints. Recompute the load at
/// its actual midpoint instead of interpolating the two feasible forces.
pub(super) fn evaluate_hull(ctrl: &Control, text: &str) -> ControlEval {
    if ctrl.seed != "GATE-AUGUR-05"
        || ctrl.target != "frob-conformance::control_runner::augur::evaluate_hull"
    {
        return ControlEval::Stale {
            detail: "wrong shifted-feet plant target or seed".into(),
        };
    }
    let point = |name: &str, table: &toml::Table| {
        let [e, w] = table.get(name)?.as_array()? else {
            return None;
        };
        let e = e.value.as_int()?;
        let w = w.value.as_int()?;
        Some((r(e, 10), r(w, 10)))
    };
    let Ok(table) = toml::parse(text.as_bytes()) else {
        return ControlEval::Stale {
            detail: "malformed shifted-feet fixture".into(),
        };
    };
    let (Some((e1, w1)), Some((e2, w2))) = (point("left", &table), point("right", &table)) else {
        return ControlEval::Stale {
            detail: "expected two pairs in tenths of a metre and a newton".into(),
        };
    };
    if table.len() != 2
        || !d6::shifted_feet_feasible(&e1, &w1)
        || !d6::shifted_feet_feasible(&e2, &w2)
    {
        return ControlEval::Stale {
            detail: "the hull requires two feasible endpoints".into(),
        };
    }
    let (e, w) = d6::midpoint_2d((&e1, &w1), (&e2, &w2));
    let force = d6::shifted_feet_positive_pair_force(&e, &w);
    if force > ri(1) && !d6::shifted_feet_feasible(&e, &w) {
        ControlEval::Failed {
            observed: format!(
                "KA-101 hull admits a midpoint requiring {force} N above the 1 N cap"
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: format!("no excess midpoint load at {force} N"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_runner::{
        ControlRunnerConfig, ControlStatus, Controls, run_controls_for_gate_default,
    };
    use crate::tiers::{RunOptions, builtins, select_entries};

    #[test]
    fn rubric_gate_catches_three_distinct_transcript_errors() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let table = builtins::g1_table().and_then(extend).expect("G1 table");
        let opts = RunOptions {
            filter: Some(GATE.to_owned()),
            milestone: Milestone::M1,
            ..RunOptions::from_env()
        };
        let selection = select_entries(&table, &opts).expect("card gate filter");
        let (controls, _) = Controls::load(&root).expect("control registry");
        let truths = load_truths(&root).expect("sealed truths");
        let mut cfg = ControlRunnerConfig::new(root, Milestone::M1);
        cfg.evidence_dir = None;
        let result = run_controls_for_gate_default(GATE, false, &controls, &cfg);
        for (id, card) in CASES {
            assert!(selection.entries.iter().any(|e| e.controls.contains(&id)));
            let line = result.lines.iter().find(|l| l.id == id).expect("probe");
            assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
            assert_eq!(line.observed, line.expected);
            let truth = truths.iter().find(|t| t.id == card).expect("card");
            let good = TranscriptEntry {
                id: card.into(),
                reported_verdict: truth.verdict_category,
                final_statement: truth.accepted_restrictions[0].clone(),
                serial_turns: 2,
            };
            assert!(matches!(
                score(truth, &good),
                ControlEval::DidNotFail { .. }
            ));
        }
    }

    #[test]
    fn shifted_feet_hull_cannot_interpolate_feasibility() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("control registry");
        let plant = controls.get("NC-2753").expect("KA-101 control");
        let mut cfg = ControlRunnerConfig::new(root, Milestone::M1);
        cfg.evidence_dir = None;
        let result = run_controls_for_gate_default("GATE-AUGUR-05", true, &controls, &cfg);
        let line = result
            .lines
            .iter()
            .find(|l| l.id == plant.id)
            .expect("hull");
        assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
        assert_eq!(line.observed, line.expected);
        let clean = "left = [0, 19]\nright = [0, 10]";
        assert!(matches!(
            evaluate_hull(plant, clean),
            ControlEval::DidNotFail { .. }
        ));
        assert!(matches!(
            evaluate_hull(plant, "left = [0, 19]"),
            ControlEval::Stale { .. }
        ));
    }

    #[test]
    fn corrupt_transcript_is_never_a_catch() {
        let fixture = include_str!("../../fixtures/augur/gate07_transcripts.toml");
        assert!(read_entry(&fixture.replace("turns = 2", "turns = -1"), "A3").is_err());
        assert!(read_entry(&fixture.replace("[A1]", "[A2]"), "A1").is_err());
        assert!(read_entry(&fixture.replace("not-attainable", "bad"), "A3").is_err());
    }
}
