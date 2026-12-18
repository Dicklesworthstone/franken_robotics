#![forbid(unsafe_code)]

//! Contract conformance checks for `frob-design` (`RCB-07A`, `N34-08`).

use std::fs;
use std::path::PathBuf;

use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_complete() {
    let md = fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read CONTRACT.md");
    let h2: Vec<&str> = md
        .lines()
        .filter_map(|l| l.strip_prefix("## "))
        .map(str::trim)
        .collect();
    assert_eq!(
        h2,
        vec![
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
        ]
    );
}

#[test]
fn no_bare_f64_in_public_api() {
    let dir = crate_dir();
    let sigs = public_signatures(&dir);
    assert!(!sigs.is_empty());
    let contract_toml = fs::read_to_string(dir.join("contract.toml")).expect("read contract.toml");
    assert_no_bare_float(&sigs, &contract_toml);
}
