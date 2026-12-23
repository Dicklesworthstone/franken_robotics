//! Bounded Counterexample-Guided Inductive Synthesis (CEGIS) typed-edit repair generator
//! (`§6.3`, `RCB-07D`).
//!
//! Capped strictly at `<= 16` iterations; returns verified `.fbot` lens edits or explicit
//! [`CegisOutcome::AnalyticalFallback`] if no feasible edit exists within budget.

use frob_actuate::envelope::MotorEnvelope;
use frob_core::qty::{AngularVelocity, Ratio};
use frob_design::{FbotDocument, FieldValue, SiUnit, put_field};
use frob_dyn::evaluate_threshold_cart_climb;

/// Hard CEGIS iteration ceiling per `RCB-07D`.
pub const CEGIS_MAX_ITERS: usize = 16;

/// Operating shaft angular velocity used by Stage 4 actuator envelope checks.
pub(crate) const DESIGN_CHECK_OMEGA_RAD_S: f64 = 4.0;
/// Thermal derate multiplier used by Stage 4 actuator envelope checks.
pub(crate) const DESIGN_CHECK_THERMAL_DERATE: f64 = 1.0;

/// One verified typed-edit repair candidate emitted into `next_actions[]`.
#[derive(Debug, Clone, PartialEq)]
pub struct CegisRepairProposal {
    pub field: String,
    pub new_value: FieldValue,
    pub command_argv: Vec<String>,
    pub iterations_used: usize,
    pub rationale: String,
}

/// Result of bounded CEGIS repair synthesis.
#[derive(Debug, Clone, PartialEq)]
pub enum CegisOutcome {
    AlreadyFeasible,
    VerifiedRepair {
        proposal: CegisRepairProposal,
        repaired_doc: FbotDocument,
    },
    AnalyticalFallback {
        reason: String,
        iterations_used: usize,
    },
}

fn format_cli_torque(cand_tau: f64) -> String {
    if ((cand_tau * 100.0).round() - cand_tau * 100.0).abs() <= 1e-9 {
        format!("{cand_tau:.2}")
    } else {
        format!("{cand_tau}")
    }
}

/// Synthesize a minimal verified typed `.fbot` lens edit within `<= 16` iterations while enforcing
/// both the optional [`MotorEnvelope`] current/voltage torque ceiling and a caller-supplied
/// full-design verifier `verify_doc` (`Ok(())` iff every design-check stage passes on the repaired
/// document).
///
/// When `initial_all_stages_pass` is `Some(true)`, returns [`CegisOutcome::AlreadyFeasible`]
/// immediately. When `Some(false)`, candidates are searched even if climb geometry already passed
/// (for example when Stage 4 fails the motor current limit), and no candidate is returned as
/// [`CegisOutcome::VerifiedRepair`] unless `verify_doc` succeeds on the edited document.
#[must_use]
#[allow(clippy::too_many_arguments)]
pub fn synthesize_cart_repair_verified<F>(
    doc: &FbotDocument,
    motor: Option<&MotorEnvelope>,
    lip_height_m: f64,
    normal_load_n: f64,
    mu: f64,
    max_torque_budget_nm: f64,
    initial_all_stages_pass: Option<bool>,
    mut verify_doc: F,
) -> CegisOutcome
where
    F: FnMut(&FbotDocument) -> Result<(), String>,
{
    if initial_all_stages_pass == Some(true) {
        return CegisOutcome::AlreadyFeasible;
    }

    let Some(r_len) = doc.length_param("wheel_radius") else {
        return CegisOutcome::AnalyticalFallback {
            reason: "missing `wheel_radius` field in .fbot".to_owned(),
            iterations_used: 0,
        };
    };
    let Some(tau_q) = doc.torque_param("axle_torque") else {
        return CegisOutcome::AnalyticalFallback {
            reason: "missing `axle_torque` field in .fbot".to_owned(),
            iterations_used: 0,
        };
    };

    let cur_r = r_len.value();
    let cur_tau = tau_q.value();
    if !(cur_r.is_finite()
        && cur_r > 0.0
        && cur_tau.is_finite()
        && lip_height_m.is_finite()
        && lip_height_m >= 0.0
        && normal_load_n.is_finite()
        && normal_load_n >= 0.0
        && mu.is_finite()
        && mu >= 0.0)
    {
        return CegisOutcome::AnalyticalFallback {
            reason: "non-finite or physically invalid climb parameters".to_owned(),
            iterations_used: 0,
        };
    }

    let base = evaluate_threshold_cart_climb(cur_r, lip_height_m, cur_tau, normal_load_n, mu);
    if initial_all_stages_pass.is_none() && base.climbs {
        return CegisOutcome::AlreadyFeasible;
    }

    let motor_axle_cap_nm = motor.map(|m| {
        2.0 * m
            .max_torque_at_speed(
                AngularVelocity::new(DESIGN_CHECK_OMEGA_RAD_S),
                Ratio::new(DESIGN_CHECK_THERMAL_DERATE),
            )
            .value()
    });

    // Bounded CEGIS search (<= 16 iterations):
    // Strategy A sweeps wheel radius; Strategy B adjusts axle_torque within both
    // `max_torque_budget_nm` and the motor's electrical envelope. Every candidate that climbs
    // MUST also pass `verify_doc` (all design-check stages) before being called verified.
    let mut iters = 0usize;
    let mut last_rejection: Option<String> = None;

    // Strategy A: sweep wheel radius in 5 mm steps (8 candidates)
    let radius_candidates_mm: [f64; 8] = [55.0, 60.0, 65.0, 70.0, 75.0, 80.0, 85.0, 90.0];
    for &r_mm in &radius_candidates_mm {
        if iters >= CEGIS_MAX_ITERS {
            break;
        }
        iters += 1;
        let cand_r = r_mm * 1e-3;
        let eval = evaluate_threshold_cart_climb(cand_r, lip_height_m, cur_tau, normal_load_n, mu);
        if eval.climbs {
            let fv = FieldValue::new(r_mm, SiUnit::Millimeter);
            if let Ok(repaired_doc) = put_field(doc, "wheel_radius", fv) {
                match verify_doc(&repaired_doc) {
                    Ok(()) => {
                        return CegisOutcome::VerifiedRepair {
                            proposal: CegisRepairProposal {
                                field: "wheel_radius".to_owned(),
                                new_value: fv,
                                command_argv: vec![
                                    "frob".to_owned(),
                                    "design".to_owned(),
                                    "edit".to_owned(),
                                    "--set".to_owned(),
                                    format!("wheel_radius={r_mm}mm"),
                                ],
                                iterations_used: iters,
                                rationale: format!(
                                    "adjusting wheel_radius to {r_mm:.1} mm satisfies both torque ({:.1} N >= {:.1} N) and grip ({:.3} <= {:.3})",
                                    eval.tread_push_n,
                                    eval.required_push_n,
                                    eval.push_over_load_ratio,
                                    mu
                                ),
                            },
                            repaired_doc,
                        };
                    }
                    Err(err) => {
                        last_rejection = Some(format!(
                            "wheel_radius={r_mm}mm climbed but failed re-check: {err}"
                        ));
                    }
                }
            }
        }
    }

    // Strategy B: adjust axle torque within finite budget and motor envelope (remaining <= 8 iters)
    if max_torque_budget_nm.is_finite() && max_torque_budget_nm > 0.0 {
        let effective_max_tau = match motor_axle_cap_nm {
            Some(cap) if cap.is_finite() && cap > 0.0 => max_torque_budget_nm.min(cap),
            Some(_) => 0.0,
            None => max_torque_budget_nm,
        };

        if effective_max_tau > cur_tau {
            let steps = CEGIS_MAX_ITERS.saturating_sub(iters).max(1);
            for s in 1..=steps {
                if iters >= CEGIS_MAX_ITERS {
                    break;
                }
                iters += 1;
                let frac = (s as f64) / (steps as f64);
                let raw_tau = cur_tau + frac * (effective_max_tau - cur_tau);
                let rounded_up = (raw_tau * 100.0).ceil() / 100.0;
                let cand_tau = if rounded_up.is_finite() && rounded_up <= effective_max_tau {
                    rounded_up
                } else {
                    effective_max_tau
                };
                let eval =
                    evaluate_threshold_cart_climb(cur_r, lip_height_m, cand_tau, normal_load_n, mu);
                if eval.climbs {
                    let fv = FieldValue::new(cand_tau, SiUnit::NewtonMeter);
                    let cli_tau = format_cli_torque(cand_tau);
                    if let Ok(repaired_doc) = put_field(doc, "axle_torque", fv) {
                        match verify_doc(&repaired_doc) {
                            Ok(()) => {
                                return CegisOutcome::VerifiedRepair {
                                    proposal: CegisRepairProposal {
                                        field: "axle_torque".to_owned(),
                                        new_value: fv,
                                        command_argv: vec![
                                            "frob".to_owned(),
                                            "design".to_owned(),
                                            "edit".to_owned(),
                                            "--set".to_owned(),
                                            format!("axle_torque={cli_tau}N*m"),
                                        ],
                                        iterations_used: iters,
                                        rationale: format!(
                                            "increasing axle_torque to {cli_tau} N*m clears stall ({:.1} N >= {:.1} N)",
                                            eval.tread_push_n, eval.required_push_n
                                        ),
                                    },
                                    repaired_doc,
                                };
                            }
                            Err(err) => {
                                last_rejection = Some(format!(
                                    "axle_torque={cli_tau}N*m climbed but failed re-check: {err}"
                                ));
                            }
                        }
                    }
                }
            }
        } else if effective_max_tau > 0.0 && cur_tau > effective_max_tau && iters < CEGIS_MAX_ITERS
        {
            // Current axle_torque exceeds the motor/budget envelope (e.g., Stage 4 failed); test
            // reducing axle_torque to the maximum feasible envelope torque.
            iters += 1;
            let rounded_down = (effective_max_tau * 100.0).floor() / 100.0;
            let cand_tau = if rounded_down.is_finite() && rounded_down > 0.0 {
                rounded_down
            } else {
                effective_max_tau
            };
            let eval =
                evaluate_threshold_cart_climb(cur_r, lip_height_m, cand_tau, normal_load_n, mu);
            if eval.climbs {
                let fv = FieldValue::new(cand_tau, SiUnit::NewtonMeter);
                let cli_tau = format_cli_torque(cand_tau);
                if let Ok(repaired_doc) = put_field(doc, "axle_torque", fv) {
                    match verify_doc(&repaired_doc) {
                        Ok(()) => {
                            return CegisOutcome::VerifiedRepair {
                                proposal: CegisRepairProposal {
                                    field: "axle_torque".to_owned(),
                                    new_value: fv,
                                    command_argv: vec![
                                        "frob".to_owned(),
                                        "design".to_owned(),
                                        "edit".to_owned(),
                                        "--set".to_owned(),
                                        format!("axle_torque={cli_tau}N*m"),
                                    ],
                                    iterations_used: iters,
                                    rationale: format!(
                                        "reducing axle_torque to {cli_tau} N*m satisfies actuator envelope while maintaining climb ({:.1} N >= {:.1} N)",
                                        eval.tread_push_n, eval.required_push_n
                                    ),
                                },
                                repaired_doc,
                            };
                        }
                        Err(err) => {
                            last_rejection = Some(format!(
                                "axle_torque={cli_tau}N*m climbed but failed re-check: {err}"
                            ));
                        }
                    }
                }
            }
        }
    }

    let mut reason = match motor_axle_cap_nm {
        Some(cap) => format!(
            "no single-field radius/torque repair satisfies all design-check stages for lip={:.1}mm load={:.1}N mu={:.2} within budget={:.2}N*m and motor_axle_cap={:.2}N*m",
            lip_height_m * 1e3,
            normal_load_n,
            mu,
            max_torque_budget_nm,
            cap
        ),
        None => format!(
            "no single-field radius/torque repair satisfies lip={:.1}mm load={:.1}N mu={:.2} within budget={:.2}N*m",
            lip_height_m * 1e3,
            normal_load_n,
            mu,
            max_torque_budget_nm
        ),
    };
    if let Some(rej) = last_rejection {
        reason.push_str("; ");
        reason.push_str(&rej);
    }

    CegisOutcome::AnalyticalFallback {
        reason,
        iterations_used: iters,
    }
}
