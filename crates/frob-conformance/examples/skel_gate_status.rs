#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Deterministic Skeleton pre-registration status & audit CLI (`N14b-26`).
//!
//! Usage:
//!   cargo run -p frob-conformance --example skel_gate_status -- \
//!     [--repo-root <dir>] [--json | --ndjson-rows]
//!
//! Exits `0` when all 26 Skeleton rows (11 gates, 5 kill gates, 6 pilots, 4 open questions)
//! pass pre-registration checks, `2` on usage error, and `3` when any check fails.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use frob_conformance::exit::open::load_register as load_open_register;
use frob_conformance::pilots::load_register as load_pilot_register;
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::skel::{
    SkelPreflightDefaults, check_skel_preregistration, load_known_bead_keys, load_skel_declarations,
};
use frob_conformance::register::validate::load as load_gate_register;
use frob_core::canon;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut repo_root: Option<PathBuf> = None;
    let mut mode_json = false;
    let mut mode_ndjson = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("--repo-root requires a directory path");
                    return ExitCode::from(2);
                }
                repo_root = Some(PathBuf::from(&args[i]));
            }
            "--json" => mode_json = true,
            "--ndjson-rows" => mode_ndjson = true,
            other => {
                eprintln!("unknown argument `{other}`");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    let root = repo_root.unwrap_or_else(workspace_root);
    let gate_reg = match load_gate_register(&root.join("registries/gates.toml")) {
        Ok(r) => r,
        Err(errs) => {
            for e in errs {
                eprintln!("gates.toml: {e}");
            }
            return ExitCode::from(3);
        }
    };
    let decls = match load_skel_declarations(&root) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("declarations: {e}");
            return ExitCode::from(3);
        }
    };
    let pilots = match load_pilot_register(&root) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("pilots.toml: {e}");
            return ExitCode::from(3);
        }
    };
    let open_reg = match load_open_register(&root) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("open.toml: {e}");
            return ExitCode::from(3);
        }
    };
    let known_beads = match load_known_bead_keys(&root) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("issues.jsonl: {e}");
            return ExitCode::from(3);
        }
    };

    let defaults = SkelPreflightDefaults::default();
    let report = check_skel_preregistration(
        &gate_reg,
        &decls,
        &pilots,
        &open_reg,
        &defaults,
        known_beads.as_ref(),
        true,
    );

    if mode_ndjson {
        for row in &report.rows {
            match canon::to_canonical(row) {
                Ok(line) => println!("{}", line.as_str()),
                Err(e) => {
                    eprintln!("canonical json error: {e}");
                    return ExitCode::from(3);
                }
            }
        }
    } else if mode_json {
        match report.to_canonical_json() {
            Ok(json) => println!("{json}"),
            Err(e) => {
                eprintln!("canonical json error: {e}");
                return ExitCode::from(3);
            }
        }
    } else {
        println!(
            "ok={} rows_present={} rows_without_carrier={} gates={} kills={} pilots={} open={} findings={}",
            report.ok,
            report.rows_present,
            report.rows_without_carrier,
            report.gate_count,
            report.kill_count,
            report.pilot_count,
            report.open_count,
            report.findings.len()
        );
        for f in &report.findings {
            eprintln!("finding [{}] {}: {}", f.kind.as_str(), f.id, f.detail);
        }
    }

    if report.ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(3)
    }
}
