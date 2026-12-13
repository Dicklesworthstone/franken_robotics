#![deny(unsafe_code)]

//! CLI runner for the `N40-09` gate-register vs chapter-declaration agreement lint
//! (`GATE-GAUNT-10`, `N40-KA` R-21, `N40-CX` RC-28..RC-32) and its `N40-05` §5a
//! attached exit-review check interface (`scripts/exit/register-agreement.sh`).
//!
//! Standalone lint usage:
//!   cargo run -p frob-conformance --example register_agreement -- \
//!     [--root <dir>] [--gates <path>] [--subsystems <path>] [--resolved <path>] \
//!     [--exit <M0..M8>] [--epic-listings <path>] [--check-raw-count] [--json]
//!   Exits 0 on pass, 2 on findings (or raw-count mismatch), 3 on usage/I/O/parse error.
//!
//! Attached exit-review check usage (`N40-05` §5a):
//!   cargo run -p frob-conformance --example register_agreement -- \
//!     [exit-check] <M0..M8> [--root <dir>] [--check-raw-count] [--json]
//!   Prints `{check, milestone, section, blocks, warnings}` canonical JSON with `--json`
//!   (or Markdown `section` without `--json`) and exits 0 whenever the check ran.

use std::env;
use std::io;
use std::process::ExitCode;

use frob_conformance::register_agreement::run_cli;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut stdout = io::stdout().lock();
    let mut stderr = io::stderr().lock();
    match run_cli(&args, &mut stdout, &mut stderr) {
        Ok(()) => ExitCode::SUCCESS,
        Err(code) => ExitCode::from(code),
    }
}
