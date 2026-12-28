#![deny(unsafe_code)]

//! CLI driver for the attached exit-review close audit (`N38b-03`, `N40-05` §5a, `GATE-GAUNT-01`).
//!
//! Usage:
//!   cargo run -p frob-conformance --example close_audit -- <M0..M8> \
//!     [--root <dir>] [--export <path>] [--logs <dir>] [--receipts <dir>] \
//!     [--out <path>] [--json] [--fail-on-findings]

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match frob_conformance::exit::close_audit::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
