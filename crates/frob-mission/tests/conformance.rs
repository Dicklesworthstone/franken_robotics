//! Contract conformance tests for `frob-mission` (`N25a-01`).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Table, Value};

fn extract_feature_tiers(contract_toml: &str) -> BTreeMap<String, String> {
    let table = toml::parse(contract_toml.as_bytes()).expect("parse contract.toml");
    let mut tiers = BTreeMap::new();
    let Some(feats) = table.get("features").and_then(Value::as_table) else {
        return tiers;
    };
    for (name, sp) in feats.iter() {
        let row = sp.value.as_table().unwrap_or_else(|| {
            panic!("feature `{name}` must be a table");
        });
        let tier = row.get("tier").and_then(Value::as_str).unwrap_or_else(|| {
            panic!("feature `{name}` missing `tier`");
        });
        tiers.insert(name.clone(), tier.to_owned());
    }
    tiers
}

fn validate_manifest_against_contract(cargo_toml: &str, contract_toml: &str) -> Result<(), String> {
    let cargo =
        toml::parse(cargo_toml.as_bytes()).map_err(|e| format!("Cargo.toml parse error: {e}"))?;
    let tiers = extract_feature_tiers(contract_toml);

    let feats: &Table = match cargo.get("features").and_then(Value::as_table) {
        Some(t) => t,
        None => return Err("Cargo.toml missing `[features]` table".to_owned()),
    };

    let mut manifest_non_default = BTreeSet::new();
    for (fname, _) in feats.iter() {
        if fname == "default" {
            continue;
        }
        manifest_non_default.insert(fname.clone());
        if !tiers.contains_key(fname) {
            return Err(format!(
                "manifest feature `{fname}` has no row in contract.toml `[features]`"
            ));
        }
    }

    for contract_feat in tiers.keys() {
        if !manifest_non_default.contains(contract_feat) {
            return Err(format!(
                "contract.toml feature `{contract_feat}` is absent from Cargo.toml `[features]`"
            ));
        }
    }

    if let Some(def_list) = feats.get("default").and_then(Value::as_array) {
        for item in def_list {
            let Some(feat_name) = item.value.as_str() else {
                return Err("non-string entry in `[features].default`".to_owned());
            };
            let tier = tiers.get(feat_name).ok_or_else(|| {
                format!("default feature `{feat_name}` missing from contract.toml `[features]`")
            })?;
            if tier == "F" || tier == "M" {
                return Err(format!(
                    "default feature `{feat_name}` has forbidden non-Solid tier `{tier}`"
                ));
            }
        }
    }

    Ok(())
}

#[test]
fn default_features_are_solid_only() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cargo_toml = fs::read_to_string(crate_dir.join("Cargo.toml")).expect("read Cargo.toml");
    let contract_toml =
        fs::read_to_string(crate_dir.join("contract.toml")).expect("read contract.toml");

    assert_eq!(
        validate_manifest_against_contract(&cargo_toml, &contract_toml),
        Ok(())
    );

    let tiers = extract_feature_tiers(&contract_toml);
    assert!(
        tiers.values().any(|t| t == "F") && tiers.values().any(|t| t == "M"),
        "frob-mission must declare both Frontier and Moonshot gated features"
    );

    // Negative control 1: putting `frontier-region` into `default` must fail.
    let bad_default = cargo_toml.replacen("default = []", "default = [\"frontier-region\"]", 1);
    assert_ne!(bad_default, cargo_toml);
    let err_default = validate_manifest_against_contract(&bad_default, &contract_toml)
        .expect_err("frontier-region in default must be rejected");
    assert!(
        err_default.contains("frontier-region") && err_default.contains("non-Solid tier"),
        "unexpected error: {err_default}"
    );

    // Negative control 2: manifest feature lacking a contract.toml row must fail.
    let bad_missing_row = cargo_toml.replacen(
        "[features]\ndefault = []",
        "[features]\ndefault = []\nundocumented-feat = []",
        1,
    );
    assert_ne!(bad_missing_row, cargo_toml);
    let err_missing = validate_manifest_against_contract(&bad_missing_row, &contract_toml)
        .expect_err("feature without contract row must be rejected");
    assert!(
        err_missing.contains("undocumented-feat"),
        "unexpected error: {err_missing}"
    );
}

#[test]
fn contract_lists_eleven_invariants() {
    let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let contract_md = fs::read_to_string(crate_dir.join("CONTRACT.md")).expect("read CONTRACT.md");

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

    for n in 1..=11 {
        let tag = format!("INV-AUGUR-{n:02}");
        assert!(
            contract_md.contains(&tag),
            "CONTRACT.md missing invariant `{tag}`"
        );
    }
}
