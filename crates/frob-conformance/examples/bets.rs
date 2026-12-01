#![deny(unsafe_code)]

//! Thin CLI driver for the bet register (`N00-28`, §4, §40.5, §43.12).
//!
//! Usage:
//!   cargo run -p frob-conformance --example bets -- status [--root <dir>] [--bets <path>] [--gates <path>] [--milestone <Mn>] [--json]
//!   cargo run -p frob-conformance --example bets -- check [--root <dir>] [--bets <path>] [--gates <path>] [--json]
//!   cargo run -p frob-conformance --example bets -- readme [--root <dir>] [--bets <path>] [--gates <path>] [--milestone <Mn>]

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match frob_conformance::bets::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
