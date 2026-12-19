//! Crate-level conformance checks for `frob-lemma` (`BD-133`, `N34-08` rule 3).
//!
//! Verifies `CONTRACT.md` required sections, `contract.toml` strict-TOML schema and
//! manifest metadata parity, producer/auditor independence (no `frob-cert` dependency),
//! and `D0` determinism of the producer-side bundle writer.

#![deny(unsafe_code)]

use frob_core::evidence::EvidenceClass;
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_core::registry::refusals::RefusalRegistry;
use frob_core::registry::toml::{self, Fields};
use frob_lemma::bundle::mission::{
    FarkasBundleInput, FarkasContext, FarkasRhs, ForceAuthority, write_farkas_bundle,
};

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

fn normalize_heading(heading: &str) -> String {
    let trimmed = heading.trim();
    let stripped = match trimmed.split_once(". ") {
        Some((prefix, rest))
            if !prefix.is_empty() && prefix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            rest.trim()
        }
        _ => trimmed,
    };
    stripped.to_ascii_lowercase()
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

fn is_dependency_table_header(head: &str) -> bool {
    if !is_toml_table_header(head) || head.starts_with("[[") {
        return false;
    }
    let inner = &head[1..head.len() - 1];
    inner == "dependencies"
        || inner == "dev-dependencies"
        || inner == "build-dependencies"
        || inner.starts_with("dependencies.")
        || inner.starts_with("dev-dependencies.")
        || inner.starts_with("build-dependencies.")
        || inner.ends_with(".dependencies")
        || inner.ends_with(".dev-dependencies")
        || inner.ends_with(".build-dependencies")
        || inner.contains(".dependencies.")
        || inner.contains(".dev-dependencies.")
        || inner.contains(".build-dependencies.")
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
fn contract_md_has_all_ten_non_empty_sections() {
    let mut sections: Vec<(String, String)> = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in CONTRACT_MD.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            if let Some(prev) = current.take() {
                sections.push(prev);
            }
            current = Some((normalize_heading(heading), String::new()));
        } else if let Some((_, ref mut body)) = current {
            body.push_str(line);
            body.push('\n');
        }
    }
    if let Some(prev) = current {
        sections.push(prev);
    }

    for &req in REQUIRED_SECTIONS {
        let needle = req.to_ascii_lowercase();
        let found = sections
            .iter()
            .find(|(h, _)| *h == needle)
            .unwrap_or_else(|| panic!("CONTRACT.md missing required section `## {req}`"));
        assert!(
            !found.1.trim().is_empty(),
            "CONTRACT.md section `## {req}` must be non-empty"
        );
    }
}

#[test]
fn contract_toml_matches_manifest_and_forbids_cert_dependency() {
    let reg = RefusalRegistry::load().expect("embedded refusals.toml loads");
    let root = toml::parse(CONTRACT_TOML.as_bytes()).expect("contract.toml parses strictly");
    let mut top = Fields::new(root, "contract.toml");

    let mut c = Fields::new(top.require_table("crate").unwrap(), "crate");
    assert_eq!(c.require_str("name").unwrap(), "frob-lemma");
    let layer = c.require_int("layer").unwrap();
    let rank = c.require_int("rank").unwrap();
    assert_eq!(layer, 6);
    assert_eq!(rank, 3);
    assert_eq!(c.require_str("plane").unwrap(), "decision");
    assert_eq!(c.require_str("determinism").unwrap(), "D0");
    assert_eq!(c.require_str("evidence").unwrap(), "Estimated");
    let gates = c.require_array("gates").unwrap();
    assert!(gates.is_empty());
    let refs = c.require_array("refusals").unwrap();
    for sp in refs {
        let code = sp.value.as_str().expect("refusal code must be a string");
        reg.lookup(code, "frob-lemma/contract.toml")
            .unwrap_or_else(|e| panic!("unknown refusal `{code}`: {e}"));
    }
    c.finish().unwrap();

    let mut budgets = Fields::new(top.require_table("budgets").unwrap(), "budgets");
    assert!(budgets.require_int("wall_ms").unwrap() > 0);
    assert!(budgets.require_int("memory_mib").unwrap() > 0);
    budgets.finish().unwrap();

    let mut safe = Fields::new(top.require_table("safe_mode").unwrap(), "safe_mode");
    assert_eq!(safe.require_str("on_budget").unwrap(), "reference-path");
    assert_eq!(
        safe.require_str("on_calibration").unwrap(),
        "reference-path"
    );
    safe.finish().unwrap();

    // `[api.float_ok]`: every exempted public float signature states why (L-6).
    let mut api = Fields::new(top.require_table("api").unwrap(), "api");
    let mut float_ok = Fields::new(api.require_table("float_ok").unwrap(), "api.float_ok");
    let reason = float_ok.require_str("bundle::sos").unwrap();
    assert!(
        !reason.trim().is_empty(),
        "`[api.float_ok].\"bundle::sos\"` needs a reason"
    );
    float_ok.finish().unwrap();
    api.finish().unwrap();
    top.finish().unwrap();

    let meta_src = extract_toml_section(CARGO_TOML, "[package.metadata.frob]");
    let meta_tbl = toml::parse(meta_src.as_bytes()).expect("[package.metadata.frob] parses");
    let mut meta = Fields::new(meta_tbl, "package.metadata.frob");
    assert_eq!(meta.require_int("layer").unwrap(), layer);
    assert_eq!(meta.require_int("rank").unwrap(), rank);
    meta.finish().unwrap();

    let mut in_dep_section = false;
    let mut current_dep_header = "";
    let mut array_depth = 0i32;
    for line in CARGO_TOML.lines() {
        let code = strip_toml_comment(line).trim();
        if array_depth == 0 && is_toml_table_header(code) {
            in_dep_section = is_dependency_table_header(code);
            current_dep_header = code;
            if in_dep_section {
                assert!(
                    !code.contains("frob-cert") && !code.contains("frob_cert"),
                    "frob-lemma must stay independent of the offline auditor (found table header {code})"
                );
            }
            continue;
        }
        if in_dep_section {
            assert!(
                !code.contains("frob-cert") && !code.contains("frob_cert"),
                "frob-lemma must stay independent of the offline auditor (found in {current_dep_header}: {code})"
            );
        }
        update_array_bracket_depth(code, &mut array_depth);
    }
}

#[test]
fn farkas_bundle_writer_is_d0_deterministic() {
    let ports = OrderedPorts::new(
        ["++", "+-", "-+", "--"]
            .into_iter()
            .map(|name| PortId::new(name).unwrap())
            .collect(),
    )
    .unwrap();
    let input = FarkasBundleInput {
        context: FarkasContext {
            model: "conformance:farkas-fixed".to_owned(),
            ports,
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        matrix: vec![
            [1, 1, 1, 1].into_iter().map(Ratio::from_int).collect(),
            [1, 1, -1, -1].into_iter().map(Ratio::from_int).collect(),
            [1, -1, 1, -1].into_iter().map(Ratio::from_int).collect(),
        ],
        capacities_newton: [160; 4].into_iter().map(Ratio::from_int).collect(),
        force_floors_newton: [0; 4].into_iter().map(Ratio::from_int).collect(),
        multipliers: vec![
            Ratio::zero(),
            Ratio::new(1, 2).unwrap(),
            Ratio::new(1, 2).unwrap(),
        ],
        rhs: FarkasRhs::Fixed {
            rhs_newton: [400, 180, 150].into_iter().map(Ratio::from_int).collect(),
        },
    };

    let first = write_farkas_bundle(&input).expect("first write succeeds");
    let second = write_farkas_bundle(&input).expect("second write succeeds");
    assert!(!first.bundle_bytes.is_empty());
    assert!(!first.query_bytes.is_empty());
    assert_eq!(first.bundle_bytes, second.bundle_bytes);
    assert_eq!(first.query_bytes, second.query_bytes);
    assert_eq!(first.bundle_digest, second.bundle_digest);
    assert_eq!(first.query_digest, second.query_digest);
    assert_eq!(first.merkle_root, second.merkle_root);
}
