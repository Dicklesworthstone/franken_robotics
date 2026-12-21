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
    // Preserve filesystem bytes. env::args() can panic and print a private
    // path when an argument is not valid UTF-8.
    let mut args = env::args_os().skip(1);
    let mut package: Option<PathBuf> = None;
    let mut checklist: Option<PathBuf> = None;
    let mut json_mode = false;

    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--checklist") if checklist.is_none() => {
                let Some(path) = args.next() else {
                    eprintln!("ingest_inspect_pilot: --checklist requires a file path");
                    return ExitCode::from(3);
                };
                checklist = Some(PathBuf::from(path));
            }
            Some("--json") => {
                json_mode = true;
            }
            _ if !arg.as_encoded_bytes().starts_with(b"-") && package.is_none() => {
                package = Some(PathBuf::from(arg));
            }
            _ => {
                eprintln!("ingest_inspect_pilot: unexpected argument");
                return ExitCode::from(3);
            }
        }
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
