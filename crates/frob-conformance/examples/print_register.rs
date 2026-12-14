#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Print the gate register (`N40-02`) from a `frob.gates/1` file into a file of the caller's choice.
//!
//! Usage:
//!   cargo run -p frob-conformance --example print_register -- --file <gates.toml> --out <REGISTER.md>
//!     [--committed <REGISTER.md>]
//!
//! Writes exactly what `cargo xtask check-generated` commits as `docs/delivery/register/REGISTER.md`
//! (`register::print::print_register_bytes`), so a script can regenerate the printout into a scratch
//! directory and compare it with the committed one. Prints `printed_blake3 <hex>` for the bytes written
//! and, with `--committed`, `committed_blake3 <hex>` and, when the two differ, the first differing line.
//! Exits `0` once the printout is written (the comparison is the caller's assertion), `2` on a usage
//! error and `3` when a file cannot be read, parsed or written.

use std::env;
use std::fs;
use std::process::ExitCode;

use frob_conformance::register::print::{first_differing_line, print_register_bytes};
use frob_core::id::hash_blob;

fn main() -> ExitCode {
    let mut file = None;
    let mut out = None;
    let mut committed = None;
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--file" => file = args.next(),
            "--out" => out = args.next(),
            "--committed" => committed = args.next(),
            other => {
                eprintln!("print_register: unknown argument `{other}`");
                return ExitCode::from(2);
            }
        }
    }
    let (Some(file), Some(out)) = (file, out) else {
        eprintln!(
            "usage: print_register --file <gates.toml> --out <REGISTER.md> [--committed <REGISTER.md>]"
        );
        return ExitCode::from(2);
    };
    let bytes = match fs::read(&file) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("print_register: read {file}: {e}");
            return ExitCode::from(3);
        }
    };
    let printed = match print_register_bytes(&bytes) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("print_register: {file}: {e}");
            return ExitCode::from(3);
        }
    };
    if let Err(e) = fs::write(&out, printed.as_bytes()) {
        eprintln!("print_register: write {out}: {e}");
        return ExitCode::from(3);
    }
    println!("printed_path {out}");
    println!("printed_blake3 {}", hash_blob(printed.as_bytes()).to_hex());
    if let Some(committed) = committed {
        let held = match fs::read_to_string(&committed) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("print_register: read {committed}: {e}");
                return ExitCode::from(3);
            }
        };
        println!("committed_path {committed}");
        println!("committed_blake3 {}", hash_blob(held.as_bytes()).to_hex());
        if let Some((line, expected, found)) = first_differing_line(&printed, &held) {
            println!("first_differing_line {line} expected={expected:?} found={found:?}");
        }
    }
    ExitCode::SUCCESS
}
