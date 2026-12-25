//! 8-stage `design check` pipeline (`<= 2.0s` p95) combining `.fbot`, `C-03` inertia,
//! symmetry detection, actuator sizing (`frob-actuate`), First-Law power balance,
//! Threshold Cart climb physics (`frob-dyn`), TDA reachability, and CEGIS repairs (`RCB-07D`).

use frob_actuate::balance::check_port_energy_balance;
use frob_actuate::envelope::MotorEnvelope;
use frob_core::qty::{AngularVelocity, Energy, Power, Ratio, Time, Torque};
use frob_design::{FbotDocument, parse_fbot, render_canonical_fbot};
use frob_dyn::evaluate_threshold_cart_climb;
use frob_model::threshold_cart_model;

use crate::cegis_repair::{
    CegisOutcome, DESIGN_CHECK_OMEGA_RAD_S, DESIGN_CHECK_THERMAL_DERATE,
    synthesize_cart_repair_verified,
};
use crate::tda_reach::compute_rips_h0_h1;

/// Status of an individual `design check` stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageStatus {
    Pass,
    Warn,
    Fail,
}

/// One of the 8 ordered `design check` stages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageResult {
    pub stage_index: u8,
    pub name: &'static str,
    pub status: StageStatus,
    pub detail: String,
}

/// Inputs to the 8-stage `design check` pipeline.
#[derive(Debug, Clone)]
pub struct DesignCheckInput {
    pub fbot_source: String,
    pub motor: MotorEnvelope,
    pub lip_height_m: f64,
    pub front_axle_load_n: f64,
    pub mu: f64,
    pub max_torque_budget_nm: f64,
    pub reachable_samples: Vec<[f64; 2]>,
    pub rips_radius: f64,
}

/// Complete 8-stage `design check` report with CEGIS `next_actions[]`.
#[derive(Debug, Clone, PartialEq)]
pub struct DesignCheckReport {
    pub stages: Vec<StageResult>,
    pub overall_pass: bool,
    pub cegis_outcome: CegisOutcome,
    pub next_actions: Vec<Vec<String>>,
}

/// Execute stages 1..=7 deterministically on `fbot_source`.
///
/// Returns `(None, [stage1_fail])` if stage 1 parsing fails, otherwise `(Some(doc), stages[0..7])`.
fn evaluate_stages_1_to_7(
    fbot_source: &str,
    input: &DesignCheckInput,
) -> (Option<FbotDocument>, Vec<StageResult>) {
    let mut stages = Vec::with_capacity(8);

    // Stage 1: .fbot parse & dimensional checking
    let doc = match parse_fbot(fbot_source) {
        Ok(d) => {
            stages.push(StageResult {
                stage_index: 1,
                name: "fbot_parse_and_units",
                status: StageStatus::Pass,
                detail: format!("parsed `{}` ({} params)", d.name, d.params.len()),
            });
            d
        }
        Err(err) => {
            stages.push(StageResult {
                stage_index: 1,
                name: "fbot_parse_and_units",
                status: StageStatus::Fail,
                detail: err.to_string(),
            });
            return (None, stages);
        }
    };

    // Stage 2: C-03 inertia cone & kinematic tree
    let wheel_r = doc.length_param("wheel_radius");
    let mass = doc.mass_param("chassis_mass");
    let model = match (wheel_r, mass) {
        (Some(r), Some(m)) => match threshold_cart_model(&doc.name, r, m) {
            Ok(mdl) => {
                stages.push(StageResult {
                    stage_index: 2,
                    name: "inertia_cone_c03",
                    status: StageStatus::Pass,
                    detail: format!(
                        "model {} passed C-03 ({} links)",
                        mdl.model_id.as_str(),
                        mdl.links.len()
                    ),
                });
                Some(mdl)
            }
            Err(e) => {
                stages.push(StageResult {
                    stage_index: 2,
                    name: "inertia_cone_c03",
                    status: StageStatus::Fail,
                    detail: e.to_string(),
                });
                None
            }
        },
        _ => {
            stages.push(StageResult {
                stage_index: 2,
                name: "inertia_cone_c03",
                status: StageStatus::Fail,
                detail: "missing `wheel_radius` or `chassis_mass`".to_owned(),
            });
            None
        }
    };

    // Stage 3: Compile-time symmetry group tag
    if let Some(ref mdl) = model {
        stages.push(StageResult {
            stage_index: 3,
            name: "symmetry_detection",
            status: StageStatus::Pass,
            detail: format!("detected symmetry group {}", mdl.symmetry.as_wire()),
        });
    } else {
        stages.push(StageResult {
            stage_index: 3,
            name: "symmetry_detection",
            status: StageStatus::Warn,
            detail: "skipped due to stage 2 failure".to_owned(),
        });
    }

    // Stage 4: Actuator torque-speed sizing (A-11)
    let axle_tau_opt = doc.torque_param("axle_torque");
    if let Some(axle_tau) = axle_tau_opt {
        let per_wheel_tau = Torque::new(0.5 * axle_tau.value());
        let env_check = input.motor.check_point(
            per_wheel_tau,
            AngularVelocity::new(DESIGN_CHECK_OMEGA_RAD_S),
            Ratio::new(DESIGN_CHECK_THERMAL_DERATE),
        );
        stages.push(StageResult {
            stage_index: 4,
            name: "actuator_envelope_a11",
            status: if env_check.feasible {
                StageStatus::Pass
            } else {
                StageStatus::Fail
            },
            detail: format!(
                "per-wheel {:.2} N*m -> I={:.2} A, V={:.2} V (feasible={})",
                per_wheel_tau.value(),
                env_check.required_current.value(),
                env_check.required_voltage.value(),
                env_check.feasible
            ),
        });

        // Stage 5: First-Law port power balance (wired directly to MotorEnvelope voltage * current)
        let p_in =
            Power::new(env_check.required_voltage.value() * env_check.required_current.value());
        let p_mech = env_check.mechanical_power;
        let p_loss = Power::new(
            env_check.required_current.value()
                * env_check.required_current.value()
                * input.motor.phase_resistance.value(),
        );
        let bal = check_port_energy_balance(p_in, p_mech, p_loss, Energy::new(0.0), Time::new(1.0));
        let motor_params_valid = input.motor.torque_constant.value().is_finite()
            && input.motor.torque_constant.value() > 0.0
            && input.motor.phase_resistance.value().is_finite()
            && input.motor.phase_resistance.value() > 0.0;
        let balanced = motor_params_valid
            && bal.passive_dissipation_valid
            && bal.residual.value().abs() <= 1e-9;
        stages.push(StageResult {
            stage_index: 5,
            name: "first_law_power_balance",
            status: if balanced {
                StageStatus::Pass
            } else {
                StageStatus::Fail
            },
            detail: format!("residual {:.2e} J", bal.residual.value()),
        });
    } else {
        stages.push(StageResult {
            stage_index: 4,
            name: "actuator_envelope_a11",
            status: StageStatus::Fail,
            detail: "missing `axle_torque`".to_owned(),
        });
        stages.push(StageResult {
            stage_index: 5,
            name: "first_law_power_balance",
            status: StageStatus::Warn,
            detail: "skipped due to missing `axle_torque`".to_owned(),
        });
    }

    // Stage 6: Lip-climb kinematic & grip feasibility
    if let (Some(r), Some(axle_tau)) = (wheel_r, axle_tau_opt) {
        let climb = evaluate_threshold_cart_climb(
            r.value(),
            input.lip_height_m,
            axle_tau.value(),
            input.front_axle_load_n,
            input.mu,
        );
        stages.push(StageResult {
            stage_index: 6,
            name: "climb_geometry_and_grip",
            status: if climb.climbs {
                StageStatus::Pass
            } else {
                StageStatus::Fail
            },
            detail: format!(
                "tread={:.1}N req={:.1}N ratio={:.3} mu={:.2} climbs={}",
                climb.tread_push_n,
                climb.required_push_n,
                climb.push_over_load_ratio,
                input.mu,
                climb.climbs
            ),
        });
    } else {
        stages.push(StageResult {
            stage_index: 6,
            name: "climb_geometry_and_grip",
            status: StageStatus::Fail,
            detail: "missing `wheel_radius` or `axle_torque`".to_owned(),
        });
    }

    // Stage 7: TDA H_0 / H_1 reachability topology
    let betti = compute_rips_h0_h1(&input.reachable_samples, input.rips_radius);
    stages.push(StageResult {
        stage_index: 7,
        name: "tda_reachability_h0_h1",
        status: if betti.beta_0 <= 1 {
            StageStatus::Pass
        } else {
            StageStatus::Warn
        },
        detail: format!(
            "V={} E={} T={} beta_0={} beta_1={}",
            betti.vertices, betti.edges, betti.triangles, betti.beta_0, betti.beta_1
        ),
    });

    (Some(doc), stages)
}

/// Execute all 8 deterministic `design check` stages in order.
#[must_use]
pub fn run_design_check_8_stage(input: &DesignCheckInput) -> DesignCheckReport {
    let (doc_opt, mut stages) = evaluate_stages_1_to_7(&input.fbot_source, input);
    let Some(doc) = doc_opt else {
        return DesignCheckReport {
            stages,
            overall_pass: false,
            cegis_outcome: CegisOutcome::AnalyticalFallback {
                reason: "stage 1 parse failed".to_owned(),
                iterations_used: 0,
            },
            next_actions: Vec::new(),
        };
    };

    // Stage 8: Bounded CEGIS typed-edit repair synthesis.
    // Every candidate repair is rendered back to canonical `.fbot` and re-checked through ALL
    // stages 1..=7 (including Stage 4 motor current/voltage limits) before being reported as
    // `CegisOutcome::VerifiedRepair`.
    let initial_all_stages_pass = stages.iter().all(|s| s.status != StageStatus::Fail);
    let cegis_outcome = synthesize_cart_repair_verified(
        &doc,
        Some(&input.motor),
        input.lip_height_m,
        input.front_axle_load_n,
        input.mu,
        input.max_torque_budget_nm,
        Some(initial_all_stages_pass),
        |repaired_doc| {
            let rendered = render_canonical_fbot(repaired_doc);
            let (parsed, rechecked) = evaluate_stages_1_to_7(&rendered, input);
            if parsed.is_none() {
                let detail = rechecked
                    .first()
                    .map_or("stage 1 parse failed", |s| s.detail.as_str());
                return Err(format!("stage 1 (fbot_parse_and_units): {detail}"));
            }
            let failed: Vec<String> = rechecked
                .iter()
                .filter(|s| s.status == StageStatus::Fail)
                .map(|s| format!("stage {} ({}): {}", s.stage_index, s.name, s.detail))
                .collect();
            if failed.is_empty() {
                Ok(())
            } else {
                Err(failed.join("; "))
            }
        },
    );
    let mut next_actions = Vec::new();
    match &cegis_outcome {
        CegisOutcome::AlreadyFeasible => {
            stages.push(StageResult {
                stage_index: 8,
                name: "cegis_repair_next_actions",
                status: StageStatus::Pass,
                detail: "design already feasible; no repair needed".to_owned(),
            });
        }
        CegisOutcome::VerifiedRepair { proposal, .. } => {
            next_actions.push(proposal.command_argv.clone());
            stages.push(StageResult {
                stage_index: 8,
                name: "cegis_repair_next_actions",
                status: StageStatus::Warn,
                detail: format!(
                    "CEGIS synthesized verified repair in {} iters: {}",
                    proposal.iterations_used, proposal.rationale
                ),
            });
        }
        CegisOutcome::AnalyticalFallback { reason, .. } => {
            stages.push(StageResult {
                stage_index: 8,
                name: "cegis_repair_next_actions",
                status: StageStatus::Fail,
                detail: format!("AnalyticalFallback: {reason}"),
            });
        }
    }

    let overall_pass = stages.iter().all(|s| s.status != StageStatus::Fail);
    DesignCheckReport {
        stages,
        overall_pass,
        cegis_outcome,
        next_actions,
    }
}
