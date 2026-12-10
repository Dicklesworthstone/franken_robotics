//! Crate-level conformance tests for `frob-worldmodel` (`UWM-01`, `ADR-WS-09`, `ADR-WM-01..05`).

use std::path::PathBuf;

use frob_core::registry::refusals::RefusalRegistry;
use frob_core::registry::toml::{self, Fields};

const CONTRACT_MD: &str = include_str!("../CONTRACT.md");
const CONTRACT_TOML: &str = include_str!("../contract.toml");
const CARGO_TOML: &str = include_str!("../Cargo.toml");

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
            .unwrap_or_else(|| panic!("CONTRACT.md missing `## {req}`"));
        assert!(!found.1.trim().is_empty(), "`## {req}` cannot be empty");
    }
    let oracles = &sections.iter().find(|(h, _)| *h == "Oracles").unwrap().1;
    assert!(oracles.contains("docs/testing/CONVENTIONS.md"));
}

fn is_toml_table_header(head: &str) -> bool {
    head.starts_with('[')
        && head.ends_with(']')
        && !head.contains('=')
        && !head.contains(',')
        && !head.starts_with("[\"")
        && !head.starts_with("['")
}

fn update_array_bracket_depth(code: &str, depth: &mut i32) {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for ch in code.chars() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            '[' => *depth += 1,
            ']' => *depth = (*depth - 1).max(0),
            _ => {}
        }
    }
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
            continue;
        }
        if in_single {
            if ch == '\'' {
                in_single = false;
            }
            continue;
        }
        match ch {
            '"' => in_double = true,
            '\'' => in_single = true,
            '#' => return &line[..idx],
            _ => {}
        }
    }
    line
}

fn extract_toml_section(src: &str, header: &str) -> String {
    let mut out = String::new();
    let mut in_section = false;
    let mut array_depth = 0i32;
    for line in src.lines() {
        let head = strip_toml_comment(line).trim();
        if array_depth == 0 && is_toml_table_header(head) {
            if head == header {
                in_section = true;
                continue;
            }
            if in_section {
                break;
            }
            continue;
        }
        if in_section {
            out.push_str(line);
            out.push('\n');
        }
        update_array_bracket_depth(head, &mut array_depth);
    }
    out
}

#[test]
fn contract_toml_validates_against_refusals_and_layer() {
    let reg = RefusalRegistry::load().expect("embedded refusals.toml loads");
    let root = toml::parse(CONTRACT_TOML.as_bytes()).expect("contract.toml parses");
    let mut top = Fields::new(root, "contract.toml");

    let mut c = Fields::new(top.require_table("crate").unwrap(), "crate");
    assert_eq!(c.require_str("name").unwrap(), "frob-worldmodel");
    let layer = c.require_int("layer").unwrap();
    let rank = c.require_int("rank").unwrap();
    assert_eq!(layer, 4);
    assert_eq!(rank, 9);
    assert_eq!(c.require_str("plane").unwrap(), "decision");
    assert_eq!(c.require_str("determinism").unwrap(), "D2");
    assert_eq!(c.require_str("evidence").unwrap(), "Tested");
    let gates = c.require_array("gates").unwrap();
    assert!(gates.is_empty());
    let refs = c.require_array("refusals").unwrap();
    assert_eq!(refs.len(), 9);
    for sp in refs {
        let code = sp.value.as_str().expect("refusal code string");
        reg.lookup(code, "frob-worldmodel/contract.toml")
            .unwrap_or_else(|e| panic!("unknown refusal `{code}`: {e}"));
    }
    c.finish().unwrap();

    let _ = top.require_table("budgets").unwrap();
    let _ = top.require_table("safe_mode").unwrap();
    let contract_features = top.require_table("features").unwrap();
    let _ = top.require_table("api").unwrap();
    top.finish().unwrap();

    let meta_src = extract_toml_section(CARGO_TOML, "[package.metadata.frob]");
    let meta_tbl = toml::parse(meta_src.as_bytes()).expect("[package.metadata.frob] parses");
    let mut meta = Fields::new(meta_tbl, "package.metadata.frob");
    assert_eq!(meta.require_int("layer").unwrap(), layer);
    assert_eq!(meta.require_int("rank").unwrap(), rank);
    meta.finish().unwrap();

    let cargo_features_src = extract_toml_section(CARGO_TOML, "[features]");
    assert!(
        !cargo_features_src.trim().is_empty(),
        "Cargo.toml must declare [features]"
    );
    let cargo_features =
        toml::parse(cargo_features_src.as_bytes()).expect("Cargo.toml [features] parses");
    for (fname, _) in cargo_features.iter() {
        if fname == "default" {
            continue;
        }
        assert!(
            contract_features.get(fname).is_some(),
            "Cargo.toml feature `{fname}` missing from contract.toml `[features]`"
        );
    }
    for (fname, entry) in contract_features.iter() {
        assert!(
            cargo_features.get(fname).is_some(),
            "contract.toml feature `{fname}` missing from Cargo.toml `[features]`"
        );
        let tier = entry
            .value
            .as_table()
            .and_then(|t| t.get("tier"))
            .and_then(toml::Value::as_str)
            .unwrap_or_else(|| panic!("contract.toml feature `{fname}` missing string `tier`"));
        assert!(
            matches!(tier, "S" | "F" | "M"),
            "contract.toml feature `{fname}` has unexpected tier `{tier}`"
        );
    }
}

#[test]
fn zero_python_linked_and_five_adrs_exist() {
    assert!(
        !CARGO_TOML.contains("pyo3"),
        "ADR-WM-01 forbids linking pyo3"
    );
    assert!(
        !CARGO_TOML.contains("python"),
        "ADR-WM-01 forbids linking Python"
    );

    let adr_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("docs/adr");
    for name in [
        "ADR-WM-01-two-track-airlock.md",
        "ADR-WM-02-license-and-manifest-gate.md",
        "ADR-WM-03-latent-cache-and-strides.md",
        "ADR-WM-04-parity-oracle-and-kill-rule.md",
        "ADR-WM-05-privacy-quarantine.md",
    ] {
        assert!(
            adr_dir.join(name).is_file(),
            "missing required ADR `{name}`"
        );
    }
}
