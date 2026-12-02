#![forbid(unsafe_code)]

//! Workspace contract conformance suite for `frob-ground` (`N30a-01`, `N34-08`, L-6, L-7).

use std::fs;
use std::path::PathBuf;

use frob_core::evidence::EvidenceClass;
use frob_core::testkit::l6_l7::{assert_no_bare_float, public_signatures};
use frob_ground::{GROUND_DECISION_IDS, GroundResult};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn repo_root() -> PathBuf {
    crate_dir()
        .parent()
        .expect("crates dir")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

#[test]
fn l6_public_signatures_have_no_bare_float() {
    let sigs = public_signatures(crate_dir().join("src"));
    assert_no_bare_float(&sigs, include_str!("../contract.toml"));
}

#[test]
fn ten_ground_adrs_exist_with_required_sections() {
    let root = repo_root();
    assert_eq!(GROUND_DECISION_IDS.len(), 10);
    for id in GROUND_DECISION_IDS {
        let path = root.join(format!("docs/adr/{id}.md"));
        let body = fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing ADR `{}`: {e}", path.display()));
        for heading in [
            "## Decision",
            "## Reason",
            "## Alternative excluded",
            "## Enforced by",
        ] {
            assert!(
                body.contains(heading),
                "{id} missing required heading `{heading}`"
            );
        }
    }
}

#[test]
fn ground_result_always_estimated() {
    let res = GroundResult::estimated((), &[]);
    assert_eq!(res.class(), EvidenceClass::Estimated);
}
