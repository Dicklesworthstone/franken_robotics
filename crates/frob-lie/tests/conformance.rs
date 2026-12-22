#![forbid(unsafe_code)]

//! Contract and structural conformance checks for `frob-lie` (`BD-010`, `N34-08`, `N38b-04`).

use std::fs;
use std::path::Path;

#[path = "support/representation.rs"]
mod representation;

use frob_core::registry::toml::{self, Value};

#[test]
fn contract_files_exist_and_match_layer_map() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    let contract_md = fs::read_to_string(manifest_dir.join("CONTRACT.md"))
        .expect("crates/frob-lie/CONTRACT.md must exist");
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

    let contract_toml_bytes = fs::read(manifest_dir.join("contract.toml"))
        .expect("crates/frob-lie/contract.toml must exist");
    let root = toml::parse(&contract_toml_bytes).expect("contract.toml must parse strictly");
    let crate_tbl = root
        .get("crate")
        .and_then(Value::as_table)
        .expect("[crate] table must exist");
    assert_eq!(
        crate_tbl.get("name").and_then(Value::as_str),
        Some("frob-lie")
    );
    assert_eq!(crate_tbl.get("layer").and_then(Value::as_int), Some(1));
    assert_eq!(crate_tbl.get("rank").and_then(Value::as_int), Some(1));
    assert_eq!(
        crate_tbl.get("plane").and_then(Value::as_str),
        Some("compute")
    );
    assert_eq!(
        crate_tbl.get("determinism").and_then(Value::as_str),
        Some("D2")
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
    }

    // Verify planted defect catalog declares the core BD-010 defects (RC2-43).
    let planted_rs = fs::read_to_string(manifest_dir.join("src/planted.rs"))
        .expect("crates/frob-lie/src/planted.rs must exist");
    for defect in [
        "twist-swap",
        "ad-inverse",
        "bracket-swap",
        "coadjoint-inverse",
    ] {
        assert!(
            planted_rs.contains(&format!("\"{defect}\"")),
            "src/planted.rs missing defect `{defect}`"
        );
    }

    // Verify N38b-04 release-profile mutation guard exists in src/lib.rs.
    let lib_rs = fs::read_to_string(manifest_dir.join("src/lib.rs"))
        .expect("crates/frob-lie/src/lib.rs must exist");
    assert!(
        lib_rs.contains("not(debug_assertions)") && lib_rs.contains("compile_error!"),
        "src/lib.rs must carry the N38b-04 release-profile compile_error! guard for `conformance`"
    );
}

#[test]
fn capture_tool_depends_on_fs_ga_and_not_frob_lie() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let capture_manifest = repo_root.join("tools/oracle/marrow_fsga_capture/Cargo.toml");
    let bytes = fs::read(&capture_manifest)
        .unwrap_or_else(|e| panic!("failed reading {}: {e}", capture_manifest.display()));
    let root = toml::parse(&bytes).expect("capture tool Cargo.toml must parse strictly");
    let deps = root
        .get("dependencies")
        .and_then(Value::as_table)
        .expect("[dependencies] table must exist in marrow_fsga_capture/Cargo.toml");
    assert!(
        deps.contains_key("fs-ga"),
        "capture tool must depend directly on fs-ga"
    );
    // Verify capture tool has no frob-lie dependency in any dependency table.
    for section in ["dependencies", "dev-dependencies", "build-dependencies"] {
        if let Some(tbl) = root.get(section).and_then(Value::as_table) {
            assert!(
                !tbl.contains_key("frob-lie"),
                "capture tool [{section}] must NEVER depend on frob-lie (INV-GAUNT-01)"
            );
        }
    }
}

#[cfg(feature = "planted")]
#[test]
fn planted_catalog_resolves_bd010_controls_and_aliases() {
    for (name, canonical) in [
        ("twist-swap", "twist-swap"),
        ("ad-inverse", "ad-inverse"),
        ("bracket-swap", "bracket-swap"),
        ("coadjoint-inverse", "coadjoint-inverse"),
        ("nc-0454", "ad-inverse"),
        ("nc-0458", "coadjoint-inverse"),
        ("nc-0460", "twist-swap"),
        ("nc-0461", "bracket-swap"),
    ] {
        assert_eq!(
            frob_lie::planted::CATALOG.resolve(name),
            Some(canonical),
            "frob_lie::planted::CATALOG must resolve `{name}` -> `{canonical}`"
        );
    }
}

#[test]
fn no_private_vector_types_in_src() {
    representation::assert_host_storage();
}
