//! Safety chapter refusal-code registry tests (`N37-REF`, §37.12, Appendix O.7–O.8).
//!
//! Operates directly against the real embedded `registries/refusals.toml` and
//! `registries/refusal_allocations.toml` (zero mocks, zero deletions).

use std::collections::BTreeMap;

use frob_core::refusal::{RefusalCode, RetryPolicy};
use frob_core::registry::refusal_allocations::{
    AllocationError, AllocationLedger, render_refusals_markdown, run_cross_chapter_checks,
};
use frob_core::registry::refusals::{
    DueSiteError, EMBEDDED_REFUSALS_TOML, Milestone, RaisingSiteRecord, RefusalRegistry,
    RefusalRegistryError, render_refusal_code_enum,
};

const EMBEDDED_REFUSALS_MD: &str = include_str!("../../../docs/generated/refusals.md");

/// The eight safety refusal rows owned by `N37-REF` (§37.12), in code order.
const SAFE_ROWS: &[(&str, RefusalCode, u8, RetryPolicy)] = &[
    (
        "FROB-REF-731",
        RefusalCode::FrobRef731,
        5,
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-733",
        RefusalCode::FrobRef733,
        5,
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-734",
        RefusalCode::FrobRef734,
        5,
        RetryPolicy::Never,
    ),
    (
        "FROB-REF-816",
        RefusalCode::FrobRef816,
        3,
        RetryPolicy::Never,
    ),
    (
        "FROB-REF-819",
        RefusalCode::FrobRef819,
        3,
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-825",
        RefusalCode::FrobRef825,
        3,
        RetryPolicy::AfterChange,
    ),
    (
        "FROB-REF-828",
        RefusalCode::FrobRef828,
        3,
        RetryPolicy::Never,
    ),
    (
        "FROB-REF-832",
        RefusalCode::FrobRef832,
        3,
        RetryPolicy::AfterChange,
    ),
];

/// Layer-disambiguation table for D4/unrecorded arm refusals (`N37-REF` step 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct D4LayerRule {
    site: &'static str,
    condition: &'static str,
    code: u16,
}

const CANONICAL_D4_LAYER_TABLE: &[D4LayerRule] = &[
    D4LayerRule {
        site: "eval.compare:pairing::admit",
        condition: "d4-arm",
        code: 542,
    },
    D4LayerRule {
        site: "eval.compare:licence::check",
        condition: "unrecorded-arm",
        code: 561,
    },
    D4LayerRule {
        site: "arena:study::admit",
        condition: "d4-or-unrecorded-arm",
        code: 533,
    },
    D4LayerRule {
        site: "numerics:licence::check",
        condition: "d4-or-unrecorded-arm",
        code: 561,
    },
    D4LayerRule {
        site: "evidence:promotion",
        condition: "stored-d4-or-unrecorded",
        code: 825,
    },
    D4LayerRule {
        site: "evidence:qualification",
        condition: "stored-d4-or-unrecorded",
        code: 825,
    },
    D4LayerRule {
        site: "evidence:certificate",
        condition: "stored-d4-or-unrecorded",
        code: 825,
    },
    D4LayerRule {
        site: "evidence:build-packet",
        condition: "stored-d4-or-unrecorded",
        code: 825,
    },
    D4LayerRule {
        site: "study.compare:evidence-boundary",
        condition: "stored-study-d4-or-unrecorded",
        code: 825,
    },
];

fn verify_d4_layer_table(table: &[D4LayerRule]) -> Result<(), String> {
    let find = |site: &str, cond: &str| -> Result<u16, String> {
        table
            .iter()
            .find(|r| r.site == site && r.condition == cond)
            .map(|r| r.code)
            .ok_or_else(|| format!("missing layer rule ({site}, {cond})"))
    };
    let expected = [
        ("eval.compare:pairing::admit", "d4-arm", 542u16),
        ("eval.compare:licence::check", "unrecorded-arm", 561u16),
        ("arena:study::admit", "d4-or-unrecorded-arm", 533u16),
        ("numerics:licence::check", "d4-or-unrecorded-arm", 561u16),
        ("evidence:promotion", "stored-d4-or-unrecorded", 825u16),
        ("evidence:qualification", "stored-d4-or-unrecorded", 825u16),
        ("evidence:certificate", "stored-d4-or-unrecorded", 825u16),
        ("evidence:build-packet", "stored-d4-or-unrecorded", 825u16),
        (
            "study.compare:evidence-boundary",
            "stored-study-d4-or-unrecorded",
            825u16,
        ),
    ];
    for (site, cond, want) in expected {
        let got = find(site, cond)?;
        if got != want {
            return Err(format!(
                "layer mismatch for ({site}, {cond}): got FROB-REF-{got}, expected FROB-REF-{want}"
            ));
        }
    }
    Ok(())
}

#[test]
fn eight_rows_load() {
    let reg = RefusalRegistry::load().expect("embedded registries/refusals.toml must load");
    let ledger =
        AllocationLedger::load().expect("embedded registries/refusal_allocations.toml must load");

    let mut prev = 0u16;
    for &(code, variant, expected_exit, expected_retry) in SAFE_ROWS {
        let row = reg
            .lookup(code, "N37-REF eight_rows_load")
            .unwrap_or_else(|e| panic!("missing safety refusal row {code}: {e}"));
        assert_eq!(row.code, code);
        assert_eq!(row.defined_in, "§37.12");
        assert_eq!(row.exit, expected_exit, "{code} exit mismatch");
        assert_eq!(reg.exit_for(variant).unwrap(), expected_exit);
        assert_eq!(row.retry, expected_retry, "{code} retry mismatch");
        assert_eq!(RefusalCode::parse(code), Some(variant));
        assert!(row.number > prev, "safety rows must be strictly ascending");
        prev = row.number;
    }

    // Cross-chapter check passes and chapter 37 (N37-REF) has zero shortfall.
    let report =
        run_cross_chapter_checks(&reg, &ledger, None).expect("cross-chapter checks must pass");
    assert!(
        !report
            .pending_chapters
            .iter()
            .any(|(bead, _, _)| bead == "N37-REF"),
        "N37-REF must have zero pending printed codes once all 8 rows are loaded"
    );

    // Generated enum and Markdown printout remain byte-for-byte in sync.
    assert_eq!(
        include_str!("../src/refusal/code_gen.rs"),
        render_refusal_code_enum(&reg),
        "code_gen.rs must match render_refusal_code_enum byte-for-byte"
    );
    assert_eq!(
        EMBEDDED_REFUSALS_MD,
        render_refusals_markdown(&reg, &ledger),
        "docs/generated/refusals.md must match render_refusals_markdown byte-for-byte"
    );
}

#[test]
fn exit_family_rule_safe() {
    let reg = RefusalRegistry::load().expect("embedded refusals load");
    for &(code, _, want_exit, _) in SAFE_ROWS {
        let row = reg.lookup(code, "exit_family_rule_safe").unwrap();
        assert_eq!(
            reg.exit_rule().expected_exit(row.number).unwrap().0,
            want_exit
        );
    }

    // Negative control 1: 73x row (FROB-REF-734) planted with exit = 3 must fail.
    let start_734 = EMBEDDED_REFUSALS_TOML
        .find("code = \"FROB-REF-734\"")
        .expect("FROB-REF-734 present");
    let bad_734 = format!(
        "{}{}",
        &EMBEDDED_REFUSALS_TOML[..start_734],
        EMBEDDED_REFUSALS_TOML[start_734..].replacen("exit = 5", "exit = 3", 1)
    );
    assert!(matches!(
        RefusalRegistry::from_bytes(bad_734.as_bytes()),
        Err(RefusalRegistryError::ExitMismatch { ref row, observed: 3, expected: Some(5), .. })
            if row == "FROB-REF-734"
    ));

    // Negative control 2: 8xx safety row (FROB-REF-832) planted with exit = 5 must fail.
    let start_832 = EMBEDDED_REFUSALS_TOML
        .find("code = \"FROB-REF-832\"")
        .expect("FROB-REF-832 present");
    let bad_832 = format!(
        "{}{}",
        &EMBEDDED_REFUSALS_TOML[..start_832],
        EMBEDDED_REFUSALS_TOML[start_832..].replacen("exit = 3", "exit = 5", 1)
    );
    assert!(matches!(
        RefusalRegistry::from_bytes(bad_832.as_bytes()),
        Err(RefusalRegistryError::ExitMismatch { ref row, observed: 5, expected: Some(3), .. })
            if row == "FROB-REF-832"
    ));

    // Row 840 (ninth row, owned by qualification) loads with exit 5 under `exit_rule.capability`,
    // and a planted copy with exit 3 fails.
    let synth_840 = r#"schema = "frob.refusals/1"

[exit_rule]
"1xx" = 3
"2xx" = 3
"3xx" = 3
"4xx" = 3
"5xx" = 3
"6xx" = 6
"70x" = 4
"72x" = 5
"73x" = 5
"8xx" = 3
"9xx" = 9
conflict = []
integrity = []
capability = ["FROB-REF-840"]

[[refusal]]
code = "FROB-REF-840"
meaning = "Sealed confirmation world or run asked for in a discovery session before close"
defined_in = "§24.14"
exit = 5
retry = "after-change"
repairs = ["Close discovery and run qualification with qual:run scope"]
raised_by = ["BD-261"]
"#;
    let reg_840 = RefusalRegistry::from_bytes(synth_840.as_bytes())
        .expect("FROB-REF-840 with exit 5 under exit_rule.capability must load");
    assert_eq!(reg_840.lookup("FROB-REF-840", "840").unwrap().exit, 5);

    let bad_840 = synth_840.replacen("exit = 5", "exit = 3", 1);
    assert!(matches!(
        RefusalRegistry::from_bytes(bad_840.as_bytes()),
        Err(RefusalRegistryError::ExitMismatch { ref row, observed: 3, expected: Some(5), .. })
            if row == "FROB-REF-840"
    ));
}

#[test]
fn d4_arm_code_by_layer() {
    // Live registry symmetric neighbour edge between FROB-REF-561 and FROB-REF-825.
    let reg = RefusalRegistry::load().expect("embedded refusals load");
    let r561 = reg.lookup("FROB-REF-561", "d4 layer").unwrap();
    let r825 = reg.lookup("FROB-REF-825", "d4 layer").unwrap();
    assert!(
        r561.related.iter().any(|c| c == "FROB-REF-825"),
        "FROB-REF-561 must link FROB-REF-825"
    );
    assert!(
        r825.related.iter().any(|c| c == "FROB-REF-561"),
        "FROB-REF-825 must link FROB-REF-561"
    );

    // Canonical layer table passes.
    verify_d4_layer_table(CANONICAL_D4_LAYER_TABLE).expect("canonical D4 layer table is valid");

    // Plant 1: naming 561 for a D4 arm at eval.compare fails.
    let mut plant_d4_as_561 = CANONICAL_D4_LAYER_TABLE.to_vec();
    plant_d4_as_561[0].code = 561;
    assert!(verify_d4_layer_table(&plant_d4_as_561).is_err());

    // Plant 2: naming 542 for an unrecorded arm at eval.compare fails.
    let mut plant_unrec_as_542 = CANONICAL_D4_LAYER_TABLE.to_vec();
    plant_unrec_as_542[1].code = 542;
    assert!(verify_d4_layer_table(&plant_unrec_as_542).is_err());

    // Plant 3: naming 542 for a stored study's D4 arm at study.compare fails.
    let mut plant_study_as_542 = CANONICAL_D4_LAYER_TABLE.to_vec();
    plant_study_as_542[8].code = 542;
    assert!(verify_d4_layer_table(&plant_study_as_542).is_err());
}

#[test]
fn retired_730_absent_and_reserved() {
    let reg = RefusalRegistry::load().expect("embedded refusals load");
    assert!(
        reg.lookup("FROB-REF-730", "retired check").is_err(),
        "retired FROB-REF-730 must be absent from registries/refusals.toml"
    );
    assert!(
        RefusalCode::parse("FROB-REF-730").is_none(),
        "retired FROB-REF-730 must not exist in generated RefusalCode enum"
    );

    let ledger = AllocationLedger::load().expect("embedded allocation ledger loads");
    let ret = ledger
        .retired
        .iter()
        .find(|r| r.code == "FROB-REF-730")
        .expect("FROB-REF-730 must be reserved in retired table");
    assert_eq!(ret.replaced_by, "FROB-REF-840");

    // Negative control: reintroducing FROB-REF-730 into a copy of the registry must fail.
    let reintroduced = format!(
        "{EMBEDDED_REFUSALS_TOML}\n[[refusal]]\ncode = \"FROB-REF-730\"\nmeaning = \"planted retired code\"\ndefined_in = \"§37.12\"\nexit = 5\nretry = \"after-change\"\nrepairs = [\"none\"]\nraised_by = [\"N37-REF\"]\n"
    );
    let planted_reg = RefusalRegistry::from_bytes(reintroduced.as_bytes())
        .expect("parses before cross-chapter retired check");
    assert!(matches!(
        run_cross_chapter_checks(&planted_reg, &ledger, None),
        Err(AllocationError::RetiredCodeReused { ref code, .. }) if code == "FROB-REF-730"
    ));
}

#[test]
fn every_row_has_repairs_or_explicit_none() {
    let reg = RefusalRegistry::load().expect("embedded refusals load");
    reg.validate_row_metadata()
        .expect("all live rows carry non-empty repairs and raised_by");
    for &(code, _, _, _) in SAFE_ROWS {
        let row = reg.lookup(code, "repairs check").unwrap();
        assert!(
            row.repairs.len() >= 2,
            "{code} must carry ranked repairs (got {})",
            row.repairs.len()
        );
        assert!(row.repairs.iter().all(|r| !r.trim().is_empty()));
        assert!(!row.raised_by.is_empty(), "{code} must carry raised_by");
    }

    // Negative control: empty repairs on FROB-REF-734 fails metadata validation.
    let r734 = reg.lookup("FROB-REF-734", "plant").unwrap();
    let old = format!(
        "repairs = [{:?}, {:?}, {:?}]",
        r734.repairs[0], r734.repairs[1], r734.repairs[2]
    );
    let planted = EMBEDDED_REFUSALS_TOML.replace(&old, "repairs = []");
    assert_ne!(planted, EMBEDDED_REFUSALS_TOML);
    let bad = RefusalRegistry::from_bytes(planted.as_bytes()).expect("syntactically valid");
    assert!(matches!(
        bad.validate_row_metadata(),
        Err(RefusalRegistryError::EmptyRepairs { ref code }) if code == "FROB-REF-734"
    ));
}

#[test]
fn messages_are_templates_without_untrusted_text() {
    let reg = RefusalRegistry::load().expect("embedded refusals load");
    let forbidden_host_fragments = [
        "/Users/", "/home/", "/tmp/", "/var/", "C:\\", "file://", "%s",
    ];
    for &(code, _, _, _) in SAFE_ROWS {
        let row = reg.lookup(code, "template check").unwrap();
        for bad in forbidden_host_fragments {
            assert!(
                !row.meaning.contains(bad),
                "{code} meaning must not interpolate host path or format fragment `{bad}`"
            );
            for repair in &row.repairs {
                assert!(
                    !repair.contains(bad),
                    "{code} repair must not interpolate host path or format fragment `{bad}`"
                );
            }
        }
    }
}

#[test]
fn each_code_has_a_producing_test() {
    let reg = RefusalRegistry::load().expect("embedded refusals load");
    // Staged producer inventory per N37-REF Acceptance & Test plan:
    // M0: 816 (BD-005 auth.rs / cluster_weights.rs), 819 (N38b-07 claim_product_origin.rs).
    // M1: 734 (N37-11), 828 (N37-03), 832 (N37-05).
    // M3: 731 (BD-305), 733 (N37-18), 825 (N37-28).
    let mut sites: BTreeMap<String, RaisingSiteRecord> = BTreeMap::new();
    sites.insert(
        "FROB-REF-816".into(),
        RaisingSiteRecord::verified(Milestone::M0),
    );
    sites.insert(
        "FROB-REF-819".into(),
        RaisingSiteRecord::verified(Milestone::M0),
    );
    sites.insert(
        "FROB-REF-734".into(),
        RaisingSiteRecord::missing(Milestone::M1),
    );
    sites.insert(
        "FROB-REF-828".into(),
        RaisingSiteRecord::missing(Milestone::M1),
    );
    sites.insert(
        "FROB-REF-832".into(),
        RaisingSiteRecord::missing(Milestone::M1),
    );
    sites.insert(
        "FROB-REF-731".into(),
        RaisingSiteRecord::missing(Milestone::M3),
    );
    sites.insert(
        "FROB-REF-733".into(),
        RaisingSiteRecord::missing(Milestone::M3),
    );
    sites.insert(
        "FROB-REF-825".into(),
        RaisingSiteRecord::missing(Milestone::M3),
    );

    let report_m0 = reg.check_due_raising_sites(Milestone::M0, &sites).expect(
        "M0 raising-site check must pass with M0 producers verified and later ones pending",
    );
    assert_eq!(report_m0.verified, ["FROB-REF-816", "FROB-REF-819"]);
    assert_eq!(
        report_m0.pending_label("FROB-REF-734").as_deref(),
        Some("pending (M1)")
    );
    assert_eq!(
        report_m0.pending_label("FROB-REF-731").as_deref(),
        Some("pending (M3)")
    );

    // Negative control: a code due at M0 without a producing test must fail.
    let mut missing_m0 = sites.clone();
    missing_m0.insert(
        "FROB-REF-819".into(),
        RaisingSiteRecord::missing(Milestone::M0),
    );
    assert!(matches!(
        reg.check_due_raising_sites(Milestone::M0, &missing_m0),
        Err(DueSiteError::MissingRaisingTest { ref code, due: Milestone::M0, current: Milestone::M0 })
            if code == "FROB-REF-819"
    ));

    // Negative control: checking at M1 when M1 producers are still missing must fail.
    assert!(matches!(
        reg.check_due_raising_sites(Milestone::M1, &sites),
        Err(DueSiteError::MissingRaisingTest {
            due: Milestone::M1,
            current: Milestone::M1,
            ..
        })
    ));
}
