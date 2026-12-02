#![deny(unsafe_code)]

//! Spark gate register status reporter and checker (`N21c-32`).
//!
//! Usage:
//!   cargo run -p frob-conformance --example spark_gate_status -- \
//!     [--root <repo>] [--gates <gates.toml>] [--controls <controls.toml>] \
//!     [--contract <contract.toml>] [--closed M0,M2] [--check-contract-table] [--json]
//!
//! Exits 0 when all six Spark registry checks (`(0)`..`(5)`) pass (and the
//! mechanism table in `crates/frob-kernels/CONTRACT.md` matches when
//! `--check-contract-table` is supplied), 2 when any check fails, and 3 on
//! usage or I/O errors.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use frob_conformance::reasons::workspace_root;
use frob_conformance::register::spark::{
    SPARK_CONTRACT_MD_REL, SPARK_CONTRACT_TOML_REL, check_spark_register,
    extract_mechanism_register_block, render_mechanism_register_markdown, spark_gate_spec,
    spark_kill_spec,
};
use frob_conformance::register::validate::{
    ValidationContext, parse_register_bytes, validate as validate_register,
};
use frob_core::contract::read_gate_decls;
use frob_core::testkit::registry::Controls;

fn write_stderr(msg: &str) {
    let _ = writeln!(io::stderr(), "{msg}");
}

fn write_stdout(msg: &str) {
    let _ = writeln!(io::stdout(), "{msg}");
}

fn main() -> ExitCode {
    let mut root: Option<PathBuf> = None;
    let mut gates_path: Option<PathBuf> = None;
    let mut controls_path: Option<PathBuf> = None;
    let mut contract_path: Option<PathBuf> = None;
    let mut closed_milestones: BTreeSet<String> = BTreeSet::new();
    let mut json_mode = false;
    let mut check_contract_table = false;

    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => match args.next() {
                Some(v) => root = Some(PathBuf::from(v)),
                None => {
                    write_stderr("spark_gate_status: --root requires a path");
                    return ExitCode::from(3);
                }
            },
            "--gates" => match args.next() {
                Some(v) => gates_path = Some(PathBuf::from(v)),
                None => {
                    write_stderr("spark_gate_status: --gates requires a path");
                    return ExitCode::from(3);
                }
            },
            "--controls" => match args.next() {
                Some(v) => controls_path = Some(PathBuf::from(v)),
                None => {
                    write_stderr("spark_gate_status: --controls requires a path");
                    return ExitCode::from(3);
                }
            },
            "--contract" => match args.next() {
                Some(v) => contract_path = Some(PathBuf::from(v)),
                None => {
                    write_stderr("spark_gate_status: --contract requires a path");
                    return ExitCode::from(3);
                }
            },
            "--closed" => match args.next() {
                Some(v) => {
                    for part in v.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        closed_milestones.insert(part.to_owned());
                    }
                }
                None => {
                    write_stderr("spark_gate_status: --closed requires comma-separated milestones");
                    return ExitCode::from(3);
                }
            },
            "--json" => json_mode = true,
            "--check-contract-table" => check_contract_table = true,
            other => {
                write_stderr(&format!("spark_gate_status: unknown argument `{other}`"));
                return ExitCode::from(3);
            }
        }
    }

    let repo_root = root.unwrap_or_else(workspace_root);
    let gates_file = gates_path.unwrap_or_else(|| repo_root.join("registries/gates.toml"));
    let controls_file = controls_path
        .unwrap_or_else(|| repo_root.join("crates/frob-conformance/registry/controls.toml"));
    let contract_file = contract_path.unwrap_or_else(|| repo_root.join(SPARK_CONTRACT_TOML_REL));

    let gates_bytes = match fs::read(&gates_file) {
        Ok(b) => b,
        Err(e) => {
            write_stderr(&format!(
                "spark_gate_status: read {}: {e}",
                gates_file.display()
            ));
            return ExitCode::from(3);
        }
    };
    let register = match parse_register_bytes(&gates_bytes, &gates_file.display().to_string()) {
        Ok(r) => r,
        Err(errs) => {
            for v in &errs {
                write_stderr(&format!("register-parse-error: {v}"));
            }
            return ExitCode::from(2);
        }
    };

    let controls_bytes = match fs::read(&controls_file) {
        Ok(b) => b,
        Err(e) => {
            write_stderr(&format!(
                "spark_gate_status: read {}: {e}",
                controls_file.display()
            ));
            return ExitCode::from(3);
        }
    };
    let controls =
        match Controls::parse_bytes(&controls_bytes, &controls_file.display().to_string()) {
            Ok(c) => c,
            Err(e) => {
                write_stderr(&format!("controls-parse-error: {e}"));
                return ExitCode::from(2);
            }
        };

    // Run full register validator (`N40-01`/`N40-03`) for duplicate-id / schema / pass rules.
    let ctx = ValidationContext {
        controls: Some(controls.clone()),
        ..ValidationContext::default()
    };
    let reg_violations = validate_register(&register, &ctx);

    let decls = match read_gate_decls(&contract_file) {
        Ok(d) => d,
        Err(e) => {
            write_stderr(&format!(
                "spark_gate_status: read declarations {}: {e}",
                contract_file.display()
            ));
            return ExitCode::from(2);
        }
    };

    let mut report = check_spark_register(&register, &controls, &decls, &closed_milestones);

    let mut contract_table_ok = true;
    if check_contract_table {
        contract_table_ok = verify_contract_mechanism_table(&repo_root);
    }

    let spark_reg_violations: Vec<_> = reg_violations
        .iter()
        .filter(|v| {
            v.gate_id
                .as_deref()
                .is_some_and(|g| spark_gate_spec(g).is_some() || spark_kill_spec(g).is_some())
                || v.reason == "duplicate-id"
        })
        .collect();

    let all_ok = report.ok && spark_reg_violations.is_empty() && contract_table_ok;
    report.ok = all_ok;

    if json_mode {
        match report.to_canonical_json() {
            Ok(json) => write_stdout(&json),
            Err(e) => {
                write_stderr(&format!("spark_gate_status: canonical json error: {e}"));
                return ExitCode::from(3);
            }
        }
    } else {
        write_stdout(&format!(
            "spark_gate_status: ok={} gates={} kills={} mechanisms={} findings={}",
            all_ok,
            report.gate_count,
            report.kill_count,
            report.mechanism_count,
            report.findings.len()
        ));
        for g in &report.gates {
            write_stdout(&format!(
                "  {} | {} | {} | state={} | measured={}",
                g.id,
                g.claim,
                g.earliest,
                g.state,
                if g.measured.is_empty() {
                    "—"
                } else {
                    g.measured.as_str()
                }
            ));
        }
        for k in &report.kills {
            write_stdout(&format!(
                "  {} | {} | role={} | state={} | decided_by={}",
                k.id,
                k.decided_milestone,
                k.spark_role,
                k.state,
                k.decided_by.join(",")
            ));
        }
    }

    for v in &spark_reg_violations {
        write_stderr(&format!("register-violation: {v}"));
    }
    for f in &report.findings {
        write_stderr(&format!(
            "spark-finding[check={} kind={} id={}]: {}",
            f.check,
            f.kind.as_str(),
            f.id,
            f.detail
        ));
    }

    if all_ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    }
}

fn verify_contract_mechanism_table(repo_root: &Path) -> bool {
    let md_path = repo_root.join(SPARK_CONTRACT_MD_REL);
    let md = match fs::read_to_string(&md_path) {
        Ok(s) => s,
        Err(e) => {
            write_stderr(&format!(
                "spark_gate_status: read {}: {e}",
                md_path.display()
            ));
            return false;
        }
    };
    let expected = render_mechanism_register_markdown();
    match extract_mechanism_register_block(&md) {
        Some(found) if found == expected => true,
        Some(_) => {
            write_stderr(&format!(
                "spark_gate_status: mechanism register table in {} disagrees with generated table",
                md_path.display()
            ));
            false
        }
        None => {
            write_stderr(&format!(
                "spark_gate_status: missing mechanism register markers in {}",
                md_path.display()
            ));
            false
        }
    }
}
