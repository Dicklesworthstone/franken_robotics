//! Host bindings for the composite answers in §38.17 and §38.18.
//! The registered truths are sentences. Render the measured components in
//! their published notation, never by reading or interpolating the truth.
use frob_core::registry::toml;
use frob_core::testkit::registry::{Control, Row, Tolerance};

use super::{Ctx, Measured, Outcome, ReceiptMeasured, Site};
use crate::compendium::{
    d1::{Pose, Twist, adjoint_matrix, cayley_se3},
    d5::{FiniteGroup, Perm, burnside_orbit_count},
    d7::{IntervalQ, tube_inclusion_holds_1d, tube_inclusion_wrong_erosion_sign_1d},
    rat::{Rat, Vec3, Vec6, mat3_eye, mat6_vec, r, ri, vec3_scale, vec3_sub},
};
use crate::control_runner::ControlEval;

mod physical;
pub use physical::{thermal, wheel};

fn exact(fixture: &str, value: String, threshold: &str) -> Outcome {
    Outcome::Pass {
        measured: Some(Measured::exact(fixture, value, "exact", threshold)),
        determinism: Some(frob_core::evidence::DetClass::D0Exact),
        synthetic: true,
    }
}

// Translation is linear in v for fixed ω. A central difference along e₁
// is exact for any nonzero step. Independently test (I − ω̂/2)·dp = e₁
// on the group action at a nonzero point, including the unpaired mutant.
fn cayley_sample(unpaired: bool) -> (Pose, Vec3) {
    let at = |n| {
        let x = Twist::new([ri(0), ri(0), ri(2)], [r(n, 8), ri(0), ri(0)]);
        let mut pose = cayley_se3(&x);
        if unpaired {
            pose.p = x.v;
        }
        pose
    };
    let point = [ri(1), ri(-2), ri(3)];
    let delta = vec3_sub(&at(9).act_point(&point), &at(7).act_point(&point));
    (at(8), vec3_scale(&ri(4), &delta))
}

fn differential_holds([x, y, z]: &Vec3) -> bool {
    x + y == ri(1) && y == x && z.is_zero()
}

pub fn cayley() -> Outcome {
    let (pose, derivative) = cayley_sample(false);
    if !differential_holds(&derivative)
        || pose.p != derivative
        || pose.r != [[0, -1, 0], [1, 0, 0], [0, 0, 1]].map(|row| row.map(ri))
    {
        return Outcome::fail(format!(
            "Cayley R={:?}, p={:?}, d/dv₁={derivative:?}",
            pose.r, pose.p
        ));
    }
    let rotation = format!("{:?}", pose.r).replace('-', "−");
    let [x, y, z] = pose.p;
    exact(
        "cayley-se3",
        format!(
            "Rotation cay(ω̂) = {rotation} (quarter turn about z); translation (I − ω̂/2)⁻¹·v = ({x}, {y}, {z})"
        ),
        "exact quarter turn and (I − ω̂/2)·dp/dv₁ = e₁",
    )
}

// A fixed directed edge needs a fixed source colouring and a fixed
// changed foot. Each such foot has two distinct destination colours.
fn contact_counts(forward_sensor: bool) -> (u128, usize) {
    let mut swaps = vec![Perm::new(vec![1, 0, 3, 2])];
    if !forward_sensor {
        swaps.push(Perm::new(vec![2, 3, 0, 1]));
    }
    let group = FiniteGroup::from_generators(4, &swaps);
    let fixed_edges: usize = group
        .elements
        .iter()
        .map(|p| {
            let feet = (0..group.degree).filter(|&i| p.apply(i) == i).count();
            let sources = (0..p.cycle_count()).fold(1, |n, _| n * 3);
            sources * feet * 2
        })
        .sum();
    (burnside_orbit_count(&group, 3), fixed_edges / group.order())
}

pub fn contacts(_: &mut Ctx) -> Outcome {
    let (ms, mt) = contact_counts(false);
    let (os, ot) = contact_counts(true);
    if (ms, mt, os, ot) != (27, 162, 45, 324) {
        return Outcome::fail(format!("mechanical={ms}/{mt}, observed={os}/{ot}"));
    }
    exact(
        "contact-strata",
        format!(
            "Under the four-element leg-permutation group (C₂ × C₂): {ms} strata and {mt} transitions; under the two-element observation subgroup left by a forward-facing sensor: {os} strata and {ot} transitions"
        ),
        "exact strata and directed edges under both groups",
    )
}

#[derive(Clone, Copy)]
struct Arm {
    successes: i64,
    valid: i64,
    unresolved: i64,
}

const BASELINE: Arm = Arm {
    successes: 60,
    valid: 100,
    unresolved: 0,
};
const CANDIDATE: Arm = Arm {
    successes: 2,
    valid: 2,
    unresolved: 98,
};

impl Arm {
    fn bounds(self) -> [Rat; 2] {
        let n = self.valid + self.unresolved;
        [r(self.successes, n), r(self.successes + self.unresolved, n)]
    }
}

fn rank(base: Arm, candidate: Arm) -> &'static str {
    let [bl, bh] = base.bounds();
    let [cl, ch] = candidate.bounds();
    if cl > bh {
        "candidate"
    } else if ch < bl {
        "baseline"
    } else {
        "no preference"
    }
}

pub fn ranking(_: &mut Ctx) -> Outcome {
    let [lo, hi] = CANDIDATE.bounds();
    let complete = r(CANDIDATE.successes, CANDIDATE.valid);
    let verdict = rank(BASELINE, CANDIDATE);
    if verdict != "no preference" || lo != r(1, 50) || hi != ri(1) || complete != ri(1) {
        return Outcome::fail(format!(
            "complete={complete}, [{lo},{hi}], verdict={verdict}"
        ));
    }
    exact(
        "unresolved-outcomes",
        format!(
            "Complete-case rate {}%; success rate in [{}%, {}%]; verdict: {verdict}; unresolved counts reported per arm and re-run on referee before ranking promotion",
            &complete * &ri(100),
            &lo * &ri(100),
            &hi * &ri(100)
        ),
        &format!(
            "strictly separated intervals for promotion, referee reruns required (baseline={}, candidate={})",
            BASELINE.unresolved, CANDIDATE.unresolved
        ),
    )
}

// Both probes lie inside the reachable interval. Singleton guards force
// the inclusion check to consider each of the two disputed successors.
fn tube_probes(wrong_sign: bool) -> [bool; 2] {
    let cell = IntervalQ::new(ri(0), ri(1));
    let error = IntervalQ::new(ri(0), r(1, 10));
    let zero = IntervalQ::new(ri(0), ri(0));
    let check = if wrong_sign {
        tube_inclusion_wrong_erosion_sign_1d
    } else {
        tube_inclusion_holds_1d
    };
    [1, 19].map(|n| {
        check(
            &cell,
            &error,
            Some(&IntervalQ::new(r(n, 20), r(n, 20))),
            &zero,
            &cell,
        )
    })
}

pub fn tube(_: &mut Ctx) -> Outcome {
    let cell = IntervalQ::new(ri(0), ri(1));
    let error = IntervalQ::new(ri(0), r(1, 10));
    let Some(bounds) = cell.pontryagin_sub(&error.negate()) else {
        return Outcome::fail("empty one-sided erosion");
    };
    if bounds != IntervalQ::new(r(1, 10), ri(1)) || tube_probes(false) != [false, true] {
        return Outcome::fail(format!(
            "one-sided erosion {bounds:?}, probes {:?}",
            tube_probes(false)
        ));
    }
    exact(
        "tube-erosion-one-sided",
        format!(
            "Admissible true successors are [{}, {}] ([{:.1}, {:.1}]), the erosion by −E",
            bounds.lo,
            bounds.hi,
            bounds.lo.to_f64(),
            bounds.hi.to_f64()
        ),
        "exact K ⊖ (−E), reject 1/20 and admit 19/20",
    )
}

// The tail Jacobian is −Ad(T₂₁). Transporting along the edge in the
// opposite direction preserves the angular residual but flips the y error.
fn edge_residual(wrong_side: bool) -> Vec6 {
    let t12 = Pose::new(mat3_eye(), [ri(1), ri(0), ri(0)]);
    let frame = if wrong_side { t12 } else { t12.inverse() };
    let delta = [ri(0), ri(0), r(1, 100), ri(0), ri(0), ri(0)];
    mat6_vec(&adjoint_matrix(&frame), &delta).map(|x| -x)
}

pub fn calibration() -> Outcome {
    let residual = edge_residual(false);
    if residual != [ri(0), ri(0), r(-1, 100), ri(0), r(-1, 100), ri(0)] {
        return Outcome::fail(format!("tail residual {residual:?}"));
    }
    let [a, b, c, x, y, z] = residual.map(|q| q.to_f64().to_string().replace('-', "−"));
    exact(
        "extrinsic-graph-edge",
        format!(
            "r₁₂ = −Ad(T̂₂₁)·δ₁ has angular part ({a}, {b}, {c}) rad and linear part ({x}, {y}, {z}) m (sensor 2 appears at (1, {y}, {z}) m)"
        ),
        "exact tail Jacobian, negative lateral residual",
    )
}

// assert_ka's scalar rational and table-of-counts parsers cannot represent
// these composite strings. Require the entire published witness, including all
// components and the verdict, even if a cell is relabelled as free text.
pub(super) fn compare(row: &Row, site: Site, m: &ReceiptMeasured) -> Option<Result<(), String>> {
    let (fixture, kind, control, inputs) = match row.id.as_str() {
        "KA-836" => (
            "thermal-runaway-card2",
            "real",
            "NC-0572",
            "Thermal runaway, second card. Constant current I = 25.4 A; winding resistance R₀ = 0.54 Ω referenced to T₀ = 20 °C; temperature coefficient α = 0.00393 K⁻¹; heat capacity C = 140 J/K; conductance to ambient G = 1/2.2 W/K; ambient and initial winding temperature 25 °C; limit 120 °C",
        ),
        "KA-838" => (
            "contact-strata",
            "counts",
            "NC-0573",
            "Four feet, each open, stick or slip (3⁴ = 81 states; 81·8 = 648 one-foot transitions)",
        ),
        "KA-840" => (
            "wheel-sharp-lip",
            "real",
            "NC-0574",
            "A single wheel at a sharp lip. Axle load W = 25 N; lip height h = 12 mm; pure drive couple M; a = √(2·r·h − h²), b = r − h; lift-off needs M = W·a and friction μ ≥ a/b",
        ),
        "KA-842" => (
            "unresolved-outcomes",
            "verdict",
            "NC-0564",
            "Baseline: 60 successes in 100 valid trials. Candidate: 2 successes in 2 valid trials and 98 unresolved",
        ),
        "KA-845" => (
            "cayley-se3",
            "rational",
            "NC-0563",
            "ω = (0, 0, 2), v = (1, 0, 0); cay(x) = (I − x/2)⁻¹·(I + x/2)",
        ),
        "KA-846" => (
            "tube-erosion-one-sided",
            "rational",
            "NC-0571",
            "measured state cell [0, 1]; true state = measured + e with e ∈ E = [0, 0.1]",
        ),
        "KA-849" => (
            "extrinsic-graph-edge",
            "rational",
            "NC-0567",
            "translation (1, 0, 0) m; sensor 1 mount rotated δ₁ = 0.01 rad about z; sensor 2 exact",
        ),
        _ => return None,
    };
    let (unit, tolerance) = match row.id.as_str() {
        "KA-836" => ("W,K,s", Tolerance::Abs("0.1".into())),
        "KA-840" => ("mm,N·m", Tolerance::PrintedDigits(4)),
        _ => ("exact", Tolerance::Exact),
    };
    let same_inputs = match row.id.as_str() {
        "KA-836" | "KA-840" => row.case == inputs,
        _ => row.case.contains(inputs),
    };
    if !same_inputs {
        return Some(Err(format!(
            "{} requires {inputs}, found {}",
            row.id, row.case
        )));
    }
    Some(
        if site == Site::Host
            && m.name == fixture
            && m.unit == unit
            && row.fixture == fixture
            && row.truth.kind == kind
            && row.tolerance == tolerance
            && row.control.nc.iter().any(|id| id == control)
            && row.truth.value.as_str() == Some(m.value.as_str())
        {
            Ok(())
        } else {
            Err(format!(
                "{}@{}: expected {fixture} {kind} {:?} with {control}, measured {}={}",
                row.id,
                site.as_str(),
                row.truth.value,
                m.name,
                m.value
            ))
        },
    )
}

pub(crate) fn plant(ctrl: &Control, text: &str) -> ControlEval {
    let stale = || ControlEval::Stale {
        detail: format!("{} invalid adopted-row plant", ctrl.id),
    };
    let Ok(doc) = toml::parse(text.as_bytes()) else {
        return stale();
    };
    let Some(case) = doc
        .get("cases")
        .and_then(|v| v.as_table())
        .and_then(|cases| cases.get(&ctrl.id))
        .and_then(|v| v.as_table())
    else {
        return stale();
    };
    let field = |key| case.get(key).and_then(|v| v.as_str());
    let missed = || ControlEval::DidNotFail {
        detail: format!("{} shortcut was not detected", ctrl.id),
    };
    let (reason, evidence) = match (
        ctrl.id.as_str(),
        ctrl.target.as_str(),
        field("shortcut"),
        field("milestone"),
    ) {
        (
            "NC-0563",
            "frob-conformance::known_answers::late::cayley_rigid_motion",
            Some("unpaired Cayley translation"),
            Some("M0"),
        ) => {
            let (coupled, good) = cayley_sample(false);
            let (unpaired, bad) = cayley_sample(true);
            if !differential_holds(&good)
                || differential_holds(&bad)
                || coupled.p == unpaired.p
                || coupled.r != unpaired.r
            {
                return missed();
            }
            (
                "mismatch: unpaired Cayley translation fails M0 late row on GATE-GAUNT-11",
                format!(
                    "p={:?} vs {:?}, d/dv₁={bad:?} vs {good:?}",
                    unpaired.p, coupled.p
                ),
            )
        }
        (
            "NC-0564",
            "frob-conformance::known_answers::late::unresolved_outcomes_ranking",
            Some("complete-case ranking"),
            Some("M1"),
        ) => {
            let dropped = Arm {
                unresolved: 0,
                ..CANDIDATE
            };
            let verdict = rank(BASELINE, dropped);
            if verdict != "candidate" || rank(BASELINE, CANDIDATE) != "no preference" {
                return missed();
            }
            (
                "mismatch: complete-case ranking fails M1 late row on GATE-GAUNT-11",
                format!(
                    "discarding {} unresolved trials prefers {verdict}",
                    CANDIDATE.unresolved
                ),
            )
        }
        (
            "NC-0567",
            "frob-conformance::known_answers::late::extrinsic_graph_edge",
            Some("adjoint on the wrong side"),
            Some("M3"),
        ) => {
            let correct = edge_residual(false);
            let flipped = edge_residual(true);
            if correct[4] != r(-1, 100) || flipped[4] != r(1, 100) || correct[..3] != flipped[..3] {
                return missed();
            }
            (
                "mismatch: wrong-side adjoint fails M3 extrinsic edge row on GATE-GAUNT-11",
                format!("y={} vs {} m", flipped[4], correct[4]),
            )
        }
        (
            "NC-0571",
            "frob-conformance::known_answers::late::one_sided_tube_erosion",
            Some("erosion by E"),
            Some("M8"),
        ) => {
            let correct = tube_probes(false);
            let reversed = tube_probes(true);
            if correct != [false, true] || reversed != [true, false] {
                return missed();
            }
            (
                "mismatch: erosion by E fails M8 tube-erosion row on GATE-GAUNT-11",
                format!("1/20 and 19/20: {reversed:?} vs {correct:?}"),
            )
        }
        (
            "NC-0572",
            "frob-conformance::known_answers::corrected::thermal_runaway",
            Some("resistance referenced to 25 C"),
            Some("M1"),
        ) if case.get("row").and_then(|v| v.as_int()) == Some(1) => {
            let Some(evidence) = physical::thermal_shortcuts() else {
                return missed();
            };
            (
                "mismatch: 25 C resistance misses runaway time beyond 0.1 s on GATE-FID-09",
                evidence,
            )
        }
        (
            "NC-0573",
            "frob-conformance::known_answers::corrected::contact_strata",
            Some("the mechanical group"),
            Some("M1"),
        ) if case.get("row").and_then(|v| v.as_int()) == Some(3) => {
            let mechanical = contact_counts(false);
            let observed = contact_counts(true);
            if mechanical.0 >= observed.0 || mechanical.1 >= observed.1 {
                return missed();
            }
            (
                "mismatch: mechanical group yields wrong exact contact strata count on GATE-FID-09",
                format!("{mechanical:?} vs {observed:?}"),
            )
        }
        (
            "NC-0574",
            "frob-conformance::known_answers::corrected::wheel_at_lip",
            Some("torque alone"),
            Some("M1"),
        ) if case.get("row").and_then(|v| v.as_int()) == Some(5) => {
            let Some(evidence) = physical::torque_shortcut() else {
                return missed();
            };
            (
                "mismatch: torque alone misclassifies exact wheel-at-lip admission on GATE-FID-09",
                evidence,
            )
        }
        _ => return stale(),
    };
    if ctrl.expect != reason || field("milestone") != ctrl.due.as_deref() {
        return stale();
    }
    ControlEval::Failed {
        observed: format!("{reason}: {evidence}"),
    }
}

#[cfg(test)]
mod tests {
    use super::{Arm, BASELINE, ReceiptMeasured, Site, compare, rank, toml};
    use frob_core::testkit::registry::KnownAnswers;
    use std::path::Path;

    #[test]
    fn composite_checks_reject_partial_answers_and_drift() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (known, _) = KnownAnswers::load(&root).unwrap();
        for (id, correct, wrong) in [
            ("KA-836", "33.49 s", "34.08 s"),
            ("KA-840", "only 75 mm", "both 60 and 75 mm"),
            ("KA-845", "−1", "1"),
            ("KA-845", "(1/2, 1/2, 0)", "(1, 0, 0)"),
            ("KA-846", "[1/10, 1]", "[0, 9/10]"),
            ("KA-849", "−0.01, 0) m", "+0.01, 0) m"),
            ("KA-838", "324 transitions", "162 transitions"),
            ("KA-842", "no preference", "candidate"),
        ] {
            let mut row = known.get(id).unwrap().clone();
            let mut m = ReceiptMeasured {
                class: None,
                parity: None,
                name: row.fixture.clone(),
                unit: match id {
                    "KA-836" => "W,K,s",
                    "KA-840" => "mm,N·m",
                    _ => "exact",
                }
                .into(),
                value: row.truth.value.as_str().unwrap().into(),
                threshold: "exact".into(),
            };
            assert_eq!(compare(&row, Site::Host, &m), Some(Ok(())));
            assert!(compare(&row, Site::Auditor, &m).unwrap().is_err());
            let mut wrong_unit = m.clone();
            wrong_unit.unit = "other".into();
            assert!(compare(&row, Site::Host, &wrong_unit).unwrap().is_err());
            let mut changed = row.clone();
            if matches!(id, "KA-836" | "KA-840") {
                changed.case.push('0');
                assert!(compare(&changed, Site::Host, &m).unwrap().is_err());
            }
            changed.tolerance = super::Tolerance::Abs("1".into());
            assert!(compare(&changed, Site::Host, &m).unwrap().is_err());
            changed.tolerance = row.tolerance.clone();
            changed.case = "different inputs".into();
            assert!(compare(&changed, Site::Host, &m).unwrap().is_err());
            m.value = m.value.replace(correct, wrong);
            assert!(compare(&row, Site::Host, &m).unwrap().is_err());
            row.truth.kind = "text".into();
            row.truth.value = toml::Value::Str(m.value.clone());
            assert!(compare(&row, Site::Host, &m).unwrap().is_err());
        }
    }

    #[test]
    fn wrong_or_missing_shortcut_is_stale() {
        use frob_core::testkit::registry::Controls;
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).unwrap();
        for id in [
            "NC-0563", "NC-0564", "NC-0567", "NC-0571", "NC-0572", "NC-0573", "NC-0574",
        ] {
            let c = controls.get(id).unwrap();
            let fixture = std::fs::read_to_string(root.join(c.fixture.as_ref().unwrap())).unwrap();
            let changed = fixture.replace("shortcut =", "absent =");
            for stale in [changed.as_str(), "not a table"] {
                assert!(
                    matches!(super::plant(c, stale), super::ControlEval::Stale { .. }),
                    "{id}"
                );
            }
        }
    }

    #[test]
    fn ranking_requires_strict_separation_in_either_direction() {
        let touching = Arm {
            successes: 60,
            valid: 60,
            unresolved: 40,
        };
        let separated = Arm {
            successes: 61,
            valid: 61,
            unresolved: 39,
        };
        assert_eq!(rank(BASELINE, touching), "no preference");
        assert_eq!(rank(touching, BASELINE), "no preference");
        assert_eq!(rank(BASELINE, separated), "candidate");
        assert_eq!(rank(separated, BASELINE), "baseline");
    }
}
