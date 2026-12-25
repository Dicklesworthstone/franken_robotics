//! Read each gate's actual test output. A successful test process alone
//! cannot discharge a missing measurement or a relaxed threshold.
use super::sibling::with_report;
use crate::admission::{MeasureRelation, MeasuredEntry};
use crate::tiers::{Budget, Entry, Measured, Milestone, Outcome, Site, Tier};
use frob_core::{evidence::DetClass, testkit::CmpOp};

type Requirement = (&'static str, &'static str, MeasureRelation, f64);
const SUPPORT: &[Requirement] = &[
    ("support_gap_err_max_m", "m", MeasureRelation::Le, 1e-12),
    ("normal_err_max", "1", MeasureRelation::Le, 1e-12),
    ("boxes", "boxes", MeasureRelation::Eq, 1000.),
    ("penetrations", "boxes", MeasureRelation::Ge, 1.),
];
const PORTS: &[Requirement] = &[
    ("power_sum_rel_max", "1", MeasureRelation::Le, 1e-12),
    ("states_per_junction", "states", MeasureRelation::Eq, 1000.),
    ("material_pairs", "pairs", MeasureRelation::Ge, 1.),
    ("dry_law_pairs", "pairs", MeasureRelation::Ge, 1.),
    ("law_parameters", "parameters", MeasureRelation::Ge, 1.),
    (
        "parameters_without_provenance",
        "parameters",
        MeasureRelation::Eq,
        0.,
    ),
];
const FIXED: &[Requirement] = &[
    ("ift_rel_err", "1", MeasureRelation::Le, 1e-12),
    ("nonlinear_rel_err", "1", MeasureRelation::Le, 1e-7),
    ("contractions", "cases", MeasureRelation::Eq, 100.),
    ("cyclic_orders", "groups", MeasureRelation::Eq, 4.),
];

fn judge(requirements: &[Requirement], measured: &[MeasuredEntry]) -> Outcome {
    if measured.len() != requirements.len() {
        return Outcome::fail(format!(
            "needed {} measurements, got {}",
            requirements.len(),
            measured.len()
        ));
    }
    let mut headline = None;
    for &(name, unit, op, bound) in requirements {
        let Some(m) = measured.iter().find(|m| m.name == name) else {
            return Outcome::fail(format!("missing {name}"));
        };
        let Some(value) = m.value else {
            return Outcome::fail(format!("{name} has no value"));
        };
        let number = value.as_f64();
        if m.unit != unit
            || m.relation != op
            || m.threshold.as_f64() != bound
            || !number.is_finite()
            || number < 0.
            || (op != MeasureRelation::Le && number.fract() != 0.)
            || !op.satisfied(value, m.threshold)
        {
            return Outcome::fail(format!(
                "{name} {number:e} {} needs {} {bound:e} {unit}",
                m.unit,
                op.as_str()
            ));
        }
        if headline.is_none() {
            headline = Some(Measured::bounded(
                name,
                number.to_string(),
                unit,
                CmpOp::Le,
                bound.to_string(),
                true,
            ));
        }
    }
    Outcome::Pass {
        measured: headline,
        determinism: Some(DetClass::D2PerBackend),
        synthetic: false,
    }
}

pub(super) fn extend(rows: &mut Vec<Entry>) {
    let support = Entry {
        id: "airlock:box-support@referee",
        tier: Tier::G1KnownAnswers,
        site: Site::Referee,
        gates: &["INT-FSIM-08"],
        controls: &["NC-2820", "NC-2821"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |_| with_report("INT-FSIM-08", "int_fsim_08::", |m| judge(SUPPORT, m)),
    };
    rows.extend([
        support,
        Entry {
            id: "airlock:power-and-provenance@referee",
            gates: &["INT-FSIM-09"],
            controls: &["NC-2822", "NC-2823", "NC-2824"],
            run: |_| with_report("INT-FSIM-09", "int_fsim_09::", |m| judge(PORTS, m)),
            ..support
        },
        Entry {
            id: "airlock:implicit-fixed-point@host",
            site: Site::Host,
            gates: &["INT-FSIM-10"],
            controls: &["NC-2825", "NC-2826"],
            run: |_| with_report("INT-FSIM-10", "int_fsim_10::", |m| judge(FIXED, m)),
            ..support
        },
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::admission::MeasureNum;

    #[test]
    fn admission_reports_cannot_omit_or_relax_secondary_clauses() {
        for spec in [SUPPORT, PORTS, FIXED] {
            let controls: Vec<_> = spec
                .iter()
                .map(|&(name, unit, relation, n)| MeasuredEntry {
                    name: name.to_owned(),
                    unit: unit.to_owned(),
                    value: Some(MeasureNum::Float(n)),
                    relation,
                    threshold: MeasureNum::Float(n),
                })
                .collect();
            assert!(matches!(
                judge(spec, &controls),
                Outcome::Pass {
                    determinism: Some(DetClass::D2PerBackend),
                    ..
                }
            ));
            assert!(matches!(judge(spec, &controls[1..]), Outcome::Fail { .. }));
            for i in 0..controls.len() {
                let mut wrong = controls.clone();
                wrong[i].value = None;
                assert!(matches!(judge(spec, &wrong), Outcome::Fail { .. }));
                wrong[i].value = Some(MeasureNum::Float(0.5));
                wrong[i].threshold = MeasureNum::Float(0.5);
                assert!(matches!(judge(spec, &wrong), Outcome::Fail { .. }));
                wrong[i] = controls[(i + 1) % controls.len()].clone();
                assert!(matches!(judge(spec, &wrong), Outcome::Fail { .. }));
            }
        }
    }
}
