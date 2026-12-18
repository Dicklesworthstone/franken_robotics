#![forbid(unsafe_code)]

//! Contract conformance suite for the standalone `derive/frob-derive` annex workspace
//! (`BD-019`, `RCB-05B`, `N34-08`, `contract.no-conformance-test`).

use std::fs;
use std::path::PathBuf;

use frob_core::auth::NoAuthorization;
use frob_core::registry::toml::{self, Value};
use frob_derive::{
    NC0414_EXPECTED_STRICT_BITS, NC0414_PLANTED_CONTRACTED_BITS, derive_k_cay_step,
    evaluate_contraction_probe,
};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

#[test]
fn contract_markdown_and_toml_match_annex_invariants() {
    let md = fs::read_to_string(crate_dir().join("CONTRACT.md")).expect("read CONTRACT.md");
    let mut h2 = Vec::new();
    let mut current_section: Option<String> = None;
    let mut body_nonempty = false;

    for line in md.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            if let Some(prev) = current_section.replace(title.trim().to_owned()) {
                assert!(
                    body_nonempty,
                    "CONTRACT.md section `{prev}` must not be empty"
                );
            }
            h2.push(title.trim().to_owned());
            body_nonempty = false;
        } else if current_section.is_some() && !line.trim().is_empty() {
            body_nonempty = true;
        }
    }
    if let Some(last) = current_section {
        assert!(
            body_nonempty,
            "CONTRACT.md section `{last}` must not be empty"
        );
    }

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

    let toml_raw =
        fs::read_to_string(crate_dir().join("contract.toml")).expect("read contract.toml");
    let doc = toml::parse(toml_raw.as_bytes())
        .expect("parse contract.toml via frob_core::registry::toml");

    let crate_tbl = match doc.get("crate") {
        Some(Value::Table(t)) => t,
        other => panic!("expected [crate] table in contract.toml, got {other:?}"),
    };
    assert_eq!(
        crate_tbl.get("name"),
        Some(&Value::Str("frob-derive".to_owned()))
    );
    assert_eq!(
        crate_tbl.get("layer"),
        Some(&Value::Str("annex".to_owned()))
    );
    assert_eq!(crate_tbl.get("rank"), Some(&Value::Int(3)));
    assert_eq!(
        crate_tbl.get("plane"),
        Some(&Value::Str("compute".to_owned()))
    );
    assert_eq!(
        crate_tbl.get("determinism"),
        Some(&Value::Str("D0".to_owned()))
    );
    assert_eq!(
        crate_tbl.get("evidence"),
        Some(&Value::Str("Tested".to_owned()))
    );

    let float_ok = match doc.get("api").and_then(|v| match v {
        Value::Table(api) => api.get("float_ok"),
        _ => None,
    }) {
        Some(Value::Table(t)) => t,
        other => panic!("expected [api.float_ok] table in contract.toml, got {other:?}"),
    };
    match float_ok.get("codegen") {
        Some(Value::Str(reason)) => assert!(!reason.trim().is_empty()),
        other => panic!("expected non-empty [api.float_ok].codegen reason, got {other:?}"),
    }
}

#[test]
fn d0_codegen_no_authorization_and_nc0414_contract_hold() {
    let art1 = derive_k_cay_step().expect("derive K-cay-step (pass 1)");
    let art2 = derive_k_cay_step().expect("derive K-cay-step (pass 2)");
    assert_eq!(art1.kir_digest, art2.kir_digest);
    assert_eq!(art1.rust_digest, art2.rust_digest);
    assert_eq!(art1.dialect_digest, art2.dialect_digest);
    assert_eq!(art1.no_auth, NoAuthorization::VALUE);
    assert!(art1.cuda_lint_clean && art1.metal_lint_clean);
    assert!(
        art1.rust_source
            .lines()
            .next()
            .is_some_and(|line| line.contains("@generated"))
    );

    let strict = evaluate_contraction_probe(false);
    assert!(strict.strict_parity_ok);
    assert_eq!(strict.observed_bits, NC0414_EXPECTED_STRICT_BITS);

    let contracted = evaluate_contraction_probe(true);
    assert!(!contracted.strict_parity_ok);
    assert_eq!(contracted.observed_bits, NC0414_PLANTED_CONTRACTED_BITS);
}
