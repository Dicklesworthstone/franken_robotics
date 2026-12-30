#![deny(unsafe_code)]

//! CLI driver for the open-question register (`N41-03`, §42).
//!
//! Usage:
//!   cargo run -p frob-conformance --example open_questions -- check [--complete] [--root <dir>] [--json]
//!   cargo run -p frob-conformance --example open_questions -- due --exit <M0..M8> [--root <dir>] [--json]
//!   cargo run -p frob-conformance --example open_questions -- default <id> --exit <M0..M8> [--root <dir>] [--json]
//!   cargo run -p frob-conformance --example open_questions -- defaults-product [--root <dir>] [--json]
//!   cargo run -p frob-conformance --example open_questions -- printout [--write | --check] [--root <dir>] [--json]
//!   cargo run -p frob-conformance --example open_questions -- calendar <M0..M8> [--root <dir>] [--json]

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match frob_conformance::exit::open::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
