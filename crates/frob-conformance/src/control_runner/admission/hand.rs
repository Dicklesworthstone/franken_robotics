//! Independent probes for the airlock hand cases. Compiled only for the
//! tests and the gauntlet. They cannot attest to a sibling's behavior; the referee row of the planar
//! drive reads `frob-fsim`'s own admission test.
use super::{Budget, Control, ControlEval, Entry, Milestone, Site, Tier, open, planar};
use crate::oracles::planar_chord::{HALF_TURN, NEAR_STRAIGHT, Run, TOLERANCE_M, distance};
use crate::oracles::planar_chord_planted::{no_sinc_drive, threshold_branch_drive};
use frob_core::qty::{Angle, Time, Velocity};
use frob_core::registry::toml::{self, Value};
use frob_weights::{
    WeightsError,
    stride::{ByteStrides, NegativeStridePolicy},
};

pub(in crate::control_runner) const FIXTURE: &str =
    "crates/frob-conformance/fixtures/gauntlet/airlock.toml";
const DRIVE: &str = "INT-FSIM-05";
const PPO: &str = "INT-FSIM-06";
const STRIDE: &str = "INT-FNP-02";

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
            let run = Run {
                heading: Angle::new(heading),
                right: Velocity::new(1. + gap),
                ..NEAR_STRAIGHT
            };
            (threshold_branch_drive(&run) == [0., 0.])
                .then(|| format!("airlock threshold branch loses 1 m at heading {heading}"))
        }
        "NC-2800" => {
            let correct = HALF_TURN.one_shot().position();
            let got = if flag("omit_sinc")? {
                no_sinc_drive(&Run {
                    dt: Time::new(1.),
                    steps: 1,
                    ..HALF_TURN
                })
            } else {
                correct
            };
            (distance(got, correct) > TOLERANCE_M)
                .then(|| format!("airlock half-turn y={} versus {:.8}", got[1], correct[1]))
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
        "NC-2799" | "NC-2800" => (DRIVE, planar::chords().map(drop)),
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
        run: |_| planar::formula(),
    };
    entries.extend([
        planar,
        Entry {
            id: "airlock:planar-drive@referee",
            site: Site::Referee,
            run: |_| planar::sibling(),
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
        ControlRunnerConfig, ControlStatus, Controls, evaluate_control_default,
        run_controls_for_gate,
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
            // The mutation of the drive needs a build of its own and is not one of these rows.
            let verdict = run_controls_for_gate(gate, false, &controls, &cfg, |ctrl, cfg| {
                if expected.contains(&ctrl.id.as_str()) {
                    evaluate_control_default(ctrl, gate, cfg)
                } else {
                    ControlEval::DidNotFail {
                        detail: "not run here".into(),
                    }
                }
            });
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
