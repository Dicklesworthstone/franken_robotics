#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Thin command-line wrapper over `frob_conformance::perf` (`N36p1-02`, BD-025).
//!
//! Subcommands:
//! - `coverage`: evaluate exact referee coverage share `share(c, ρ, T, h)` across one or
//!   more comma-separated `rho` and `rate` values, optionally checking `--claim <share>`
//!   against capacity (`coverage-claim-exceeds-capacity`) and `--cpu-rate <T_cpu>` for
//!   `batch-cpu` shadow share. Prints one canonical JSON object (`frob.perf.coverage/1`) and
//!   exits non-zero when any claim exceeds capacity or an input fails validation.
//! - `hypotheses`: validate `crates/frob-conformance/registry/hypotheses/perf.toml`
//!   (optionally comparing against `--base <path>` and `--measurements <json>`). Prints one
//!   canonical JSON object (`frob.perf.hypotheses.report/1`) and exits non-zero on any finding.
//!
//! Future beads extend this example with `where-time-goes` (`N36-15`) and `restate` (`N36-26`).

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use frob_conformance::perf::coverage::{
    CoverageEntry, CoverageRecord, CoverageReport, CpuShadowEntry, DeviceRate, check_claim,
    parse_exact_rational, parse_positive_rational, shadow_share_cpu, share,
};
use frob_conformance::perf::hypotheses::{
    PERF_HYPOTHESES_PATH, PerfHypothesisRegister, lint_against_base, lint_ledger_order,
    lint_register, parse_measurement_records_json,
};
use frob_core::perf::units::Decimation;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!("usage: perf <coverage|hypotheses> [OPTIONS]");
        return ExitCode::from(2);
    }
    match args[0].as_str() {
        "coverage" => run_coverage(&args[1..]),
        "hypotheses" => run_hypotheses(&args[1..]),
        "-h" | "--help" => {
            eprintln!(
                "usage:\n  \
                 perf coverage --cores <c> --rho <r1,r2> --rate <T1,T2> --h <h> --decimation <d> \
                 [--claim <share>] [--cpu-rate <T_cpu>] [--record <json>] [--json]\n  \
                 perf hypotheses [--file <perf.toml>] [--base <base.toml>] [--measurements <json>] [--json]"
            );
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("perf: unknown subcommand `{other}` (expected `coverage` or `hypotheses`)");
            ExitCode::from(2)
        }
    }
}

fn run_coverage(args: &[String]) -> ExitCode {
    let mut cores: Option<u64> = None;
    let mut rhos_raw: Option<String> = None;
    let mut rates_raw: Option<String> = None;
    let mut h_raw: Option<String> = None;
    let mut dec_raw: Option<String> = None;
    let mut claim_raw: Option<String> = None;
    let mut cpu_rate_raw: Option<String> = None;
    let mut record_path: Option<PathBuf> = None;
    let mut json_mode = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--cores" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --cores");
                    return ExitCode::from(2);
                };
                match val.parse::<u64>() {
                    Ok(c) => cores = Some(c),
                    Err(_) => {
                        eprintln!("perf coverage: invalid integer for --cores: `{val}`");
                        return ExitCode::from(2);
                    }
                }
            }
            "--rho" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --rho");
                    return ExitCode::from(2);
                };
                rhos_raw = Some(val.clone());
            }
            "--rate" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --rate");
                    return ExitCode::from(2);
                };
                rates_raw = Some(val.clone());
            }
            "--h" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --h");
                    return ExitCode::from(2);
                };
                h_raw = Some(val.clone());
            }
            "--decimation" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --decimation");
                    return ExitCode::from(2);
                };
                dec_raw = Some(val.clone());
            }
            "--claim" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --claim");
                    return ExitCode::from(2);
                };
                claim_raw = Some(val.clone());
            }
            "--cpu-rate" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --cpu-rate");
                    return ExitCode::from(2);
                };
                cpu_rate_raw = Some(val.clone());
            }
            "--record" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf coverage: missing value for --record");
                    return ExitCode::from(2);
                };
                record_path = Some(PathBuf::from(val));
            }
            "--json" => json_mode = true,
            other => {
                eprintln!("perf coverage: unknown option `{other}`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let mut entries = Vec::new();
    let mut batch_cpu_shadow = None;

    if let Some(path) = record_path {
        let bytes = match fs::read(&path) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("perf coverage: read {}: {e}", path.display());
                return ExitCode::from(2);
            }
        };
        let rec = match CoverageRecord::from_json_bytes(&bytes) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("perf coverage: {e}");
                return ExitCode::from(2);
            }
        };
        let computed = match share(rec.cores, rec.rho, rec.rate) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("perf coverage: {e}");
                return ExitCode::from(2);
            }
        };
        let dev_ws = match rec.rate.world_seconds_per_second() {
            Ok(w) => w,
            Err(e) => {
                eprintln!("perf coverage: {e}");
                return ExitCode::from(2);
            }
        };
        let ref_ws = match rec.rho.checked_mul_ratio(u128::from(rec.cores), 1) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("perf coverage: {e}");
                return ExitCode::from(2);
            }
        };
        let claim_res = match check_claim(&rec) {
            Ok(Ok(v)) => Ok(v.claimed_share),
            Ok(Err(finding)) => Err(finding),
            Err(e) => {
                eprintln!("perf coverage: {e}");
                return ExitCode::from(2);
            }
        };
        entries.push(CoverageEntry {
            cores: rec.cores,
            rho: rec.rho,
            rate: rec.rate,
            referee_world_seconds_per_s: ref_ws,
            device_world_seconds_per_s: dev_ws,
            share: computed,
            claim_check: Some(claim_res),
        });
    } else {
        let Some(c) = cores else {
            eprintln!("perf coverage: --cores is required");
            return ExitCode::from(2);
        };
        let Some(rhos_s) = rhos_raw else {
            eprintln!("perf coverage: --rho is required");
            return ExitCode::from(2);
        };
        let Some(rates_s) = rates_raw else {
            eprintln!("perf coverage: --rate is required");
            return ExitCode::from(2);
        };
        let Some(h_s) = h_raw else {
            eprintln!("perf coverage: --h is required");
            return ExitCode::from(2);
        };
        let Some(dec_s) = dec_raw else {
            eprintln!("perf coverage: --decimation is required (ADR-PERF-02)");
            return ExitCode::from(2);
        };

        let h = match parse_positive_rational("h", &h_s) {
            Ok(v) => v,
            Err(e) => {
                eprintln!("perf coverage: {e}");
                return ExitCode::from(2);
            }
        };
        let dec = match Decimation::parse(&dec_s) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("perf coverage: invalid --decimation `{dec_s}`: {e}");
                return ExitCode::from(2);
            }
        };
        let claim_val = match claim_raw {
            Some(ref cs) => match parse_exact_rational("claim", cs) {
                Ok(v) => Some(v),
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            },
            None => None,
        };

        let mut parsed_rhos = Vec::new();
        for tok in rhos_s.split(',') {
            match parse_exact_rational("rho", tok) {
                Ok(r) => parsed_rhos.push(r),
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            }
        }
        let mut parsed_rates = Vec::new();
        for tok in rates_s.split(',') {
            let r_val = match parse_exact_rational("rate", tok) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            };
            match DeviceRate::world_steps_per_s(r_val, dec, h) {
                Ok(dr) => parsed_rates.push(dr),
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            }
        }

        for &dev_rate in &parsed_rates {
            let dev_ws = match dev_rate.world_seconds_per_second() {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            };
            for &rho in &parsed_rhos {
                let s = match share(c, rho, dev_rate) {
                    Ok(v) => v,
                    Err(e) => {
                        eprintln!("perf coverage: {e}");
                        return ExitCode::from(2);
                    }
                };
                let ref_ws = match rho.checked_mul_ratio(u128::from(c), 1) {
                    Ok(w) => w,
                    Err(e) => {
                        eprintln!("perf coverage: {e}");
                        return ExitCode::from(2);
                    }
                };
                let cc = match claim_val {
                    Some(claimed_share) => {
                        let rec = CoverageRecord {
                            cores: c,
                            rho,
                            rate: dev_rate,
                            claimed_share,
                        };
                        match check_claim(&rec) {
                            Ok(Ok(v)) => Some(Ok(v.claimed_share)),
                            Ok(Err(finding)) => Some(Err(finding)),
                            Err(e) => {
                                eprintln!("perf coverage: {e}");
                                return ExitCode::from(2);
                            }
                        }
                    }
                    None => None,
                };
                entries.push(CoverageEntry {
                    cores: c,
                    rho,
                    rate: dev_rate,
                    referee_world_seconds_per_s: ref_ws,
                    device_world_seconds_per_s: dev_ws,
                    share: s,
                    claim_check: cc,
                });
            }
        }

        if let (Some(cpu_s), Some(&first_dev)) = (cpu_rate_raw, parsed_rates.first()) {
            let cpu_val = match parse_exact_rational("cpu-rate", &cpu_s) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            };
            let cpu_rate = match DeviceRate::world_steps_per_s(cpu_val, dec, h) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            };
            let sh = match shadow_share_cpu(cpu_rate, first_dev) {
                Ok(s) => s,
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            };
            let cpu_ws = match cpu_rate.world_seconds_per_second() {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            };
            let dev_ws = match first_dev.world_seconds_per_second() {
                Ok(w) => w,
                Err(e) => {
                    eprintln!("perf coverage: {e}");
                    return ExitCode::from(2);
                }
            };
            batch_cpu_shadow = Some(CpuShadowEntry {
                cpu_rate,
                device_rate: first_dev,
                cpu_world_seconds_per_s: cpu_ws,
                device_world_seconds_per_s: dev_ws,
                shadow_share: sh,
            });
        }
    }

    let report = CoverageReport {
        entries,
        batch_cpu_shadow,
    };
    let ok = report.all_claims_accepted();
    let _ = json_mode; // Always emit one canonical JSON object.
    match report.to_canonical_json() {
        Ok(bytes) => {
            println!("{}", String::from_utf8_lossy(bytes.as_bytes()));
        }
        Err(e) => {
            eprintln!("perf coverage: JSON serialization failed: {e}");
            return ExitCode::from(2);
        }
    }
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}

fn run_hypotheses(args: &[String]) -> ExitCode {
    let mut file_path: Option<PathBuf> = None;
    let mut base_path: Option<PathBuf> = None;
    let mut measurements_path: Option<PathBuf> = None;
    let mut json_mode = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--file" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf hypotheses: missing value for --file");
                    return ExitCode::from(2);
                };
                file_path = Some(PathBuf::from(val));
            }
            "--base" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf hypotheses: missing value for --base");
                    return ExitCode::from(2);
                };
                base_path = Some(PathBuf::from(val));
            }
            "--measurements" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("perf hypotheses: missing value for --measurements");
                    return ExitCode::from(2);
                };
                measurements_path = Some(PathBuf::from(val));
            }
            "--json" => json_mode = true,
            other => {
                eprintln!("perf hypotheses: unknown option `{other}`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let path = match file_path {
        Some(p) => p,
        None => match frob_core::testkit::registry::root() {
            Ok(r) => r.join(PERF_HYPOTHESES_PATH),
            Err(e) => {
                eprintln!("perf hypotheses: locate repo root: {e}");
                return ExitCode::from(2);
            }
        },
    };

    let reg = match PerfHypothesisRegister::load(&path) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("perf hypotheses: {e}");
            return ExitCode::from(2);
        }
    };

    let mut findings = lint_register(&reg);
    if let Some(bp) = base_path {
        let base = match PerfHypothesisRegister::load(&bp) {
            Ok(r) => r,
            Err(e) => {
                eprintln!("perf hypotheses: load base {}: {e}", bp.display());
                return ExitCode::from(2);
            }
        };
        findings.extend(lint_against_base(&base, &reg));
    }
    if let Some(mp) = measurements_path {
        let mbytes = match fs::read(&mp) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("perf hypotheses: read {}: {e}", mp.display());
                return ExitCode::from(2);
            }
        };
        let mrecords = match parse_measurement_records_json(&mbytes) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("perf hypotheses: {e}");
                return ExitCode::from(2);
            }
        };
        findings.extend(lint_ledger_order(&reg, &mrecords));
    }

    let _ = json_mode;
    match reg.report_canonical_json(&findings) {
        Ok(bytes) => {
            println!("{}", String::from_utf8_lossy(bytes.as_bytes()));
        }
        Err(e) => {
            eprintln!("perf hypotheses: JSON serialization failed: {e}");
            return ExitCode::from(2);
        }
    }
    if findings.is_empty() {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}
