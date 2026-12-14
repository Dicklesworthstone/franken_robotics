#![deny(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! Registry report CLI example for `frob-conformance` (`N28cp2-01`, `N19c-27`, ADR-GAUNT-01, BD-025).
//!
//! Subcommands:
//!   obligations [--chapter <28|ATEL|...>] [--registry <path>] [--repo-root <dir>]
//!               [--verify-bounds] [--json]
//!   invariants  [--section habitat] [--registry <path>] [--repo-root <dir>]
//!               [--milestone-exit <M0..M8>] [--json]
//!
//! Later beads (e.g. `N28-CX`) extend this example with additional subcommands
//! such as `controls`.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use frob_conformance::invariants::{
    INVARIANTS_PATH, InvariantsRegistry, audit_habitat, discover_workspace_test_symbols,
    parse_milestone_num,
};
use frob_conformance::obligations::{
    OBLIGATIONS_PATH, ObligationRegistry, ObligationsReport, bounds,
};
use frob_core::canon::{self, Canonical};

struct ErrorReport<'a> {
    errors: &'a [String],
}

impl Canonical for ErrorReport<'_> {
    fn write(&self, w: frob_core::canon::Value<'_>) -> Result<(), frob_core::canon::CanonError> {
        w.object(|o| {
            o.array("errors", |a| {
                for msg in self.errors {
                    a.push_str(msg);
                }
                Ok(())
            })?;
            o.bool("ok", false)?;
            Ok(())
        })
    }
}

fn emit_errors(as_json: bool, errors: &[String]) -> ! {
    if as_json {
        let out = canon::to_canonical(&ErrorReport { errors })
            .map(|b| b.as_str().to_owned())
            .unwrap_or_else(|_| "{\"ok\":false}".to_owned());
        println!("{out}");
    } else {
        for err in errors {
            eprintln!("registry_report: {err}");
        }
    }
    process::exit(3);
}

fn default_repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .map_or_else(|| PathBuf::from("."), PathBuf::from)
}

fn run_obligations(args: &[String]) {
    let mut chapter: Option<String> = None;
    let mut registry_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut verify_bounds = false;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--chapter" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report obligations: --chapter requires a value");
                    process::exit(2);
                }
                chapter = Some(args[i].clone());
            }
            "--registry" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report obligations: --registry requires a path");
                    process::exit(2);
                }
                registry_path = Some(PathBuf::from(&args[i]));
            }
            "--repo-root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report obligations: --repo-root requires a directory");
                    process::exit(2);
                }
                repo_root = Some(PathBuf::from(&args[i]));
            }
            "--verify-bounds" => verify_bounds = true,
            "--json" => as_json = true,
            other => {
                eprintln!("registry_report obligations: unknown argument `{other}`");
                process::exit(2);
            }
        }
        i += 1;
    }

    let root = repo_root.unwrap_or_else(default_repo_root);

    let reg = match registry_path {
        Some(ref p) => ObligationRegistry::from_path(p, Some(&root)),
        None => {
            let candidate = root.join(OBLIGATIONS_PATH);
            ObligationRegistry::from_path(&candidate, Some(&root))
        }
    };
    let reg = match reg {
        Ok(r) => r,
        Err(err) => emit_errors(as_json, &[err.to_string()]),
    };

    if verify_bounds && let Err(errs) = bounds::verify_atelier_inventory_and_bounds(&reg) {
        emit_errors(as_json, &errs);
    }

    let report = ObligationsReport::from_registry(&reg, chapter.as_deref());
    if as_json {
        match report.to_canonical_json() {
            Ok(json) => println!("{json}"),
            Err(err) => emit_errors(true, &[format!("canonical JSON error: {err}")]),
        }
    } else {
        println!(
            "obligations (schema={}, chapter={}, rows={}):",
            report.schema,
            report.chapter.unwrap_or("all"),
            report.rows.len()
        );
        for row in &report.rows {
            let due_s = row.due.milestones().join(",");
            println!(
                "  {} | status={} | due={} | gate={}",
                row.id,
                row.status,
                due_s,
                if row.gate.is_empty() {
                    "-"
                } else {
                    row.gate.as_str()
                }
            );
        }
    }
}

fn run_invariants(args: &[String]) {
    let mut section = "habitat".to_owned();
    let mut registry_path: Option<PathBuf> = None;
    let mut repo_root: Option<PathBuf> = None;
    let mut milestone_exit: Option<u8> = None;
    let mut as_json = false;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--section" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --section requires a value");
                    process::exit(2);
                }
                section = args[i].clone();
            }
            "--registry" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --registry requires a path");
                    process::exit(2);
                }
                registry_path = Some(PathBuf::from(&args[i]));
            }
            "--repo-root" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --repo-root requires a directory");
                    process::exit(2);
                }
                repo_root = Some(PathBuf::from(&args[i]));
            }
            "--milestone-exit" => {
                i += 1;
                if i >= args.len() {
                    eprintln!("registry_report invariants: --milestone-exit requires M0..M8");
                    process::exit(2);
                }
                let Some(m) = parse_milestone_num(&args[i]) else {
                    eprintln!(
                        "registry_report invariants: invalid --milestone-exit `{}` (expected M0..M8)",
                        args[i]
                    );
                    process::exit(2);
                };
                milestone_exit = Some(m);
            }
            "--json" => as_json = true,
            other => {
                eprintln!("registry_report invariants: unknown argument `{other}`");
                process::exit(2);
            }
        }
        i += 1;
    }

    if section != "habitat" {
        eprintln!("registry_report invariants: unsupported section `{section}` (expected habitat)");
        process::exit(2);
    }

    let root = repo_root.unwrap_or_else(default_repo_root);
    let path = registry_path.unwrap_or_else(|| root.join(INVARIANTS_PATH));
    let raw_bytes = match fs::read(&path) {
        Ok(b) => b,
        Err(err) => emit_errors(
            as_json,
            &[format!("cannot read `{}`: {err}", path.display())],
        ),
    };
    let digest = frob_core::id::hash_blob(&raw_bytes).to_hex();
    let reg = match InvariantsRegistry::from_bytes(&raw_bytes) {
        Ok(r) => r,
        Err(err) => emit_errors(as_json, &[err.to_string()]),
    };
    let ws_tests = discover_workspace_test_symbols(&root);
    let path_str = path.to_string_lossy().into_owned();
    let report = audit_habitat(&reg, &path_str, &digest, &ws_tests, &root, milestone_exit);

    if as_json {
        match report.to_canonical_json() {
            Ok(json) => println!("{json}"),
            Err(err) => emit_errors(true, &[format!("canonical JSON error: {err}")]),
        }
    } else {
        println!(
            "invariants (section=habitat, total={}, bound={}, pending={}, downgraded={}, failed={}):",
            report.rows.len(),
            report.bound_count,
            report.pending_count,
            report.downgraded_count,
            report.failed_count
        );
        for row in &report.rows {
            println!(
                "  {} | status={} | class={} | passed={} | downgrade={}",
                row.id,
                row.status,
                row.class,
                row.passed,
                row.downgrade.as_deref().unwrap_or("none")
            );
        }
    }

    if !report.ok {
        process::exit(3);
    }
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(sub) = args.first().map(String::as_str) else {
        eprintln!("usage: registry_report <obligations|invariants> [options]");
        process::exit(2);
    };
    match sub {
        "obligations" => run_obligations(&args[1..]),
        "invariants" => run_invariants(&args[1..]),
        other => {
            eprintln!(
                "registry_report: unknown subcommand `{other}` (expected `obligations` or `invariants`)"
            );
            process::exit(2);
        }
    }
}
