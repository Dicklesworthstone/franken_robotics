#![deny(unsafe_code)]

//! Thin CLI wrapper over `frob_conformance::kill::fsim` (`N33a-10`, `KILL-FSIM`).
//!
//! Usage:
//!   cargo run -p frob-conformance --example kill_fsim -- evaluate [--ledger <path>] [--root <dir>]

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match frob_conformance::kill::fsim::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
