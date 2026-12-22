#![forbid(unsafe_code)]

//! Contract and structural conformance checks for `frob-scene` (`N19b-01`, `N34-08`, `N38b-04`).

use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Value};

#[test]
fn contract_files_exist_and_match_layer_map() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    let contract_md = fs::read_to_string(manifest_dir.join("CONTRACT.md"))
        .expect("crates/frob-scene/CONTRACT.md must exist");
    for heading in [
        "## Purpose",
        "## Inputs",
        "## Outputs",
        "## Invariants",
        "## Refusals",
        "## Determinism class",
        "## Evidence class of outputs",
        "## Validity domain",
        "## Oracles",
        "## Known gaps",
    ] {
        assert!(
            contract_md.contains(heading),
            "CONTRACT.md missing required section `{heading}`"
        );
    }

    // Acceptance criterion 7: CONTRACT.md records layout, range rule, bound formula, and worst case.
    for required_term in [
        "1,160",
        "OutOfStatedRange",
        "ε_chart + ε_tri + Δq/2",
        "17.3205",
    ] {
        assert!(
            contract_md.contains(required_term),
            "CONTRACT.md must document `{required_term}` (N19b-01)"
        );
    }

    let contract_toml_bytes = fs::read(manifest_dir.join("contract.toml"))
        .expect("crates/frob-scene/contract.toml must exist");
    let root = toml::parse(&contract_toml_bytes).expect("contract.toml must parse strictly");
    let crate_tbl = root
        .get("crate")
        .and_then(Value::as_table)
        .expect("[crate] table must exist");
    assert_eq!(
        crate_tbl.get("name").and_then(Value::as_str),
        Some("frob-scene")
    );
    assert_eq!(crate_tbl.get("layer").and_then(Value::as_int), Some(2));
    assert_eq!(crate_tbl.get("rank").and_then(Value::as_int), Some(5));
    assert_eq!(
        crate_tbl.get("plane").and_then(Value::as_str),
        Some("compute")
    );
    assert_eq!(
        crate_tbl.get("determinism").and_then(Value::as_str),
        Some("D1")
    );
    assert_eq!(
        crate_tbl.get("evidence").and_then(Value::as_str),
        Some("Tested")
    );

    let features_tbl = root
        .get("features")
        .and_then(Value::as_table)
        .expect("[features] table must exist");
    for feat in ["conformance", "planted"] {
        let f_tbl = features_tbl
            .get(feat)
            .and_then(Value::as_table)
            .unwrap_or_else(|| panic!("contract.toml missing feature `{feat}`"));
        assert_eq!(
            f_tbl.get("tier").and_then(Value::as_str),
            Some("S"),
            "feature `{feat}` must have tier S"
        );
        assert_eq!(
            f_tbl.get("dev_only").and_then(Value::as_bool),
            Some(true),
            "feature `{feat}` must be dev_only = true"
        );
    }

    let planted_rs = fs::read_to_string(manifest_dir.join("src/planted.rs"))
        .expect("crates/frob-scene/src/planted.rs must exist");
    for defect in [
        "halve-bound",
        "clamp-on-encode",
        "reverse-interp-order",
        "ignore-neighbour-brick",
    ] {
        assert!(
            planted_rs.contains(&format!("\"{defect}\"")),
            "src/planted.rs missing defect `{defect}`"
        );
    }

    // Verify N38b-04 release-profile mutation guard exists in src/lib.rs.
    let lib_rs = fs::read_to_string(manifest_dir.join("src/lib.rs"))
        .expect("crates/frob-scene/src/lib.rs must exist");
    assert!(
        lib_rs.contains("not(debug_assertions)") && lib_rs.contains("compile_error!"),
        "src/lib.rs must carry the N38b-04 release-profile compile_error! guard for `conformance`"
    );
}
