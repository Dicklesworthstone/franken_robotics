//! `NWSP-REF` refusal-registry tests (`FROB-REF-503`..`FROB-REF-510`, §48.1).

use std::fs;
use std::path::PathBuf;

use frob_core::json::{Limits, admit};
use frob_core::refusal::{RefusalCode, RetryPolicy};
use frob_core::registry::refusal_allocations::{AllocationInput, AllocationLedger, allocate_round};
use frob_core::registry::refusals::{
    EMBEDDED_REFUSALS_TOML, RefusalRegistry, RefusalRegistryError, render_refusal_code_enum,
};
use frob_core::registry::toml::{self, Fields};

const WSP_CODES: &[(&str, RefusalCode, &str)] = &[
    (
        "FROB-REF-503",
        RefusalCode::FrobRef503,
        "weight-digest-mismatch",
    ),
    (
        "FROB-REF-504",
        RefusalCode::FrobRef504,
        "patch-ulp-underflow",
    ),
    (
        "FROB-REF-505",
        RefusalCode::FrobRef505,
        "anchor-leakage-exceeded",
    ),
    (
        "FROB-REF-506",
        RefusalCode::FrobRef506,
        "patch-conflict-detected",
    ),
    (
        "FROB-REF-507",
        RefusalCode::FrobRef507,
        "dormancy-regime-unverified",
    ),
    (
        "FROB-REF-508",
        RefusalCode::FrobRef508,
        "trigger-cosmetic-overfit",
    ),
    (
        "FROB-REF-509",
        RefusalCode::FrobRef509,
        "symmetry-intertwiner-defect",
    ),
    (
        "FROB-REF-510",
        RefusalCode::FrobRef510,
        "wsp-backbone-banned-after-kill",
    ),
];

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/frob-core sits two levels below repo root")
        .to_path_buf()
}

fn wsp_fixtures_dir() -> PathBuf {
    repo_root().join("fixtures/refusals/wsp")
}

#[test]
fn rows_503_to_510_present_and_sorted() {
    let reg = RefusalRegistry::load().expect("embedded registries/refusals.toml loads");
    let mut prev_num = 0u16;
    for &(code_str, variant, _slug) in WSP_CODES {
        let row = reg.lookup(code_str, "NWSP-REF").expect(code_str);
        assert_eq!(row.code, code_str);
        assert_eq!(row.defined_in, "§48.1");
        assert_eq!(row.exit, 3, "{code_str} is family 5xx and must exit 3");
        assert_eq!(reg.exit_for(variant).unwrap(), 3);
        assert_eq!(row.retry, RetryPolicy::AfterChange);
        assert_eq!(RefusalCode::parse(code_str), Some(variant));
        assert!(row.number > prev_num, "codes must be strictly sorted");
        prev_num = row.number;
    }
    assert_eq!(
        include_str!("../src/refusal/code_gen.rs"),
        render_refusal_code_enum(&reg)
    );
}

#[test]
fn wsp_allocations_roundtrip_deterministic() {
    let reg = RefusalRegistry::load().expect("embedded refusals loads");
    let ledger = AllocationLedger::load().expect("embedded refusal_allocations loads");
    let input = AllocationInput::from_plan_and_ledger(&reg, &ledger);
    let r1 = allocate_round(&input).expect("first allocate_round passes");
    let r2 = allocate_round(&input).expect("second allocate_round passes");
    assert_eq!(r1, r2, "allocate_round must be deterministic D0");

    for &(code_str, _variant, slug) in WSP_CODES {
        let req = r1
            .by_slug(slug)
            .unwrap_or_else(|| panic!("missing allocation request `{slug}`"));
        assert_eq!(req.requested_by, "NWSP-REF");
        assert_eq!(req.assigned.as_deref(), Some(code_str));
    }
}

#[test]
fn wsp_repairs_ranked_and_raised_by_nonempty() {
    let reg = RefusalRegistry::load().expect("embedded registry loads");
    reg.validate_row_metadata()
        .expect("all rows carry non-empty repairs and raised_by");
    for &(code_str, variant, _slug) in WSP_CODES {
        let row = reg.row(variant).expect(code_str);
        assert!(
            row.repairs.len() >= 2,
            "{code_str} needs >= 2 ranked repairs"
        );
        assert!(row.repairs.iter().all(|r| !r.trim().is_empty()));
        assert!(
            !row.raised_by.is_empty(),
            "{code_str} needs non-empty raised_by"
        );
    }

    // Negative control: empty repairs array fails metadata validation.
    let r504 = reg.row(RefusalCode::FrobRef504).unwrap();
    let old_rep = format!(
        "repairs = [{:?}, {:?}, {:?}]",
        r504.repairs[0], r504.repairs[1], r504.repairs[2]
    );
    let empty_rep = EMBEDDED_REFUSALS_TOML.replace(&old_rep, "repairs = []");
    assert_ne!(empty_rep, EMBEDDED_REFUSALS_TOML);
    let bad = RefusalRegistry::from_bytes(empty_rep.as_bytes()).expect("parses syntactically");
    assert!(matches!(
        bad.validate_row_metadata(),
        Err(RefusalRegistryError::EmptyRepairs { ref code }) if code == "FROB-REF-504"
    ));
}

#[test]
fn wsp_family_exit_rule_rejects_wrong_exit() {
    // Negative control: planted FROB-REF-504 with exit = 4 violates 5xx -> exit 3.
    let marker = "code = \"FROB-REF-504\"";
    let start = EMBEDDED_REFUSALS_TOML
        .find(marker)
        .expect("FROB-REF-504 must exist");
    let tail = &EMBEDDED_REFUSALS_TOML[start..];
    let mutated_tail = tail.replacen("exit = 3", "exit = 4", 1);
    let planted = format!("{}{}", &EMBEDDED_REFUSALS_TOML[..start], mutated_tail);
    assert_ne!(planted, EMBEDDED_REFUSALS_TOML);
    assert!(matches!(
        RefusalRegistry::from_bytes(planted.as_bytes()),
        Err(RefusalRegistryError::ExitMismatch { ref row, observed: 4, .. }) if row == "FROB-REF-504"
    ));
}

#[test]
fn wsp_fixtures_exist_and_admit() {
    let dir = wsp_fixtures_dir();
    let reg = RefusalRegistry::load().expect("embedded registry loads");
    for &(code_str, _variant, slug) in WSP_CODES {
        let num = code_str.trim_start_matches("FROB-REF-");
        let sidecar_path = dir.join(format!("ref_{num}.sidecar.toml"));
        let sidecar_bytes = fs::read(&sidecar_path)
            .unwrap_or_else(|e| panic!("missing sidecar {}: {e}", sidecar_path.display()));
        let tbl = toml::parse(&sidecar_bytes).expect("sidecar parses");
        let mut f = Fields::new(tbl, "wsp-sidecar");
        let sc_code = f.require_str("code").unwrap();
        let sc_slug = f.require_str("slug").unwrap();
        let sc_fix = f.require_str("fixture").unwrap();
        let sc_ptr = f.require_str("pointer").unwrap();
        let sc_obs = f.require_str("observed").unwrap();
        let sc_req = f.require_str("required").unwrap();
        f.finish().unwrap();

        assert_eq!(sc_code, code_str);
        assert_eq!(sc_slug, slug);
        assert!(sc_ptr.starts_with('/'));
        assert!(!sc_obs.trim().is_empty());
        assert!(!sc_req.trim().is_empty());
        assert!(reg.lookup(&sc_code, "wsp-fixture").is_ok());

        let fix_bytes =
            fs::read(dir.join(&sc_fix)).unwrap_or_else(|e| panic!("missing fixture {sc_fix}: {e}"));
        admit(&fix_bytes, &Limits::default())
            .unwrap_or_else(|e| panic!("fixture {sc_fix} failed JSON admission: {e}"));
    }

    // Negative control: unknown refusal code FROB-REF-599 rejected by registry lookup.
    assert!(reg.lookup("FROB-REF-599", "negative-control").is_err());
}
