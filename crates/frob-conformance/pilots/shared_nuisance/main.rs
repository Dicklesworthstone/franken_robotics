#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Standalone N25e-40 runner. The default stdout stream is the receipt.
//! Explicit output goes into a new directory so a rerun never replaces evidence.

#[path = "mod.rs"]
pub mod shared_nuisance;

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use frob_conformance::e2e::sha256::sha256_hex;
use frob_conformance::pilots::workspace_root;
use shared_nuisance::{
    ModelConfig, Mutant, frozen_protocol, render_receipt_json, render_report_markdown,
    render_truth_json, run_pilot,
};

const USAGE: &str = "pilot_shared_nuisance [--out-dir NEW_DIR] [--print-truth | --print-report | --print-receipt] [--mutant none|d-as-p|tau-shared-q-indep] [--assert-reproduced]";

fn run() -> Result<ExitCode, String> {
    let mut out = None;
    let mut print = None;
    let mut mutant = Mutant::None;
    let mut require_match = false;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out-dir" if out.is_none() => {
                out = Some(PathBuf::from(args.next().ok_or(USAGE)?));
            }
            "--print-truth" | "--print-report" | "--print-receipt" if print.is_none() => {
                print = Some(arg);
            }
            "--mutant" => {
                mutant = Mutant::parse(&args.next().ok_or(USAGE)?).ok_or(USAGE)?;
            }
            "--assert-reproduced" => require_match = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(ExitCode::SUCCESS);
            }
            _ => return Err(format!("invalid argument {arg}\n{USAGE}")),
        }
    }
    let protocol = frozen_protocol(&workspace_root())?;
    let report =
        run_pilot(&ModelConfig::default(), mutant, &protocol).map_err(|e| e.to_string())?;
    if mutant == Mutant::None && !report.all_controls_caught() {
        return Err("negative control escaped detection".to_owned());
    }
    let (truth, truth_b3) = render_truth_json(&report);
    let truth_sha = sha256_hex(truth.as_bytes());
    let (receipt, receipt_b3) = render_receipt_json(&report, &truth_b3);
    let markdown = render_report_markdown(&report, &truth_b3, &truth_sha, &receipt_b3);
    if let Some(dir) = out {
        fs::create_dir(&dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
        let write = |file: &str, data: &str| {
            let path = dir.join(file);
            fs::write(&path, data).map_err(|e| format!("write {}: {e}", path.display()))
        };
        write("truth.json", &truth)?;
        write("truth.sha256", &format!("sha256:{truth_sha}\n"))?;
        write("shared_nuisance.md", &markdown)?;
        write(&format!("{receipt_b3}.json"), &receipt)?;
    }
    match print.as_deref() {
        Some("--print-truth") => print!("{truth}"),
        Some("--print-report") => print!("{markdown}"),
        _ => print!("{receipt}"),
    }
    if require_match && report.falsifier_holds {
        eprintln!(
            "{}: {}",
            report.verdict,
            report.first_diff.as_deref().unwrap_or_default()
        );
        return Ok(ExitCode::from(3));
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    run().unwrap_or_else(|e| {
        eprintln!("pilot_shared_nuisance: {e}");
        ExitCode::from(2)
    })
}
