#![deny(unsafe_code)]

//! CLI entry point for `PILOT-FOUNDRY-03` (`N31b-06`).
//!
//! Usage:
//!   foundry_structure_stage1_pilot [--protocol <path>] [--out-json <path>]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use foundry_structure_stage1_pilot::{
    PROTOCOL_PATH, report_to_canonical_json, run_registered_pilot,
};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut protocol = PathBuf::from(PROTOCOL_PATH);
    let mut out_json: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--protocol" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("foundry_structure_stage1_pilot: --protocol requires a path");
                    return ExitCode::from(3);
                }
                protocol = PathBuf::from(&args[i]);
            }
            "--out-json" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("foundry_structure_stage1_pilot: --out-json requires a path");
                    return ExitCode::from(3);
                }
                out_json = Some(PathBuf::from(&args[i]));
            }
            other => {
                eprintln!("foundry_structure_stage1_pilot: unknown argument `{other}`");
                return ExitCode::from(3);
            }
        }
        i += 1;
    }

    let report = match run_registered_pilot(&protocol) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("foundry_structure_stage1_pilot: {e}");
            return ExitCode::from(3);
        }
    };

    // Emit human-readable per-solve timing diagnostics on stderr (kept out of deterministic receipt).
    for a in &report.attempts {
        eprintln!(
            "attempt={} target_hz={:.2} meshed={} opt_mass={:.6} kg m_opt={:?} f_opt={:?} wall_s={:.3}",
            a.attempt,
            a.target_mode_hz,
            a.meshed,
            a.optimizer_mass_kg,
            a.m_opt_kg,
            a.f_opt_hz,
            a.wall_s
        );
    }
    eprintln!(
        "null_control meshed={} opt_mass={:.6} kg m_null={:?} wall_s={:.3}",
        report.null_control.meshed,
        report.null_control.optimizer_mass_kg,
        report.null_control.m_opt_kg,
        report.null_control.wall_s
    );
    eprintln!(
        "controls cantilever=({:.4}mm,{:.2}MPa,ok={}) overstress=(u={:.4},x={:.4}m,ok={}) two_bar=({:.2}deg,ok={}) potency=({:?},ok={}) null=({:?},ok={}) verdict={}",
        report.known_answers.cantilever_tip_mm,
        report.known_answers.cantilever_root_mpa,
        report.known_answers.cantilever_ok,
        report.known_answers.overstress_utilization,
        report.known_answers.overstress_peak_x_m,
        report.known_answers.overstress_ok,
        report.known_answers.two_bar_angle_deg,
        report.known_answers.two_bar_ok,
        report.potency_saving_vs_rod,
        report.potency_ok,
        report.null_saving_vs_tube,
        report.null_ok,
        report.verdict
    );

    if !report.known_answers.cantilever_ok {
        eprintln!(
            "foundry_structure_stage1_pilot: cantilever known answer failed (tip={:.4} mm, root={:.3} MPa)",
            report.known_answers.cantilever_tip_mm, report.known_answers.cantilever_root_mpa
        );
        return ExitCode::from(2);
    }
    if !report.known_answers.overstress_ok {
        eprintln!(
            "foundry_structure_stage1_pilot: planted overstress independence control failed (u={:.4}, root={:.3} MPa, x={:.4} m)",
            report.known_answers.overstress_utilization,
            report.known_answers.overstress_root_mpa,
            report.known_answers.overstress_peak_x_m
        );
        return ExitCode::from(2);
    }
    if !report.known_answers.two_bar_ok {
        eprintln!(
            "foundry_structure_stage1_pilot: two-bar known answer failed (angle={:.3} deg, expected 45 +/- 5 deg)",
            report.known_answers.two_bar_angle_deg
        );
        return ExitCode::from(2);
    }
    if !report.potency_ok {
        eprintln!(
            "foundry_structure_stage1_pilot: solid-rod potency control did not exceed 30% saving ({:?})",
            report.potency_saving_vs_rod
        );
        return ExitCode::from(2);
    }
    if !report.null_ok {
        eprintln!(
            "foundry_structure_stage1_pilot: relaxed-constraint null control did not improve saving ({:?} vs {:?})",
            report.null_saving_vs_tube, report.saving_vs_tube
        );
        return ExitCode::from(2);
    }

    let json = report_to_canonical_json(&report);
    if let Some(path) = out_json {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = fs::create_dir_all(parent)
        {
            eprintln!("foundry_structure_stage1_pilot: failed creating output dir: {e}");
            return ExitCode::from(3);
        }
        if let Err(e) = fs::write(&path, json.as_bytes()) {
            eprintln!(
                "foundry_structure_stage1_pilot: failed writing {}: {e}",
                path.display()
            );
            return ExitCode::from(3);
        }
    }
    print!("{json}");
    ExitCode::SUCCESS
}
