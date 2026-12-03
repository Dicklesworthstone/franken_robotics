#![deny(unsafe_code)]

//! CLI runner for the `N40-09` gate-register vs chapter-declaration agreement lint
//! (`GATE-GAUNT-10`, `N40-KA` R-21, `N40-CX` RC-28..RC-32).
//!
//! Usage:
//!   cargo run -p frob-conformance --example register_agreement -- \
//!     [--root <dir>] [--gates <path>] [--subsystems <path>] [--resolved <path>] \
//!     [--exit <M0..M8>] [--epic-listings <path>] [--check-raw-count] [--json]
//!
//! Exits 0 when all agreement checks pass, 2 when one or more agreement findings are
//! emitted, and 3 on usage or I/O errors.

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use frob_conformance::identifiers::SubsystemsRegistry;
use frob_conformance::reasons::workspace_root;
use frob_conformance::register::milestones::MilestoneId;
use frob_conformance::register::validate::parse_register_bytes;
use frob_conformance::register_agreement::{
    AgreementOptions, RESOLVED_DISCREPANCIES_PATH, ResolvedRegistry, check_agreement,
    collect_crate_gate_decls, count_raw_gate_blocks, parse_exit_listings,
};

fn write_stderr(msg: &str) {
    let _ = writeln!(io::stderr(), "{msg}");
}

fn write_stdout(msg: &str) {
    let _ = writeln!(io::stdout(), "{msg}");
}

fn main() -> ExitCode {
    let mut root: Option<PathBuf> = None;
    let mut gates_path: Option<PathBuf> = None;
    let mut subsystems_path: Option<PathBuf> = None;
    let mut resolved_path: Option<PathBuf> = None;
    let mut epic_path: Option<PathBuf> = None;
    let mut reviewed_exit: Option<MilestoneId> = None;
    let mut check_raw_count = false;
    let mut json_mode = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => match args.next() {
                Some(v) => root = Some(PathBuf::from(v)),
                None => {
                    write_stderr("register_agreement: --root requires a path");
                    return ExitCode::from(3);
                }
            },
            "--gates" => match args.next() {
                Some(v) => gates_path = Some(PathBuf::from(v)),
                None => {
                    write_stderr("register_agreement: --gates requires a path");
                    return ExitCode::from(3);
                }
            },
            "--subsystems" => match args.next() {
                Some(v) => subsystems_path = Some(PathBuf::from(v)),
                None => {
                    write_stderr("register_agreement: --subsystems requires a path");
                    return ExitCode::from(3);
                }
            },
            "--resolved" => match args.next() {
                Some(v) => resolved_path = Some(PathBuf::from(v)),
                None => {
                    write_stderr("register_agreement: --resolved requires a path");
                    return ExitCode::from(3);
                }
            },
            "--epic-listings" => match args.next() {
                Some(v) => epic_path = Some(PathBuf::from(v)),
                None => {
                    write_stderr("register_agreement: --epic-listings requires a path");
                    return ExitCode::from(3);
                }
            },
            "--exit" => match args.next() {
                Some(v) => match MilestoneId::parse(&v) {
                    Some(ms) => reviewed_exit = Some(ms),
                    None => {
                        write_stderr(&format!(
                            "register_agreement: unknown milestone `{v}` (expected M0..M8)"
                        ));
                        return ExitCode::from(3);
                    }
                },
                None => {
                    write_stderr("register_agreement: --exit requires a milestone M0..M8");
                    return ExitCode::from(3);
                }
            },
            "--check-raw-count" => check_raw_count = true,
            "--json" => json_mode = true,
            other => {
                write_stderr(&format!("register_agreement: unknown argument `{other}`"));
                return ExitCode::from(3);
            }
        }
    }

    let repo_root = root.unwrap_or_else(workspace_root);
    let gates_file = gates_path.unwrap_or_else(|| repo_root.join("registries/gates.toml"));
    let sub_file = subsystems_path.unwrap_or_else(|| repo_root.join("registries/subsystems.toml"));
    let res_file = resolved_path.unwrap_or_else(|| repo_root.join(RESOLVED_DISCREPANCIES_PATH));

    let gates_bytes = match fs::read(&gates_file) {
        Ok(b) => b,
        Err(err) => {
            write_stderr(&format!(
                "register_agreement: read {}: {err}",
                gates_file.display()
            ));
            return ExitCode::from(3);
        }
    };
    let register = match parse_register_bytes(&gates_bytes, &gates_file.display().to_string()) {
        Ok(r) => r,
        Err(errs) => {
            write_stderr(&format!(
                "register_agreement: parse {}: {errs:?}",
                gates_file.display()
            ));
            return ExitCode::from(3);
        }
    };
    let sub_bytes = match fs::read(&sub_file) {
        Ok(b) => b,
        Err(err) => {
            write_stderr(&format!(
                "register_agreement: read {}: {err}",
                sub_file.display()
            ));
            return ExitCode::from(3);
        }
    };
    let subsystems = match SubsystemsRegistry::from_bytes(&sub_bytes) {
        Ok(s) => s,
        Err(err) => {
            write_stderr(&format!(
                "register_agreement: load {}: {err}",
                sub_file.display()
            ));
            return ExitCode::from(3);
        }
    };
    let resolved = match ResolvedRegistry::load(&res_file) {
        Ok(r) => r,
        Err(err) => {
            write_stderr(&format!(
                "register_agreement: load {}: {err}",
                res_file.display()
            ));
            return ExitCode::from(3);
        }
    };
    let collected = match collect_crate_gate_decls(&repo_root) {
        Ok(c) => c,
        Err(err) => {
            write_stderr(&format!("register_agreement: collect decls: {err}"));
            return ExitCode::from(3);
        }
    };

    let epic_listings = match epic_path {
        Some(path) => match fs::read_to_string(&path).and_then(|txt| {
            parse_exit_listings(&txt).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
        }) {
            Ok(map) => Some(map),
            Err(err) => {
                write_stderr(&format!(
                    "register_agreement: load epic listings {}: {err}",
                    path.display()
                ));
                return ExitCode::from(3);
            }
        },
        None => {
            let default_epic =
                repo_root.join("crates/frob-conformance/tests/fixtures/register/exit_listings.txt");
            if default_epic.is_file() {
                match fs::read_to_string(&default_epic).and_then(|txt| {
                    parse_exit_listings(&txt)
                        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
                }) {
                    Ok(map) => Some(map),
                    Err(err) => {
                        write_stderr(&format!(
                            "register_agreement: load {}: {err}",
                            default_epic.display()
                        ));
                        return ExitCode::from(3);
                    }
                }
            } else {
                None
            }
        }
    };

    if check_raw_count && collected.parse_findings.is_empty() {
        let raw_count = match count_raw_gate_blocks(&repo_root) {
            Ok(n) => n,
            Err(err) => {
                write_stderr(&format!("register_agreement: count raw blocks: {err}"));
                return ExitCode::from(3);
            }
        };
        if raw_count != collected.decls.len() {
            write_stderr(&format!(
                "register_agreement: declarations_read ({}) != raw [[gate]] count ({raw_count})",
                collected.decls.len()
            ));
            return ExitCode::from(2);
        }
    }

    let options = AgreementOptions {
        reviewed_exit,
        epic_listings,
    };
    let report = check_agreement(&register, &subsystems, &resolved, &collected, &options);

    if json_mode {
        match report.to_canonical_json() {
            Ok(bytes) => write_stdout(bytes.as_str()),
            Err(err) => {
                write_stderr(&format!("register_agreement: canonical json error: {err}"));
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
