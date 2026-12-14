#![deny(unsafe_code)]

//! CLI entry point for `PILOT-HAB-03` twin-package checklist inspector (`N19c-01`).
//!
//! Usage:
//!   cargo run --manifest-path tools/pilots/ingest_inspect/Cargo.toml -- <package> --checklist <frozen checklist> --json

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use ingest_inspect_pilot::{inspect_package_path, report_to_canonical_json};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut package: Option<PathBuf> = None;
    let mut checklist: Option<PathBuf> = None;
    let mut json_mode = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--checklist" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("ingest_inspect_pilot: --checklist requires a file path");
                    return ExitCode::from(3);
                }
                checklist = Some(PathBuf::from(&args[i]));
            }
            "--json" => {
                json_mode = true;
            }
            other if !other.starts_with('-') && package.is_none() => {
                package = Some(PathBuf::from(other));
            }
            other => {
                eprintln!("ingest_inspect_pilot: unexpected argument `{other}`");
                return ExitCode::from(3);
            }
        }
        i += 1;
    }

    let Some(pkg) = package else {
        eprintln!("usage: ingest_inspect_pilot <package> [--checklist <file>] [--json]");
        return ExitCode::from(3);
    };

    match inspect_package_path(&pkg, checklist.as_deref()) {
        Ok(report) => {
            if json_mode {
                print!("{}", report_to_canonical_json(&report));
            } else {
                println!(
                    "verdict={} recommendation={} scale={} tetra_ratio={:?} digest={}",
                    report.verdict,
                    report.recommendation,
                    report.scale_label.as_str(),
                    report.tetra_ratio,
                    report.package_digest
                );
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("ingest_inspect_pilot: {e}");
            ExitCode::from(2)
        }
    }
}
