#![forbid(unsafe_code)]

//! Contract conformance & phylum taxonomy tests for `frob-phylum` (`RCB-08`, `N34-08`).

use std::fs;
use std::path::PathBuf;

use frob_core::qty::{Length, Mass};
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_model::threshold_cart_model;
use frob_phylum::{RobotPhylum, classify_robot_phylum};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_sections_l6_and_phylum_classification_pass() {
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
    let sigs = public_signatures(&crate_dir());
    let contract_toml =
        fs::read_to_string(crate_dir().join("contract.toml")).expect("read contract.toml");
    assert_no_bare_float(&sigs, &contract_toml);

    let cart = threshold_cart_model("cart-60", Length::new(0.060), Mass::new(8.5)).expect("cart");
    let rec = classify_robot_phylum(&cart);
    assert_eq!(rec.phylum, RobotPhylum::WheeledCart);
    assert_eq!(rec.canonical_tag, "wheeled-cart");
    assert_eq!(rec.actuated_joints, 2);
}
