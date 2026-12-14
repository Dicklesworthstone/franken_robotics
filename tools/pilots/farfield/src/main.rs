#![deny(unsafe_code)]

//! CLI entry point for `PILOT-FARFIELD-01` (`N19c-33`).
//!
//! Usage:
//!   farfield_pilot [--protocol <path>] [--cxh-c <path>] [--seed <hex|dec>]
//!                  [--forks <n>] [--plant <name>] [--out-json <path>]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use farfield_pilot::{
    DEFAULT_NUM_FORKS, DEFAULT_SEED, PROTOCOL_PATH, PlantMode, report_to_canonical_json,
    run_controls, run_registered_pilot,
};

fn parse_u64_seed(s: &str) -> Result<u64, String> {
    if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).map_err(|e| format!("invalid hex seed `{s}`: {e}"))
    } else {
        s.parse::<u64>()
            .map_err(|e| format!("invalid decimal seed `{s}`: {e}"))
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut protocol = PathBuf::from(PROTOCOL_PATH);
    let mut cxh_c = PathBuf::from("tools/pilots/farfield/fixtures/cxh-c.toml");
    let mut seed = DEFAULT_SEED;
    let mut num_forks = DEFAULT_NUM_FORKS;
    let mut plant = PlantMode::None;
    let mut out_json: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--protocol" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("farfield_pilot: --protocol requires a path");
                    return ExitCode::from(3);
                }
                protocol = PathBuf::from(&args[i]);
            }
            "--cxh-c" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("farfield_pilot: --cxh-c requires a path");
                    return ExitCode::from(3);
                }
                cxh_c = PathBuf::from(&args[i]);
            }
            "--seed" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("farfield_pilot: --seed requires a value");
                    return ExitCode::from(3);
                }
                match parse_u64_seed(&args[i]) {
                    Ok(v) => seed = v,
                    Err(e) => {
                        eprintln!("farfield_pilot: {e}");
                        return ExitCode::from(3);
                    }
                }
            }
            "--forks" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("farfield_pilot: --forks requires a count");
                    return ExitCode::from(3);
                }
                match args[i].parse::<usize>() {
                    Ok(v) if v > 0 => num_forks = v,
                    _ => {
                        eprintln!("farfield_pilot: invalid --forks `{}`", args[i]);
                        return ExitCode::from(3);
                    }
                }
            }
            "--plant" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("farfield_pilot: --plant requires a name");
                    return ExitCode::from(3);
                }
                match PlantMode::parse(&args[i]) {
                    Ok(p) => plant = p,
                    Err(e) => {
                        eprintln!("farfield_pilot: {e}");
                        return ExitCode::from(3);
                    }
                }
            }
            "--out-json" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("farfield_pilot: --out-json requires a path");
                    return ExitCode::from(3);
                }
                out_json = Some(PathBuf::from(&args[i]));
            }
            other => {
                eprintln!("farfield_pilot: unknown argument `{other}`");
                return ExitCode::from(3);
            }
        }
        i += 1;
    }

    // Planted negative-control mode: must fail non-zero when the planted bug triggers!
    if plant != PlantMode::None {
        let ctrl = match run_controls(&cxh_c) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("farfield_pilot: control error: {e}");
                return ExitCode::from(3);
            }
        };
        match plant {
            PlantMode::KeyWithoutEvents => {
                eprintln!(
                    "plant=key-without-events mismatches={} caught={}",
                    ctrl.key_without_events_mismatches, ctrl.key_without_events_caught
                );
                return if ctrl.key_without_events_caught {
                    ExitCode::from(1)
                } else {
                    ExitCode::SUCCESS
                };
            }
            PlantMode::RecomputeFlags => {
                eprintln!(
                    "plant=recompute-flags content_dirty={} planted_dirty={} caught={}",
                    ctrl.recompute_flags_content_dirty,
                    ctrl.recompute_flags_planted_dirty,
                    ctrl.recompute_flags_caught
                );
                return if ctrl.recompute_flags_caught {
                    ExitCode::from(1)
                } else {
                    ExitCode::SUCCESS
                };
            }
            PlantMode::KeyWithoutStencil => {
                eprintln!(
                    "plant=key-without-stencil mismatches={} caught={}",
                    ctrl.key_without_stencil_mismatches, ctrl.key_without_stencil_caught
                );
                return if ctrl.key_without_stencil_caught {
                    ExitCode::from(1)
                } else {
                    ExitCode::SUCCESS
                };
            }
            PlantMode::None => unreachable!(),
        }
    }

    let report = match run_registered_pilot(&protocol, &cxh_c, seed, num_forks) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("farfield_pilot: {e}");
            return ExitCode::from(3);
        }
    };

    eprintln!(
        "summary two_room_dry=(a={:.4},d={:.6},b={:.4},mis={},cone_v={}) two_room_wet=(a={:.4},d={:.6},b={:.4},mis={},cone_v={}) open_plan=(a={:.4},d={:.6},b={:.4},mis={},cone_v={}) peak_store_bytes={} controls_ok={} verdict={}",
        report.two_room_dry.pooled_a,
        report.two_room_dry.pooled_d,
        report.two_room_dry.pooled_b,
        report.two_room_dry.total_mismatches,
        report.two_room_dry.total_cone_violations,
        report.two_room_wet.pooled_a,
        report.two_room_wet.pooled_d,
        report.two_room_wet.pooled_b,
        report.two_room_wet.total_mismatches,
        report.two_room_wet.total_cone_violations,
        report.open_plan.pooled_a,
        report.open_plan.pooled_d,
        report.open_plan.pooled_b,
        report.open_plan.total_mismatches,
        report.open_plan.total_cone_violations,
        report.peak_store_bytes,
        report.controls.all_ok,
        report.verdict,
    );

    if !report.controls.all_ok {
        eprintln!("farfield_pilot: negative control or known-answer sanity check failed");
        return ExitCode::from(2);
    }

    let json = report_to_canonical_json(&report);
    if let Some(path) = out_json {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
            && let Err(e) = fs::create_dir_all(parent)
        {
            eprintln!("farfield_pilot: failed creating output dir: {e}");
            return ExitCode::from(3);
        }
        if let Err(e) = fs::write(&path, json.as_bytes()) {
            eprintln!("farfield_pilot: failed writing {}: {e}", path.display());
            return ExitCode::from(3);
        }
    }
    print!("{json}");
    ExitCode::SUCCESS
}
