//! Operator tool for the golden fixtures of Appendix L (bead `NJL-07`).
//!
//! Not a `frob` product verb and never exposed over MCP (`ADR-GAUNT-01`). `check` writes nothing;
//! `resolve` and `bless` write only below the golden directory.

#![forbid(unsafe_code)]

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut out, mut err) = (std::io::stdout().lock(), std::io::stderr().lock());
    ExitCode::from(frob_conformance::golden::run_cli(&args, &mut out, &mut err))
}
