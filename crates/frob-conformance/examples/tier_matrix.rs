#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Print all cells before returning a failure, even when more than one binding is missing.
use std::{env, fs, process::ExitCode};

use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::workspace_root;
use frob_conformance::tier_matrix::{self, Evidence, Report};
use frob_conformance::tiers::{Milestone, builtins};

fn report() -> Result<Report, String> {
    let root = workspace_root();
    let args: Vec<_> = env::args().skip(1).collect();
    if args.is_empty() {
        return tier_matrix::current(&root);
    }
    if args != ["--plant", "unbind-cell"] {
        return Err("usage: tier_matrix [--plant unbind-cell]".into());
    }
    // Exercise the named negative control even at M0. Only this cell is under test.
    let gates = GateRegistry::load(&root).map_err(|e| e.to_string())?;
    let data = fs::read(root.join(tier_matrix::PATH)).map_err(|e| e.to_string())?;
    let cell = tier_matrix::parse(&data, &gates)?
        .into_iter()
        .find(|c| c.key() == "families-of-bodies/G5")
        .ok_or("missing control cell")?;
    let tables = builtins::all_builtin_tables().map_err(|e| e.to_string())?;
    let kept: Vec<_> = tables
        .values()
        .flat_map(|t| t.entries())
        .copied()
        .filter(|e| e.id != cell.entry)
        .collect();
    Ok(tier_matrix::evaluate(
        vec![cell],
        Milestone::M2,
        &gates,
        &kept,
        &Evidence::default(),
    ))
}

fn main() -> ExitCode {
    match report() {
        Ok(report) => {
            print!("{report}");
            if let Err(gaps) = report.require_bound() {
                eprintln!("{gaps}");
                return ExitCode::from(1);
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("{err}");
            ExitCode::from(2)
        }
    }
}
