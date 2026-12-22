#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Check or write the derived `ClaimId`s of `registries/gates.toml` (`RC2-08`).
//!
//! Usage:
//!   `cargo run -p frob-conformance --example gate_claim_ids -- [--root <dir>] [--write]`
//!
//! Without `--write`, prints one line per row whose `claim_id` is not the id derived from
//! its claim, threshold and tiers, and exits 1 when there is one. With `--write`, rewrites
//! only those `claim_id` lines, prints the rows it changed, and exits 0. `cargo xtask
//! check-generated` runs the same check (row `gate-claim-ids`).

use std::path::PathBuf;
use std::process::ExitCode;

use frob_conformance::register::claim_ids::{GATES_PATH, check, rewrite};

fn main() -> ExitCode {
    let mut root = PathBuf::from(".");
    let mut write = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--write" => write = true,
            "--root" => match args.next() {
                Some(dir) => root = PathBuf::from(dir),
                None => return usage("--root needs a directory"),
            },
            other => return usage(&format!("unknown argument `{other}`")),
        }
    }
    let path = root.join(GATES_PATH);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            eprintln!("gate_claim_ids: cannot read {}: {e}", path.display());
            return ExitCode::from(2);
        }
    };
    if write {
        match rewrite(&text) {
            Ok((out, changed)) => {
                if !changed.is_empty()
                    && let Err(e) = write_in_place(&path, &out)
                {
                    eprintln!("gate_claim_ids: cannot write {}: {e}", path.display());
                    return ExitCode::from(2);
                }
                for gate in &changed {
                    println!("wrote {gate}");
                }
                println!("gate_claim_ids: {} claim_id lines rewritten", changed.len());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("gate_claim_ids: {e}");
                ExitCode::from(2)
            }
        }
    } else {
        match check(text.as_bytes()) {
            Ok(found) if found.is_empty() => {
                println!("gate_claim_ids: every in-scope row holds its derived ClaimId");
                ExitCode::SUCCESS
            }
            Ok(found) => {
                for m in &found {
                    println!("{}", m.describe());
                }
                eprintln!(
                    "gate_claim_ids: {} rows differ; run with --write to rewrite their claim_id lines",
                    found.len()
                );
                ExitCode::from(1)
            }
            Err(e) => {
                eprintln!("gate_claim_ids: {e}");
                ExitCode::from(2)
            }
        }
    }
}

fn usage(problem: &str) -> ExitCode {
    eprintln!("gate_claim_ids: {problem}\nusage: gate_claim_ids [--root <dir>] [--write]");
    ExitCode::from(3)
}

/// Write through a sibling staging file and a rename, so a reader never sees half a file.
fn write_in_place(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    let staging = path.with_extension(format!("toml.tmp.{}", std::process::id()));
    std::fs::write(&staging, text)?;
    std::fs::rename(&staging, path)
}
