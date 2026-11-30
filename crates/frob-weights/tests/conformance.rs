//! Crate contract conformance test for `frob-weights` (required by `xtask check-contracts`).

use std::fs;
use std::path::PathBuf;

#[test]
fn contract_files_present_and_well_formed() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let md = fs::read_to_string(dir.join("CONTRACT.md")).expect("CONTRACT.md must exist");
    let toml = fs::read_to_string(dir.join("contract.toml")).expect("contract.toml must exist");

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
        assert!(md.contains(heading), "CONTRACT.md missing `{heading}`");
    }
    assert!(toml.contains("name = \"frob-weights\""));
    assert!(toml.contains("layer = 4"));
    assert!(toml.contains("rank = 8"));
    for code in 503..=510 {
        let needle = format!("FROB-REF-{code}");
        assert!(toml.contains(&needle), "contract.toml missing {needle}");
    }
}
