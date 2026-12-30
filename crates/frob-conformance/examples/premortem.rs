#![deny(unsafe_code)]

//! Thin CLI target for the two pre-mortems (`frob_conformance::exit::premortem`, `N41-PM`).
//!
//! Usage:
//!   cargo run -p frob-conformance --example premortem -- read <M0..M8> [--root <dir>] [--json]

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match frob_conformance::exit::premortem::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
