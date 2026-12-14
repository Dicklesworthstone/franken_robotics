#![deny(unsafe_code)]

//! CLI entry point for `PILOT-FOUNDRY-04` (`N31b-11`, `KILL-LIFECYCLE`).
//!
//! Usage:
//!   foundry_lifecycle_pilot [--protocol <path>] [--out-json <path>]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use foundry_lifecycle_pilot::{PROTOCOL_PATH, report_to_canonical_json, run_registered_pilot};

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
                    eprintln!("foundry_lifecycle_pilot: --protocol requires a path");
                    return ExitCode::from(3);
                }
                protocol = PathBuf::from(&args[i]);
            }
            "--out-json" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("foundry_lifecycle_pilot: --out-json requires a path");
                    return ExitCode::from(3);
                }
                out_json = Some(PathBuf::from(&args[i]));
            }
            other => {
                eprintln!("foundry_lifecycle_pilot: unknown argument `{other}`");
                return ExitCode::from(3);
            }
        }
        i += 1;
    }

    let report = match run_registered_pilot(&protocol) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("foundry_lifecycle_pilot: {e}");
            return ExitCode::from(3);
        }
    };

    eprintln!(
        "summary steps_ref={} steps_comp={} compression={:.2}x z_error_max={:.6} controls_ok={} verdict={}",
        report.steps_reference,
        report.steps_compressed,
        report.compression,
        report.z_error_max,
        report.all_controls_ok,
        report.verdict
    );

    if !report.all_controls_ok {
        eprintln!(
            "foundry_lifecycle_pilot: control failure (ka={}, avg_input={}, collapse={:?}/z*={:.4}, potency={:.1}x/{:.4}, window={})",
            report.known_answers_ok,
            report.ctrl_avg_input_caught,
            report.ctrl_collapse_returned_at_z,
            report.ctrl_collapse_z_star,
            report.ctrl_potency_compression,
            report.ctrl_potency_error_max,
            report.ctrl_window.bias_matches_ka750
        );
        return ExitCode::from(2);
    }

    let json = report_to_canonical_json(&report);
    if let Some(path) = out_json {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = fs::create_dir_all(parent)
        {
            eprintln!("foundry_lifecycle_pilot: failed creating output dir: {e}");
            return ExitCode::from(3);
        }
        if let Err(e) = fs::write(&path, json.as_bytes()) {
            eprintln!(
                "foundry_lifecycle_pilot: failed writing {}: {e}",
                path.display()
            );
            return ExitCode::from(3);
        }
    }
    print!("{json}");
    ExitCode::SUCCESS
}
