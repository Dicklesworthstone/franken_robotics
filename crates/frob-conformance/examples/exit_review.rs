#![deny(unsafe_code)]

//! CLI driver for the shared milestone exit review runner (`N40-05`, `scripts/exit/review.sh`)
//! and built-in attached-check wrappers (`moonshot-cap`, `risks-complete`, `open-complete`,
//! `firewall`, `owner-calendar`).
//!
//! Reads registers and executes attached checks only; never writes `registries/gates.toml`.

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match frob_conformance::exit::review::run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
