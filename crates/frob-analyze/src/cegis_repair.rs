//! Bounded Counterexample-Guided Inductive Synthesis (CEGIS) typed-edit repair generator
//! (`§6.3`, `RCB-07D`).
//!
//! Capped strictly at `<= 16` iterations; returns verified `.fbot` lens edits or explicit
//! [`CegisOutcome::AnalyticalFallback`] if no feasible edit exists within budget.

use frob_design::{FbotDocument, FieldValue, SiUnit, put_field};
use frob_dyn::evaluate_threshold_cart_climb;

/// Hard CEGIS iteration ceiling per `RCB-07D`.
pub const CEGIS_MAX_ITERS: usize = 16;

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

/// Synthesize a minimal verified typed `.fbot` lens edit (wheel radius or axle torque) that makes
/// the Threshold Cart climb the target lip under `(normal_load_n, mu)` within `<= 16` iterations.
#[must_use]
pub fn synthesize_cart_repair(
    doc: &FbotDocument,
    lip_height_m: f64,
    normal_load_n: f64,
    mu: f64,
    max_torque_budget_nm: f64,
) -> CegisOutcome {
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
    if base.climbs {
        return CegisOutcome::AlreadyFeasible;
    }

    // Bounded CEGIS search (<= 16 iterations):
    // If grip fails (wheel too small), increase radius; if torque fails (wheel too large or torque too low),
    // try reducing radius down to grip limit OR raising axle_torque within max_torque_budget_nm.
    let mut iters = 0usize;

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
                            eval.tread_push_n, eval.required_push_n, eval.push_over_load_ratio, mu
                        ),
                    },
                    repaired_doc,
                };
            }
        }
    }

    // Strategy B: sweep axle torque upward within a valid finite budget (remaining <= 8 iterations)
    if max_torque_budget_nm.is_finite() && max_torque_budget_nm > cur_tau {
        let steps = CEGIS_MAX_ITERS.saturating_sub(iters).max(1);
        for s in 1..=steps {
            if iters >= CEGIS_MAX_ITERS {
                break;
            }
            iters += 1;
            let frac = (s as f64) / (steps as f64);
            let raw_tau = cur_tau + frac * (max_torque_budget_nm - cur_tau);
            let rounded_up = (raw_tau * 100.0).ceil() / 100.0;
            let cand_tau = if rounded_up.is_finite() && rounded_up <= max_torque_budget_nm {
                rounded_up
            } else {
                max_torque_budget_nm
            };
            let eval =
                evaluate_threshold_cart_climb(cur_r, lip_height_m, cand_tau, normal_load_n, mu);
            if eval.climbs {
                let fv = FieldValue::new(cand_tau, SiUnit::NewtonMeter);
                let cli_tau = if ((cand_tau * 100.0).round() - cand_tau * 100.0).abs() <= 1e-9 {
                    format!("{cand_tau:.2}")
                } else {
                    format!("{cand_tau}")
                };
                if let Ok(repaired_doc) = put_field(doc, "axle_torque", fv) {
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
            }
        }
    }

    CegisOutcome::AnalyticalFallback {
        reason: format!(
            "no single-field radius/torque repair satisfies lip={:.1}mm load={:.1}N mu={:.2} within budget={:.2}N*m",
            lip_height_m * 1e3,
            normal_load_n,
            mu,
            max_torque_budget_nm
        ),
        iterations_used: iters,
    }
}
