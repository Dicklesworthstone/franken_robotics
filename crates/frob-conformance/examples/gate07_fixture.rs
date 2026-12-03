#![deny(unsafe_code)]

//! CLI runner for the `N25a-14` `GATE-AUGUR-07` frozen fixture verifier.
//!
//! Usage:
//!   cargo run -p frob-conformance --example gate07_fixture -- [--root <dir>] [--json]
//!
//! Exits 0 when all 10 cards, 10 sealed truths, 20 freeze digests, exact rational
//! evaluations, and tool-name hygiene checks pass (`status = "fixture ready"`),
//! 2 when any finding is emitted, and 3 on usage or I/O errors.

use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use frob_conformance::fixtures::gate07::verify_fixture_suite;
use frob_conformance::reasons::workspace_root;

fn write_stderr(msg: &str) {
    let _ = writeln!(io::stderr(), "{msg}");
}

fn write_stdout(msg: &str) {
    let _ = writeln!(io::stdout(), "{msg}");
}

fn main() -> ExitCode {
    let mut root: Option<PathBuf> = None;
    let mut json_mode = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => match args.next() {
                Some(v) => root = Some(PathBuf::from(v)),
                None => {
                    write_stderr("gate07_fixture: --root requires a directory path");
                    return ExitCode::from(3);
                }
            },
            "--json" => json_mode = true,
            other => {
                write_stderr(&format!("gate07_fixture: unknown argument `{other}`"));
                return ExitCode::from(3);
            }
        }
    }

    let repo_root = root.unwrap_or_else(workspace_root);
    let report = match verify_fixture_suite(&repo_root) {
        Ok(r) => r,
        Err(err) => {
            write_stderr(&format!("gate07_fixture: {err}"));
            return ExitCode::from(3);
        }
    };

    if json_mode {
        match report.to_canonical_json() {
            Ok(bytes) => write_stdout(bytes.as_str()),
            Err(err) => {
                write_stderr(&format!("gate07_fixture: canonical json error: {err}"));
                return ExitCode::from(3);
            }
        }
    } else {
        write_stdout(&report.render_human());
    }

    if report.ok() {
        ExitCode::from(0)
    } else {
        ExitCode::from(2)
    }
}
