#![deny(unsafe_code)]

//! CLI entry point for `PILOT-FOUNDRY-01` (`N31b-08`).
//!
//! Usage:
//!   foundry_tolerance_pilot [--protocol <path>] [--out-json <path>] [--seed <u64|0x...>]
//!                           [--forbid-seed <u64|0x...>]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use foundry_tolerance_pilot::{
    HELD_OUT_SEED, PROTOCOL_PATH, report_to_canonical_json, run_registered_pilot,
};

fn parse_u64(raw: &str) -> Result<u64, String> {
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|e| format!("invalid hex seed `{raw}`: {e}"))
    } else {
        raw.parse::<u64>()
            .map_err(|e| format!("invalid integer seed `{raw}`: {e}"))
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut protocol = PathBuf::from(PROTOCOL_PATH);
    let mut out_json: Option<PathBuf> = None;
    let mut seed = HELD_OUT_SEED;
    let mut forbidden_seeds: Vec<u64> = Vec::new();

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--protocol" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("foundry_tolerance_pilot: --protocol requires a path");
                    return ExitCode::from(3);
                }
                protocol = PathBuf::from(&args[i]);
            }
            "--out-json" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("foundry_tolerance_pilot: --out-json requires a path");
                    return ExitCode::from(3);
                }
                out_json = Some(PathBuf::from(&args[i]));
            }
            "--seed" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("foundry_tolerance_pilot: --seed requires a value");
                    return ExitCode::from(3);
                }
                match parse_u64(&args[i]) {
                    Ok(v) => seed = v,
                    Err(e) => {
                        eprintln!("foundry_tolerance_pilot: {e}");
                        return ExitCode::from(3);
                    }
                }
            }
            "--forbid-seed" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("foundry_tolerance_pilot: --forbid-seed requires a value");
                    return ExitCode::from(3);
                }
                match parse_u64(&args[i]) {
                    Ok(v) => forbidden_seeds.push(v),
                    Err(e) => {
                        eprintln!("foundry_tolerance_pilot: {e}");
                        return ExitCode::from(3);
                    }
                }
            }
            other => {
                eprintln!("foundry_tolerance_pilot: unknown argument `{other}`");
                return ExitCode::from(3);
            }
        }
        i += 1;
    }

    let report = match run_registered_pilot(&protocol, seed, &forbidden_seeds) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("foundry_tolerance_pilot: {e}");
            return ExitCode::from(3);
        }
    };

    if !report.worked_ok {
        eprintln!(
            "foundry_tolerance_pilot: known-answer worked case failed (t1={:.6} um, t2={:.6} um, ratio={:.6})",
            report.worked_t1_um, report.worked_t2_um, report.worked_cost_ratio
        );
        return ExitCode::from(2);
    }
    if !report.potency_failed_coverage {
        eprintln!(
            "foundry_tolerance_pilot: near-singular potency control did not fail coverage (coverage={:.6} vs threshold={:.6})",
            report.potency_coverage, report.coverage_threshold
        );
        return ExitCode::from(2);
    }
    if !report.null_met_coverage {
        eprintln!(
            "foundry_tolerance_pilot: equal-tolerance null control did not meet coverage (coverage={:.6} vs threshold={:.6})",
            report.coverage_equal.coverage, report.coverage_threshold
        );
        return ExitCode::from(2);
    }
    if !report.zero_sensitivity_refused {
        eprintln!("foundry_tolerance_pilot: zero-sensitivity control was not refused");
        return ExitCode::from(2);
    }
    if !report.seed_reuse_refused {
        eprintln!("foundry_tolerance_pilot: seed-reuse control was not refused");
        return ExitCode::from(2);
    }

    let json = report_to_canonical_json(&report);
    if let Some(path) = out_json {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = fs::create_dir_all(parent)
        {
            eprintln!("foundry_tolerance_pilot: failed creating output dir: {e}");
            return ExitCode::from(3);
        }
        if let Err(e) = fs::write(&path, json.as_bytes()) {
            eprintln!(
                "foundry_tolerance_pilot: failed writing {}: {e}",
                path.display()
            );
            return ExitCode::from(3);
        }
    }
    print!("{json}");
    ExitCode::SUCCESS
}
