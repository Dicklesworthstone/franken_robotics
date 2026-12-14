#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Thin CLI example for thesis ceiling reports (`N00-17`, step 4).
//!
//! Usage:
//!   cargo run -p frob-conformance --example thesis -- ceilings --ledger <phase-ledger.json> [--json]
//!   cargo run -p frob-conformance --example thesis -- ceilings --published <pub.json> --measured <meas.json> [--json]

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use frob_conformance::thesis::report::{ceilings_from_path, ceilings_side_by_side};

fn usage() -> &'static str {
    "usage:\n  \
     thesis ceilings --ledger <phase-ledger.json> [--json]\n  \
     thesis ceilings --published <published.json> --measured <measured.json> [--json]"
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || args[0] == "-h" || args[0] == "--help" {
        eprintln!("{}", usage());
        return ExitCode::from(2);
    }
    if args[0] != "ceilings" {
        eprintln!("unknown subcommand `{}`\n{}", args[0], usage());
        return ExitCode::from(2);
    }

    let mut ledger: Option<PathBuf> = None;
    let mut published: Option<PathBuf> = None;
    let mut measured: Option<PathBuf> = None;
    let mut json = false;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--ledger" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("--ledger requires a path\n{}", usage());
                    return ExitCode::from(2);
                };
                ledger = Some(PathBuf::from(val));
                i += 2;
            }
            "--published" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("--published requires a path\n{}", usage());
                    return ExitCode::from(2);
                };
                published = Some(PathBuf::from(val));
                i += 2;
            }
            "--measured" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("--measured requires a path\n{}", usage());
                    return ExitCode::from(2);
                };
                measured = Some(PathBuf::from(val));
                i += 2;
            }
            "--json" => {
                json = true;
                i += 1;
            }
            other => {
                eprintln!("unknown flag `{other}`\n{}", usage());
                return ExitCode::from(2);
            }
        }
    }

    if let (Some(pub_path), Some(meas_path)) = (&published, &measured) {
        if ledger.is_some() {
            eprintln!(
                "cannot pass --ledger with --published/--measured\n{}",
                usage()
            );
            return ExitCode::from(2);
        }
        return match ceilings_side_by_side(pub_path, meas_path) {
            Ok(rep) => {
                if json {
                    match rep.to_canonical_json() {
                        Ok(bytes) => {
                            println!("{}", String::from_utf8_lossy(bytes.as_bytes()));
                            ExitCode::SUCCESS
                        }
                        Err(e) => {
                            eprintln!("refusal: {e}");
                            ExitCode::from(101)
                        }
                    }
                } else {
                    print!("{}", rep.to_human_table());
                    ExitCode::SUCCESS
                }
            }
            Err(e) => {
                eprintln!("refusal: {e}");
                ExitCode::from(101)
            }
        };
    }

    if published.is_some() || measured.is_some() {
        eprintln!(
            "--published and --measured must be provided together\n{}",
            usage()
        );
        return ExitCode::from(2);
    }

    let Some(ledger_path) = ledger else {
        eprintln!("missing --ledger <file>\n{}", usage());
        return ExitCode::from(2);
    };

    match ceilings_from_path(&ledger_path) {
        Ok(rep) => {
            if json {
                match rep.to_canonical_json() {
                    Ok(bytes) => {
                        println!("{}", String::from_utf8_lossy(bytes.as_bytes()));
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("refusal: {e}");
                        ExitCode::from(101)
                    }
                }
            } else {
                print!("{}", rep.to_human_table());
                ExitCode::SUCCESS
            }
        }
        Err(e) => {
            eprintln!("refusal: {e}");
            ExitCode::from(101)
        }
    }
}
