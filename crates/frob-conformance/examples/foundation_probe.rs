#![deny(unsafe_code)]

//! Foundation probe driver. Every measurement and assertion lives in the library.

use std::io::{self, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut stdout = io::stdout().lock();
    match args.as_slice() {
        [probe, flag] if probe == "sos-bounds" && flag == "--json" => {
            match frob_conformance::suite::sos_bounds() {
                Ok(json) if writeln!(stdout, "{json}").is_ok() => ExitCode::SUCCESS,
                Ok(_) => ExitCode::FAILURE,
                Err(detail) => {
                    let _ = writeln!(io::stderr().lock(), "{detail}");
                    let _ = writeln!(stdout, r#"{{"error":"sos-bounds failed"}}"#);
                    ExitCode::FAILURE
                }
            }
        }
        _ => {
            let _ = writeln!(
                io::stderr().lock(),
                "usage: foundation_probe sos-bounds --json"
            );
            ExitCode::from(2)
        }
    }
}
