#![deny(unsafe_code)]

//! Prints the shield levels in force (`N22b-27`, `OPEN-SHIELD-2`):
//!   cargo run -p frob-conformance --example shield_levels -- [--json] [--root <dir>] [--lint]
//!     [--first-episode <YYYY-MM-DD>]

use std::env;
use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let (mut out, mut err) = (io::stdout().lock(), io::stderr().lock());
    match frob_conformance::shield_levels::run_cli(&args, &mut out, &mut err) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
