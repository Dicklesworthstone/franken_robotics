//! Independent probes for the airlock hand cases. Compiled only for the
//! tests and the gauntlet. They cannot attest to a sibling's behavior.
use super::{Budget, Control, ControlEval, Entry, Milestone, Outcome, Site, Tier, open};
use crate::compendium::d1::constant_twist_chord;
use frob_core::registry::toml::{self, Value};
use frob_weights::{
    WeightsError,
    stride::{ByteStrides, NegativeStridePolicy},
};
use std::f64::consts::{FRAC_2_PI, PI};

pub(in crate::control_runner) const FIXTURE: &str =
    "crates/frob-conformance/fixtures/gauntlet/airlock.toml";
const DRIVE: &str = "INT-FSIM-05";
const PPO: &str = "INT-FSIM-06";
const STRIDE: &str = "INT-FNP-02";

type Chord = fn(f64, f64, f64, f64) -> (f64, f64);

fn drive(chord: Chord, mut heading: f64, v: f64, omega: f64, dt: f64, steps: usize) -> (f64, f64) {
    let (mut x, mut y) = (0., 0.);
    for _ in 0..steps {
        let (dx, dy) = chord(v, omega, dt, heading);
        x += dx;
        y += dy;
        heading += omega * dt;
    }
    (x, y)
}

// BD-033. The threshold is on angular speed. Adding one step of yaw
// to 32 radians rounds back to 32, erasing both sine differences.
fn threshold_branch_drive(v: f64, omega: f64, dt: f64, heading: f64) -> (f64, f64) {
    if omega.abs() <= 1e-12 {
        return (v * dt * heading.cos(), v * dt * heading.sin());
    }
    let next = heading + omega * dt;
    (
        v / omega * (next.sin() - heading.sin()),
        v / omega * (heading.cos() - next.cos()),
    )
}

fn near_straight(chord: Chord, heading: f64, gap: f64) -> (f64, f64) {
    let right = 1.0 + gap;
    drive(
        chord,
        heading,
        (right + 1.) / 2.,
        (right - 1.) / 0.5,
        1. / 400.,
        400,
    )
}

fn compare((x, y): (f64, f64), (a, b): (f64, f64)) -> Result<(), String> {
    if (x - a).hypot(y - b) <= 1e-12 {
        Ok(())
    } else {
        Err(format!("chord ({x},{y}) differs from ({a},{b})"))
    }
}

fn chords() -> Result<(), String> {
    for theta in [0., PI / 2., 32., 1e6] {
        compare(
            constant_twist_chord(1., 0., 1., theta),
            (theta.cos(), theta.sin()),
        )?;
    }
    let chord = near_straight(constant_twist_chord, 32., 6e-13);
    compare(chord, (32_f64.cos(), 32_f64.sin()))?;
    compare(
        chord,
        near_straight(constant_twist_chord, 32. - 10. * PI, 6e-13),
    )?;
    compare(
        drive(constant_twist_chord, 0., 1., 0.5, 1. / 400., 800),
        constant_twist_chord(1., 0.5, 2., 0.),
    )?;
    compare(constant_twist_chord(1., PI, 1., 0.), (0., FRAC_2_PI))
}

// BD-034 A. With z² = 3/2 and the action fixed, dρ/d log σ = ρ/2.
// Differentiate the *scalar* surrogate independently of the branch test.
fn numerical_slope(rho: f32, advantage: f32) -> f32 {
    let objective = |h: f32| {
        let r = rho * (-h + 0.75 * (1.0 - (-2.0 * h).exp())).exp();
        (r * advantage).min(r.clamp(0.8, 1.2) * advantage)
    };
    (objective(0.005) - objective(-0.005)) / 0.01
}

fn gradients(advantage: f32, reversed: bool) -> [f32; 3] {
    [0.5_f32, 1., 2.].map(|r| {
        let raw = r * advantage;
        let clipped = r.clamp(0.8, 1.2) * advantage;
        let active = if reversed && advantage < 0. {
            raw >= clipped
        } else {
            raw <= clipped
        };
        if active { raw * 0.5 } else { 0. }
    })
}

// B and C. Half squared loss with target zero, then two independent
// one-observation episodes in a frozen recurrent policy.
fn critic_gradient(current: f32, stored: f32, stale: bool) -> f32 {
    let value = if stale { stored } else { current };
    let (coefficient, target) = (0.5, 0.);
    2. * coefficient * (value - target)
}

fn likelihood_ratios(leak: bool) -> [f32; 2] {
    let mut h = 0.0_f32;
    let action = 1.0_f32.tanh();
    [1., 1.].map(|observation| {
        if !leak {
            h = 0.;
        }
        h = (h + observation).tanh();
        (-0.5 * (h - action).powi(2)).exp()
    })
}

fn ppo() -> Result<(), String> {
    for (advantage, expected) in [(-1., [0., -0.5, -1.]), (1., [0.25, 0.5, 0.])] {
        let analytic = gradients(advantage, false);
        for (i, rho) in [0.5, 1., 2.].into_iter().enumerate() {
            let value = numerical_slope(rho, advantage);
            let target: f32 = expected[i];
            let tolerance = if target == 0. {
                0.001
            } else {
                0.001 * target.abs()
            };
            if !value.is_finite()
                || (target - analytic[i]).abs() > tolerance
                || (value - analytic[i]).abs() > tolerance
            {
                return Err(format!(
                    "PPO slope for advantage {advantage}, ratio {rho}: {value} versus {}",
                    analytic[i]
                ));
            }
        }
    }
    if (critic_gradient(2., 0., false) - 2.).abs() <= 1e-6
        && likelihood_ratios(false)
            .iter()
            .all(|x| (x - 1.).abs() <= 1e-6)
    {
        Ok(())
    } else {
        Err("BD-034 clean critic or reset disagrees with KA-774".into())
    }
}

fn layout() -> Result<usize, WeightsError> {
    let normal = ByteStrides::contiguous_c(vec![2, 2], 4)?;
    let index = normal.to_element_strides()?.flat_index(&[1, 1])?;
    let signed = ByteStrides::new(vec![2, 2], vec![8, -4], 4, 4)?;
    let view = [0.0_f32, 1., 2., 3.];
    let copy = signed.convert_buffer(&view, NegativeStridePolicy::MaterializeCopy)?;
    if index != 3
        || !copy.materialized_copy
        || copy.data != [1., 0., 3., 2.]
        || !matches!(
            signed.convert_buffer(&view, NegativeStridePolicy::RefuseZeroCopy),
            Err(WeightsError::InvalidStride { .. })
        )
    {
        return Err(WeightsError::InvalidStride {
            detail: "KA-777 layout or copy charge mismatch".into(),
        });
    }
    Ok(index)
}

fn challenge(id: &str, text: &str) -> Result<Option<String>, String> {
    let p = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
    let n = |key: &str| {
        p.get(key)
            .and_then(Value::as_int)
            .and_then(|i| i32::try_from(i).ok())
            .map(f64::from)
            .ok_or_else(|| format!("expected integer {key}"))
    };
    let flag = |key: &str| {
        p.get(key)
            .and_then(Value::as_bool)
            .ok_or_else(|| format!("expected bool {key}"))
    };
    let observation = match id {
        "NC-2799" => {
            let heading = n("heading_rad")?;
            let gap = n("speed_gap_femtometres_per_s")? / 1e15;
            let (x, y) = near_straight(threshold_branch_drive, heading, gap);
            (x == 0. && y == 0.)
                .then(|| format!("airlock threshold branch loses 1 m at heading {heading}"))
        }
        "NC-2800" => {
            let (_, correct) = constant_twist_chord(1., PI, 1., 0.);
            let y = if flag("omit_sinc")? {
                (PI / 2.).sin()
            } else {
                correct
            };
            ((y - correct).abs() > 1e-12)
                .then(|| format!("airlock half-turn y={y} versus {correct:.8}"))
        }
        "NC-2801" => {
            let [a, b, c] = gradients(-1., flag("reverse_negative_clip")?);
            ((a - numerical_slope(0.5, -1.)).abs() > 1e-3
                && (c - numerical_slope(2., -1.)).abs() > 1e-3)
                .then(|| format!("airlock reversed clip slopes {a:.2} {b:.2} {c:.2}"))
        }
        "NC-2802" => {
            let value = critic_gradient(2., 0., flag("read_stored_critic")?);
            ((value - 2.).abs() > 1e-6)
                .then(|| format!("airlock stale critic gradient {value} versus 2"))
        }
        "NC-2803" => {
            let [first, second] = likelihood_ratios(flag("carry_history")?);
            // Compare the packed f32 result to the closed form in f64. The
            // sixth printed decimal of this case straddles an f32 rounding boundary.
            let mu = 1.0_f64.tanh();
            let leaked = (-0.5 * ((1. + mu).tanh() - mu).powi(2)).exp();
            ((first - 1.).abs() <= 1e-6
                && (f64::from(second) - leaked).abs() <= 1e-6
                && (second - 1.).abs() > 1e-6)
                .then(|| format!("airlock carried history ratios {first} {second:.5}"))
        }
        "NC-2804" => {
            let correct = layout().map_err(|e| e.to_string())?;
            let Some([a, b]) = p.get("element_strides").and_then(Value::as_array) else {
                return Err("expected two strides".into());
            };
            let stride = |x: &Value| {
                x.as_int()
                    .and_then(|i| usize::try_from(i).ok())
                    .ok_or("unsigned stride")
            };
            let bad = stride(&a.value)?
                .checked_add(stride(&b.value)?)
                .ok_or("offset overflow")?;
            let buffer: [f32; 16] = std::array::from_fn(|i| i as f32);
            let value = buffer
                .get(bad)
                .ok_or("the wrong offset must remain in bounds")?;
            (*value != buffer[correct])
                .then(|| format!("airlock F32 [1,1] reads element {value} instead of {correct}"))
        }
        _ => return Err("unrecognized hand case".into()),
    };
    Ok(observation)
}

pub(in crate::control_runner) fn evaluate(ctrl: &Control, text: &str) -> ControlEval {
    let (owner, clean) = match ctrl.id.as_str() {
        "NC-2799" | "NC-2800" => (DRIVE, chords()),
        "NC-2801" | "NC-2802" | "NC-2803" => (PPO, ppo()),
        "NC-2804" => (STRIDE, layout().map(|_| ()).map_err(|e| e.to_string())),
        _ => {
            return ControlEval::Stale {
                detail: "unknown hand case".into(),
            };
        }
    };
    if ctrl.target != "frob-conformance::control_runner::admission::hand::evaluate"
        || ctrl.seed != "INV-SUITE-03"
        || ctrl.gate != [owner]
    {
        return ControlEval::Stale {
            detail: "wrong target, seed or gate for hand case".into(),
        };
    }
    if let Err(detail) = clean {
        return ControlEval::BaselineFailed { detail };
    }
    match challenge(&ctrl.id, text) {
        Ok(Some(observed)) => ControlEval::Failed { observed },
        Ok(None) => ControlEval::DidNotFail {
            detail: format!("{} did not expose its plant", ctrl.id),
        },
        Err(detail) => ControlEval::Stale { detail },
    }
}

pub(super) fn extend(entries: &mut Vec<Entry>) {
    let planar = Entry {
        id: "airlock:planar-drive@host",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &[DRIVE],
        controls: &["NC-2799", "NC-2800"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |_| {
            open(
                chords(),
                "BD-033 must compare the four families with pinned fs-mbd",
            )
        },
    };
    entries.extend([
        planar,
        Entry {
            id: "airlock:planar-drive@referee",
            site: Site::Referee,
            run: |_| Outcome::Obligation {
                reason: "BD-033 must rerun fs-mbd on the referee and record the displacement"
                    .into(),
            },
            ..planar
        },
        Entry {
            id: "airlock:ppo@host",
            gates: &[PPO],
            controls: &["NC-2801", "NC-2802", "NC-2803"],
            run: |_| {
                open(
                    ppo(),
                    "BD-034 needs the out-of-tree capture at the pin and the held-out oracle check",
                )
            },
            ..planar
        },
        Entry {
            id: "airlock:stride@host",
            gates: &[STRIDE],
            controls: &["NC-2804"],
            run: |_| {
                open(
                    layout().map(|_| ()).map_err(|e| e.to_string()),
                    "BD-036 needs the interchange adapter and the full layout matrix",
                )
            },
            ..planar
        },
    ]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::control_runner::{
        ControlRunnerConfig, ControlStatus, Controls, run_controls_for_gate_default,
    };
    use crate::tiers::{RunOptions, builtins, select_entries};
    use std::path::Path;

    #[test]
    fn hand_controls_select_the_airlock_gates_and_catch_the_exact_defects() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("controls");
        let table = builtins::g1_table()
            .and_then(super::super::extend)
            .expect("G1 admissions");
        let mut cfg = ControlRunnerConfig::new(root, Milestone::M0);
        cfg.evidence_dir = None;
        for (gate, expected) in [
            (DRIVE, &["NC-2799", "NC-2800"][..]),
            (PPO, &["NC-2801", "NC-2802", "NC-2803"][..]),
            (STRIDE, &["NC-2804"][..]),
        ] {
            let opts = RunOptions {
                filter: Some(gate.to_owned()),
                milestone: Milestone::M0,
                ..RunOptions::from_env()
            };
            let selected = select_entries(&table, &opts).expect("airlock gate filter");
            let verdict = run_controls_for_gate_default(gate, false, &controls, &cfg);
            for id in expected {
                let line = verdict
                    .lines
                    .iter()
                    .find(|l| l.id == *id)
                    .expect("registered control");
                assert!(
                    selected
                        .entries
                        .iter()
                        .any(|e| e.site == Site::Host && e.controls.contains(id)),
                    "{id}"
                );
                assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
                assert_eq!(line.observed, line.expected);
            }
            if gate == DRIVE {
                assert!(selected.entries.iter().any(|e| e.site == Site::Referee));
            }
        }
    }

    #[test]
    fn a_missing_or_fixed_airlock_plant_cannot_be_caught() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let (controls, _) = Controls::load(&root).expect("controls");
        let text = std::fs::read_to_string(root.join(FIXTURE)).expect("plants");
        for (id, from, to) in [
            (
                "NC-2799",
                "speed_gap_femtometres_per_s = 600",
                "speed_gap_femtometres_per_s = 0",
            ),
            ("NC-2800", "omit_sinc = true", "omit_sinc = false"),
            (
                "NC-2801",
                "reverse_negative_clip = true",
                "reverse_negative_clip = false",
            ),
            (
                "NC-2802",
                "read_stored_critic = true",
                "read_stored_critic = false",
            ),
            ("NC-2803", "carry_history = true", "carry_history = false"),
            (
                "NC-2804",
                "element_strides = [8, 4]",
                "element_strides = [2, 1]",
            ),
        ] {
            let ctrl = controls.get(id).expect("control");
            assert!(text.contains(from));
            assert!(
                matches!(
                    evaluate(ctrl, &text.replace(from, to)),
                    ControlEval::DidNotFail { .. }
                ),
                "{id}"
            );
            assert!(
                matches!(evaluate(ctrl, "# synthetic"), ControlEval::Stale { .. }),
                "{id}"
            );
            let mut wrong = ctrl.clone();
            wrong.gate = vec!["INT-FSIM-01".into()];
            assert!(
                matches!(evaluate(&wrong, &text), ControlEval::Stale { .. }),
                "{id}"
            );
        }
    }
}
