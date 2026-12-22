//! Crate-level conformance checks for `frob-cli` (`CONTRACT.md` + `contract.toml`).

use frob_core::registry::refusals::RefusalRegistry;
use frob_core::registry::toml::{self, Fields};

const CONTRACT_MD: &str = include_str!("../CONTRACT.md");
const CONTRACT_TOML: &str = include_str!("../contract.toml");
const REQUIRED_SECTIONS: &[&str] = &[
    "Purpose",
    "Inputs",
    "Outputs",
    "Invariants",
    "Refusals",
    "Determinism class",
    "Evidence class of outputs",
    "Validity domain",
    "Oracles",
    "Known gaps",
];

#[test]
fn contract_md_has_all_ten_non_empty_sections() {
    let mut sections: Vec<(&str, String)> = Vec::new();
    let mut current: Option<(&str, String)> = None;
    for line in CONTRACT_MD.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            if let Some(prev) = current.take() {
                sections.push(prev);
            }
            current = Some((heading.trim(), String::new()));
        } else if let Some((_, ref mut body)) = current {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some(prev) = current {
        sections.push(prev);
    }

    for &req in REQUIRED_SECTIONS {
        let found = sections
            .iter()
            .find(|(h, _)| *h == req)
            .unwrap_or_else(|| panic!("CONTRACT.md missing required heading `## {req}`"));
        assert!(
            !found.1.trim().is_empty(),
            "CONTRACT.md section `## {req}` must be non-empty"
        );
    }
}

#[test]
fn contract_toml_validates_against_strict_toml_and_refusals() {
    let reg = RefusalRegistry::load().expect("embedded refusals.toml must load");
    let root = toml::parse(CONTRACT_TOML.as_bytes()).expect("contract.toml must parse");
    let mut top = Fields::new(root, "contract.toml");

    let mut c = Fields::new(top.require_table("crate").unwrap(), "crate");
    assert_eq!(c.require_str("name").unwrap(), "frob-cli");
    assert_eq!(c.require_int("layer").unwrap(), 7);
    assert_eq!(c.require_int("rank").unwrap(), 2);
    assert_eq!(c.require_str("plane").unwrap(), "decision");
    assert_eq!(c.require_str("determinism").unwrap(), "D0");
    assert_eq!(c.require_str("evidence").unwrap(), "Tested");
    let _ = c.require_array("gates").unwrap();
    for sp in c.require_array("refusals").unwrap() {
        let code = sp.value.as_str().expect("refusal code must be string");
        reg.lookup(code, "frob-cli/contract.toml")
            .unwrap_or_else(|e| panic!("unknown refusal `{code}`: {e}"));
    }
    c.finish().unwrap();

    let _ = top.require_table("budgets").unwrap();
    let _ = top.require_table("safe_mode").unwrap();
    let _ = top.require_table("features").unwrap();
    let _ = top.take("gate");
    top.finish().unwrap();

    let decls =
        frob_core::contract::read_gate_decls_str(CONTRACT_TOML, "crates/frob-cli/contract.toml")
            .expect("[[gate]] blocks in frob-cli/contract.toml must validate");
    assert_eq!(decls.len(), 15, "frob-cli owns 15 Tether gate declarations");
}

#[test]
fn compiled_frob_binary_runs_live_wm_audit_physics_and_weights_help() {
    use std::path::PathBuf;
    use std::process::Command;

    let bin = env!("CARGO_BIN_EXE_frob");
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    let suite_path = repo_root.join("fixtures/wm/nexar_12_scenarios/suite.toml");

    // 1. Live `frob wm audit-physics nexar-1b --clips <suite.toml> --key cli-e2e-1 --json`
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let scratch_store = std::env::temp_dir()
        .join(format!(
            "frob-cli-conformance-{}-{nanos}",
            std::process::id()
        ))
        .join("ledger.db");
    let out = Command::new(bin)
        .env("FROB_STORE", &scratch_store)
        .args([
            "wm",
            "audit-physics",
            "nexar-1b",
            "--clips",
            suite_path.to_str().unwrap(),
            "--key",
            "cli-e2e-1",
            "--no-daemon",
            "--json",
        ])
        .output()
        .expect("invoke compiled frob binary");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(0),
        "frob wm audit-physics failed: stdout={stdout} stderr={stderr}"
    );
    assert!(stdout.contains("\"scenario_count\":12"), "stdout={stdout}");
    assert!(
        stdout.contains("\"execution_authorized\":false"),
        "stdout={stdout}"
    );

    // 2. Live `frob weights inspect --help --json` proves CLI grammar locates registered weights verbs.
    let help_out = Command::new(bin)
        .args(["weights", "inspect", "--help", "--json"])
        .output()
        .expect("invoke frob weights inspect --help");
    let help_stdout = String::from_utf8_lossy(&help_out.stdout);
    assert_eq!(
        help_out.status.code(),
        Some(0),
        "help failed: {help_stdout}"
    );
    assert!(
        help_stdout.contains("frob.weights.inspect.in/1"),
        "help_stdout={help_stdout}"
    );

    // 3. Live `frob weights eval --help --json` and `frob wm head-refine --help --json`.
    for path in [&["weights", "eval"][..], &["wm", "head-refine"][..]] {
        let mut args = path.to_vec();
        args.extend(["--help", "--json"]);
        let res = Command::new(bin)
            .args(&args)
            .output()
            .expect("invoke frob --help");
        assert_eq!(
            res.status.code(),
            Some(0),
            "help failed for {path:?}: {}",
            String::from_utf8_lossy(&res.stdout)
        );
    }
}
