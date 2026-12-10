//! Robotics BADAS closed-loop ablation & counterfactual SE(2) data-engine CLI.
//!
//! Usage:
//!   cargo run -p frob-worldmodel --example robotics_data_engine -- [--out-dir <path>]
//!
//! Executes:
//! 1. Three-arm blind closed-loop evaluation ablations (`oracle_fused`, `blind_no_wm`,
//!    `blind_with_badas`) on `speedrack_aisle` and `crossing_chef`.
//! 2. Matched clean-vs-hazard counterfactual twin rollouts across multiple robot archetypes
//!    (`AckermannTug`, `MecanumCourier`, `QuadrupedScout`, `HumanoidBiped`) and camera mount
//!    extrinsics, exporting D0 canonical JSONL + NumPy `(20, 7)` `past_pose` and `(64, 7)`
//!    omnidirectional SE(2) trajectory target tensors when `--out-dir` is given.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use frob_worldmodel::{
    CameraRigExtrinsics, KitchenEvalScenario, RobotArchetype, forward_cone_badas_surrogate,
    generate_scenario_counterfactual_pair, run_closed_loop_ablation,
};

fn sanitize_filename(raw: &str) -> String {
    let mut cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.is_empty() {
        cleaned.push_str("window");
    }
    cleaned
}

fn main() -> ExitCode {
    let mut out = io::BufWriter::new(io::stdout().lock());
    let mut err = io::BufWriter::new(io::stderr().lock());
    let mut args = env::args().skip(1);
    let mut out_dir: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        if arg == "--out-dir" {
            let Some(path) = args.next() else {
                let _ = writeln!(err, "--out-dir requires a directory path");
                return ExitCode::FAILURE;
            };
            out_dir = Some(PathBuf::from(path));
        } else {
            let _ = writeln!(
                err,
                "unknown argument `{arg}`; usage: robotics_data_engine [--out-dir <path>]"
            );
            return ExitCode::FAILURE;
        }
    }

    let scenarios = [
        (
            "speedrack",
            KitchenEvalScenario::speedrack_aisle(),
            RobotArchetype::AckermannTug,
        ),
        (
            "crossing_chef",
            KitchenEvalScenario::crossing_chef(),
            RobotArchetype::QuadrupedScout,
        ),
        (
            "combi_door",
            KitchenEvalScenario::combi_door_swing(),
            RobotArchetype::HumanoidBiped,
        ),
        (
            "prep_strafe",
            KitchenEvalScenario::prep_aisle_strafe(),
            RobotArchetype::MecanumCourier,
        ),
    ];

    let _ = writeln!(out, "=== BADAS Closed-Loop Blind Evaluation Ablations ===");
    for (tag, scenario, archetype) in &scenarios {
        match run_closed_loop_ablation(scenario, *archetype, 160, 0.05, |snap| {
            forward_cone_badas_surrogate(snap, 0.35)
        }) {
            Ok(rep) => {
                let _ = writeln!(
                    out,
                    "[{tag} | {}] blind_no_wm(shield={}, near_miss={}, min_clear={:.3}m) -> blind_with_badas(shield={}, near_miss={}, min_clear={:.3}m, speed_head_mae={:.3}m/s) | oracle(shield={}, min_clear={:.3}m)",
                    archetype.as_str(),
                    rep.blind_no_wm.shield_intervention_ticks,
                    rep.blind_no_wm.near_miss_ticks,
                    rep.blind_no_wm.min_clearance_m,
                    rep.blind_with_badas.shield_intervention_ticks,
                    rep.blind_with_badas.near_miss_ticks,
                    rep.blind_with_badas.min_clearance_m,
                    rep.blind_with_badas.speed_head_mae_mps,
                    rep.oracle_fused.shield_intervention_ticks,
                    rep.oracle_fused.min_clearance_m,
                );
            }
            Err(e) => {
                let _ = writeln!(err, "ablation `{tag}` failed: {e}");
                return ExitCode::FAILURE;
            }
        }
    }

    let _ = writeln!(
        out,
        "\n=== Counterfactual Clean-vs-Hazard SE(2) Robotics Dataset Generation ==="
    );
    let mut jsonl_lines = Vec::new();
    let mut total_windows = 0usize;
    let mut non_unicycle_windows = 0usize;

    if let Some(ref dir) = out_dir
        && let Err(e) = fs::create_dir_all(dir.join("tensors"))
    {
        let _ = writeln!(
            err,
            "failed creating output directory {}: {e}",
            dir.display()
        );
        return ExitCode::FAILURE;
    }

    for (idx, (tag, scenario, archetype)) in scenarios.iter().enumerate() {
        let robot_id = format!("{}-{:02}", archetype.as_str(), idx + 1);
        for rig in CameraRigExtrinsics::default_rigs_for_archetype(&robot_id, *archetype) {
            let pair =
                match generate_scenario_counterfactual_pair(scenario, rig, 14, false, |snap| {
                    forward_cone_badas_surrogate(snap, 0.25)
                }) {
                    Ok(p) => p,
                    Err(e) => {
                        let _ = writeln!(err, "counterfactual pair `{tag}` failed: {e}");
                        return ExitCode::FAILURE;
                    }
                };
            let _ = writeln!(
                out,
                "pair={} clearance_delta={:+.3}m near_miss_flipped={} hazard_se2(strafe={}, turn_in_place={}, unicycle_ok={}, max_uni_pos_err={:.3}m, max_uni_yaw_err={:.3}rad)",
                pair.pair_id,
                pair.clearance_delta_m,
                pair.near_miss_flipped,
                pair.hazard.maneuver_taxonomy.has_lateral_strafe,
                pair.hazard.maneuver_taxonomy.has_turn_in_place,
                pair.hazard.maneuver_taxonomy.unicycle_representable,
                pair.hazard.maneuver_taxonomy.max_unicycle_pos_error_m,
                pair.hazard.maneuver_taxonomy.max_unicycle_heading_error_rad,
            );
            for win in [&pair.clean, &pair.hazard] {
                total_windows += 1;
                if !win.maneuver_taxonomy.unicycle_representable {
                    non_unicycle_windows += 1;
                }
                match win.canonical_json() {
                    Ok(line) => jsonl_lines.push(line),
                    Err(e) => {
                        let _ = writeln!(err, "canonical json failed: {e}");
                        return ExitCode::FAILURE;
                    }
                }
                if let Some(ref dir) = out_dir {
                    let stem = sanitize_filename(&win.clip_id);
                    let past_path = dir.join("tensors").join(format!("{stem}.past_pose.npy"));
                    let se2_path = dir.join("tensors").join(format!("{stem}.future_se2.npy"));
                    if let Err(e) = win
                        .encode_past_pose_npy()
                        .and_then(|b| {
                            fs::write(&past_path, b).map_err(|io| {
                                frob_worldmodel::WorldModelError::Io {
                                    context: "write past_pose.npy".to_owned(),
                                    detail: io.to_string(),
                                }
                            })
                        })
                        .and_then(|()| win.encode_se2_target_npy())
                        .and_then(|b| {
                            fs::write(&se2_path, b).map_err(|io| {
                                frob_worldmodel::WorldModelError::Io {
                                    context: "write future_se2.npy".to_owned(),
                                    detail: io.to_string(),
                                }
                            })
                        })
                    {
                        let _ = writeln!(err, "tensor export failed for {}: {e}", win.clip_id);
                        return ExitCode::FAILURE;
                    }
                }
            }
        }
    }

    if let Some(ref dir) = out_dir {
        let manifest_path = dir.join("windows.jsonl");
        let payload = format!("{}\n", jsonl_lines.join("\n"));
        if let Err(e) = fs::write(&manifest_path, payload) {
            let _ = writeln!(err, "failed writing {}: {e}", manifest_path.display());
            return ExitCode::FAILURE;
        }
        let _ = writeln!(
            out,
            "\nWrote {total_windows} labeled windows ({non_unicycle_windows} non-unicycle SE(2)) and {} .npy tensors to {}",
            total_windows * 2,
            dir.display()
        );
    } else {
        let _ = writeln!(
            out,
            "\nGenerated {total_windows} labeled windows ({non_unicycle_windows} non-unicycle SE(2)); pass --out-dir <path> to persist windows.jsonl + .npy tensors."
        );
    }

    let _ = out.flush();
    ExitCode::SUCCESS
}
