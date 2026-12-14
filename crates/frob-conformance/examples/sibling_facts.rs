#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Thin CLI entrypoint for the sibling-fact probe runner (`N33a-09`, `N00-16`, `N33a-28`).
//!
//! Usage:
//!   `cargo run -p frob-conformance --example sibling_facts -- report [--sheet <name>] [--lock <path>] [--receipt <path>] [--registry <path>]`

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match frob_conformance::sibling_facts::run_cli(&args) {
        Ok(json) => {
            println!("{json}");
            ExitCode::SUCCESS
        }
        Err((code, msg)) => {
            eprintln!("sibling_facts: {msg}");
            ExitCode::from(u8::try_from(code).unwrap_or(1))
        }
    }
}
