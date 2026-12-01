#![deny(unsafe_code)]

//! CLI driver for the risk register (`N41-01`, §41.3–§41.5, §43.2).
//!
//! Usage:
//!   cargo run -p frob-conformance --example risks -- check [--complete] [--cross] [--root <dir>] [--json]
//!   cargo run -p frob-conformance --example risks -- review <M0..M8> [--root <dir>] [--reviewer <session>] [--commit <sha>] [--implementers <csv>] [--readings <path>] [--no-write] [--json]
//!   cargo run -p frob-conformance --example risks -- printout [--write | --check] [--root <dir>] [--json]
//!   cargo run -p frob-conformance --example risks -- plants --exit <M0..M8> [--id RISK-nn] [--root <dir>] [--all] [--json]

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match frob_conformance::exit::risks::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
