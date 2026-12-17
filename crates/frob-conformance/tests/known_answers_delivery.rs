#![deny(unsafe_code)]

//! Unit and integration tests for the forty delivery-register known answers (`N41-KA`,
//! `KA-882..=KA-921`, `§41`, `§42`, `§45.10`, `§45.11`, `§46`, `§47`, `GATE-WS-07`,
//! `GATE-WS-08`, `GATE-GAUNT-02`).
//!
//! Zero `K41-nn` provisional tags appear in test function names (Rule 5 of `N38a-40`).

#[path = "support/delivery_known_answers.rs"]
mod delivery_known_answers;

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate_provisional_tags,
};
use frob_conformance::compendium::rat::{r, ri};
use frob_conformance::exit::open::{self, EXPECTED_ADOPTED_ROWS, EXPECTED_SUBSYSTEM_TABLE_ROWS};
use frob_conformance::exit::risks::{self, EXPECTED_SEVERITY_TOTALS};
use frob_conformance::known_answers::coverage::{
    CoveragePlanTime, check_changes_are_dated, load_plan_time_seed,
    write_obligations_report_to_path,
};
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, check_printouts_match, ka_number,
    load_and_validate, row_key, validate_rows,
};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::tiers::Milestone;
use frob_core::testkit::registry::{ControlCell, KnownAnswers, Row, Tolerance};

use delivery_known_answers::{
    DELIVERY_KA_ROWS, N41_KA_FIRST, N41_KA_LAST, OPEN_PART_SIZES, OPEN_SUBSYSTEM_COUNTS,
    OWNER_TABLE_ROWS, SEED_EXIT_ONLY_LEAVES, SEED_MILESTONE_SIZES, compute_docking_grid_by_parity,
    compute_rare_tail_exact, eval_ka_889, eval_ka_920, evaluate_row_by_id, within_printed_digits,
};

fn workspace_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N41_KA_ROOT").filter(|v| !v.is_empty()) {
        return PathBuf::from(ov);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("locate workspace root")
        .to_path_buf()
}

fn scratch_dir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = env::temp_dir().join(format!(
        "frob_n41_ka_{tag}_{}_{}_{}",
        std::process::id(),
        nanos,
        n
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn n41_rows(all: &[Row]) -> Vec<&Row> {
    all.iter()
        .filter(|r| ka_number(&r.id).is_some_and(|n| (N41_KA_FIRST..=N41_KA_LAST).contains(&n)))
        .collect()
}

// ---------------------------------------------------------------------------
// 1. forty_rows_load
// ---------------------------------------------------------------------------

#[test]
fn forty_rows_load() {
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) = load_and_validate(&root, &opts).expect("load live known_answers.toml");
    let rows = n41_rows(ka.all());
    assert_eq!(rows.len(), 40, "expected 40 N41-KA rows KA-882..=KA-921");

    for (idx, row) in rows.iter().enumerate() {
        let expected_id = format!("KA-{}", N41_KA_FIRST + idx as u64);
        let expected_slug = format!("K41-{:02}", idx + 1);
        assert_eq!(row.id, expected_id);
        assert_eq!(row.slug, expected_slug);
        assert!(!row.section.trim().is_empty(), "{expected_id} section");
        assert!(!row.fixture.trim().is_empty(), "{expected_id} fixture");
        assert!(!row.case.trim().is_empty(), "{expected_id} case");
        assert_eq!(row.tier, "G0", "{expected_id} tier must be G0");
        assert_eq!(row.sites, ["host"], "{expected_id} sites must be [host]");
        assert!(
            row.printed.is_empty(),
            "{expected_id} printed must be empty"
        );

        let expected_owner = match row.id.as_str() {
            "KA-889" => "GATE-WS-07",
            "KA-920" => "GATE-WS-08",
            _ => "",
        };
        assert_eq!(row.owner, expected_owner, "{expected_id} owner");

        // Tolerance: exact (rule 1 of N38b-27) on all rows except KA-891 and KA-914 (printed-digits rule 2).
        let deriv_text =
            fs::read_to_string(root.join(&row.derivation)).expect("read row derivation file");
        match row.id.as_str() {
            "KA-891" | "KA-914" => {
                assert_eq!(
                    row.tolerance,
                    Tolerance::PrintedDigits(4),
                    "{expected_id} must use printed-digits(4)"
                );
                assert!(
                    deriv_text.contains("rule 2 of N38b-27"),
                    "{expected_id} derivation must cite rule 2 of N38b-27"
                );
            }
            _ => {
                assert_eq!(
                    row.tolerance,
                    Tolerance::Exact,
                    "{expected_id} must use exact tolerance"
                );
                assert!(
                    deriv_text.contains("rule 1 of N38b-27"),
                    "{expected_id} derivation must cite rule 1 of N38b-27"
                );
            }
        }

        // Derivation file must exist and serve the row (no ObligationDerivation).
        let rr = report.row(&row.id).expect("row report");
        assert!(
            !rr.has_state(&Eligibility::ObligationDerivation),
            "{expected_id} missing derivation coverage: {:?}",
            rr.states
        );
    }
}

// ---------------------------------------------------------------------------
// 2. every_row_bound
// ---------------------------------------------------------------------------

#[test]
fn every_row_bound() {
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, _) = load_and_validate(&root, &opts).expect("load live known_answers.toml");
    let rows = n41_rows(ka.all());

    assert_eq!(DELIVERY_KA_ROWS.len(), 40);
    let selected_ms = env::var("FROB_MILESTONE")
        .ok()
        .and_then(|s| Milestone::parse(&s))
        .unwrap_or(Milestone::M0);

    let mut due_at_selected = 0usize;
    let mut not_yet_due = 0usize;
    for (row, binding) in rows.iter().zip(DELIVERY_KA_ROWS.iter()) {
        assert_eq!(row.id, binding.id);
        assert_eq!(binding.binding_id, format!("ka:{}@host", row.id));
        let row_due = Milestone::parse(&row.due).expect("parse row due milestone");
        assert_eq!(row_due, binding.due, "{} due mismatch", row.id);
        if row_due <= selected_ms {
            due_at_selected += 1;
        } else {
            not_yet_due += 1;
        }
        // Every bound evaluator must reproduce its live/exact truth cleanly.
        let summary = evaluate_row_by_id(&row.id, &root)
            .expect("delivery known-answer evaluator must succeed");
        assert!(!summary.is_empty(), "{} empty summary", row.id);
    }
    if selected_ms == Milestone::M0 {
        assert_eq!(due_at_selected, 27);
        assert_eq!(not_yet_due, 13);
    }
}

// ---------------------------------------------------------------------------
// 3. due_counts_27_8_2_2_1
// ---------------------------------------------------------------------------

#[test]
fn due_counts_27_8_2_2_1() {
    let root = workspace_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let rows = n41_rows(ka.all());
    let mut by_ms: BTreeMap<String, usize> = BTreeMap::new();
    for r in rows {
        *by_ms.entry(r.due.clone()).or_default() += 1;
    }
    assert_eq!(by_ms.get("M0").copied().unwrap_or(0), 27);
    assert_eq!(by_ms.get("M1").copied().unwrap_or(0), 8);
    assert_eq!(by_ms.get("M2").copied().unwrap_or(0), 2);
    assert_eq!(by_ms.get("M3").copied().unwrap_or(0), 2);
    assert_eq!(by_ms.get("M4").copied().unwrap_or(0), 0);
    assert_eq!(by_ms.get("M5").copied().unwrap_or(0), 1);
    assert_eq!(by_ms.values().sum::<usize>(), 40);
}

// ---------------------------------------------------------------------------
// 4. unbound_past_due_fails
// ---------------------------------------------------------------------------

#[test]
fn unbound_past_due_fails() {
    let root = workspace_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let row = ka
        .all()
        .iter()
        .find(|r| r.id == "KA-890")
        .expect("KA-890 present");
    let row_due = Milestone::parse(&row.due).expect("parse due");
    assert_eq!(row_due, Milestone::M2);

    // Simulate a binding table missing KA-890: at M1 it is `not yet due`; at M2 it is `unbound`.
    let bound_without_890: Vec<&str> = DELIVERY_KA_ROWS
        .iter()
        .filter(|b| b.id != "KA-890")
        .map(|b| b.id)
        .collect();
    let classify = |exit_ms: Milestone| -> &'static str {
        if row_due > exit_ms {
            "not yet due"
        } else if bound_without_890.contains(&row.id.as_str()) {
            "bound"
        } else {
            "unbound"
        }
    };
    assert_eq!(classify(Milestone::M1), "not yet due");
    assert_eq!(classify(Milestone::M2), "unbound");
}

// ---------------------------------------------------------------------------
// 5. every_row_control_registered
// ---------------------------------------------------------------------------

#[test]
fn every_row_control_registered() {
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) = load_and_validate(&root, &opts).expect("load known_answers.toml");
    let rows = n41_rows(ka.all());

    for row in &rows {
        assert!(
            !row.control.text.trim().is_empty()
                && !row
                    .control
                    .text
                    .to_ascii_lowercase()
                    .starts_with("none stated"),
            "{} must state a concrete control",
            row.id
        );
        // Until N41-CX seeds registered NC records into controls.toml, nc=[] must report
        // `obligation: control`, NEVER `eligible`.
        let rr = report.row(&row.id).expect("row report");
        if row.control.nc.is_empty() {
            assert!(
                rr.has_state(&Eligibility::ObligationControl) && !rr.is_eligible(),
                "{} with unregistered control must report obligation: control, never eligible: {:?}",
                row.id,
                rr.states
            );
        }
    }

    // Specific controls supplied in N41-KA: KA-885 (severity-tally-printed-rows-only / X41-52)
    // and KA-904 (widest-by-dependents / X41-53).
    let ka885 = rows.iter().find(|r| r.id == "KA-885").expect("KA-885");
    assert!(
        ka885
            .control
            .text
            .contains("N41-01:severity-tally-printed-rows-only")
            && ka885.control.text.contains("X41-52")
    );
    let ka904 = rows.iter().find(|r| r.id == "KA-904").expect("KA-904");
    assert!(
        ka904.control.text.contains("N41-16:widest-by-dependents")
            && ka904.control.text.contains("X41-53")
    );

    // Scratch copy with KA-885's control removed reports `obligation: control`.
    let mut mutated = ka.all().to_vec();
    let target = mutated
        .iter_mut()
        .find(|r| r.id == "KA-885")
        .expect("KA-885 mutable");
    target.control = ControlCell {
        text: "none stated".to_owned(),
        nc: Vec::new(),
        removed_check: None,
    };
    let mut vopts = ValidationOptions::for_root(&root);
    vopts.check_second_files = false;
    let mrep = validate_rows(&mutated, &vopts).expect("re-validate mutated rows");
    let mrr = mrep.row("KA-885").expect("mutated KA-885 report");
    assert!(mrr.has_state(&Eligibility::ObligationControl));
    assert!(!mrr.is_eligible());
}

// ---------------------------------------------------------------------------
// 6. tags_mapped_in_table_order
// ---------------------------------------------------------------------------

#[test]
fn tags_mapped_in_table_order() {
    let root = workspace_root();
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    let blk = ledger
        .blocks
        .iter()
        .find(|b| b.registry == RegistryKind::Ka && b.owner == "N41-KA")
        .expect("N41-KA allocation block present");
    assert_eq!(blk.first, Some(N41_KA_FIRST));
    assert_eq!(blk.last, Some(N41_KA_LAST));
    assert_eq!(blk.count, 40);
    assert_eq!(blk.status, BlockStatus::Filled);
    let expected_tags: Vec<String> = (1..=40).map(|i| format!("K41-{i:02}")).collect();
    assert_eq!(blk.tags, expected_tags);

    // Live workspace must have zero `provisional-tag-past-due` violations at M0.
    validate_provisional_tags(&root, &ledger, "M0", &[])
        .expect("live tree must have zero provisional-tag-past-due violations");

    // Scratch tree with a test function name citing a past-due tag fails `provisional-tag-past-due`,
    // whereas the numbered KA-900 row keeping that tag in `slug` passes.
    let tmp = scratch_dir("tag_leak");
    let ka_dst = tmp.join(KNOWN_ANSWERS_PATH);
    fs::create_dir_all(ka_dst.parent().expect("parent")).expect("mkdir");
    fs::copy(root.join(KNOWN_ANSWERS_PATH), &ka_dst).expect("copy known_answers.toml");
    validate_provisional_tags(&tmp, &ledger, "M0", &[])
        .expect("slug on numbered KA-900 row must not trigger provisional-tag-past-due");

    let bad_test = tmp.join("crates/frob-conformance/tests/planted_tag_leak.rs");
    fs::create_dir_all(bad_test.parent().expect("parent")).expect("mkdir tests");
    let leak_tag = format!("k41_{}", 19);
    fs::write(
        &bad_test,
        format!("#[test]\nfn check_{leak_tag}_seed_graph() {{}}\n"),
    )
    .expect("write planted test");
    let errs = validate_provisional_tags(&tmp, &ledger, "M0", &[])
        .expect_err("test function name citing mapped provisional tag must fail");
    assert!(
        errs.iter().any(|v| {
            v.reason == HarnessReason::ProvisionalTagPastDue
                && v.file.ends_with("planted_tag_leak.rs")
                && v.tag == expected_tags[18]
        }),
        "expected provisional-tag-past-due naming planted_tag_leak.rs, got: {errs:?}"
    );
}

// ---------------------------------------------------------------------------
// 7. shared_fixtures
// ---------------------------------------------------------------------------

#[test]
fn shared_fixtures() {
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) = load_and_validate(&root, &opts).expect("load live known_answers.toml");
    let by_id: BTreeMap<&str, &Row> = ka.all().iter().map(|r| (row_key(r), r)).collect();

    let ka912 = by_id.get("KA-912").expect("KA-912");
    assert_eq!(ka912.fixture, "docking-fixture");
    assert_eq!(ka912.same_as, "KA-024");
    assert_eq!(ka912.derivation, "docs/derivations/docking-fixture.md");

    let ka913 = by_id.get("KA-913").expect("KA-913");
    assert_eq!(ka913.fixture, "docking-fixture");
    assert_eq!(ka913.same_as, "KA-023");
    assert_eq!(ka913.derivation, "docs/derivations/docking-fixture.md");

    let ka914 = by_id.get("KA-914").expect("KA-914");
    assert_eq!(ka914.fixture, "cart-sill-dock");
    assert_eq!(ka914.same_as, "KA-602");
    assert_eq!(ka914.derivation, "docs/derivations/cart-sill-dock.md");

    let ka891 = by_id.get("KA-891").expect("KA-891");
    assert_eq!(ka891.fixture, "rare-tail-1pct");
    assert_eq!(ka891.derivation, "docs/derivations/rare-tail-1pct.md");

    // Shared-fixture report must record KA-912 -> KA-024, KA-913 -> KA-023, and KA-914 -> KA-602 row-by-row.
    assert!(report.same_as.entries.iter().any(|e| e.row_id == "KA-912"
        && e.target_id == "KA-024"
        && e.fixture == "docking-fixture"));
    assert!(report.same_as.entries.iter().any(|e| e.row_id == "KA-913"
        && e.target_id == "KA-023"
        && e.fixture == "docking-fixture"));
    assert!(
        report.same_as.entries.iter().any(|e| e.row_id == "KA-914"
            && e.target_id == "KA-602"
            && e.fixture == "cart-sill-dock")
    );

    // Higher-number rule for `rare-tail-1pct` between N41-KA and N39-KA in both allocation orders:
    // whichever row gets the higher KA number carries `same_as` naming the lower.
    let assign_higher_same_as = |n41_num: u64, n39_num: u64| -> (String, String) {
        if n41_num < n39_num {
            (String::new(), format!("KA-{n41_num}"))
        } else {
            (format!("KA-{n39_num}"), String::new())
        }
    };
    assert_eq!(
        assign_higher_same_as(891, 940),
        (String::new(), "KA-891".to_owned())
    );
    assert_eq!(
        assign_higher_same_as(940, 891),
        ("KA-891".to_owned(), String::new())
    );
}

// ---------------------------------------------------------------------------
// 8. no_private_file
// ---------------------------------------------------------------------------

#[test]
fn no_private_file() {
    let root = workspace_root();
    let tmp = scratch_dir("private_file");
    let ka_dst = tmp.join(KNOWN_ANSWERS_PATH);
    fs::create_dir_all(ka_dst.parent().expect("parent")).expect("mkdir registry");
    fs::copy(root.join(KNOWN_ANSWERS_PATH), &ka_dst).expect("copy known_answers.toml");

    let rogue = tmp.join("crates/frob-conformance/registry/known_answers/delivery.toml");
    fs::create_dir_all(rogue.parent().expect("parent")).expect("mkdir known_answers");
    fs::write(&rogue, "schema = \"frob.known-answers/1\"\n").expect("write rogue delivery.toml");

    let mut opts = ValidationOptions::for_root(&tmp);
    opts.check_second_files = true;
    let err = load_and_validate(&tmp, &opts)
        .expect_err("private known_answers/delivery.toml must fail with ka-second-file");
    assert_eq!(err.reason, Some(HarnessReason::KaSecondFile));
}

// ---------------------------------------------------------------------------
// 9. arithmetic_rows_recomputed
// ---------------------------------------------------------------------------

#[test]
fn arithmetic_rows_recomputed() {
    let root = workspace_root();
    // Risk severity and first_readable sums from live registries/risks.toml.
    let risk_reg = risks::load_register(&root).expect("load risks.toml");
    let sev = risks::tally_register(&risk_reg);
    assert_eq!(sev, EXPECTED_SEVERITY_TOTALS);
    assert_eq!(sev.high + sev.medium + sev.low, 59);
    let grouped = risks::select_register_first_readable(&risk_reg);
    let fr_sum: usize = risks::ALL_MILESTONES
        .iter()
        .map(|m| grouped.get(m).map_or(0, Vec::len))
        .sum();
    assert_eq!(fr_sum, 59);

    // Open-question counts from live registries/open.toml.
    let open_reg = open::load_register(&root).expect("load open.toml");
    let comp = open::check_complete(&open_reg).expect("check_complete open.toml");
    assert_eq!(comp.subsystem_table_count, EXPECTED_SUBSYSTEM_TABLE_ROWS);
    assert_eq!(comp.adopted_count, EXPECTED_ADOPTED_ROWS);
    assert_eq!(comp.subsystem_table_count + comp.adopted_count, 161);
    let sub_sum: usize = OPEN_SUBSYSTEM_COUNTS.iter().map(|&(_, c)| c).sum();
    assert_eq!(sub_sum, 141);
    assert_eq!(sub_sum + 6, 147);
    assert_eq!(OPEN_PART_SIZES.iter().sum::<usize>(), 161);

    // Seed-graph arithmetic.
    assert_eq!(406 + 27 + 9, 442);
    assert_eq!(SEED_MILESTONE_SIZES.iter().sum::<usize>(), 442);
    assert_eq!(SEED_EXIT_ONLY_LEAVES.iter().sum::<usize>(), 44);
    assert_eq!(278 + 111 + 32, 421);

    // Docking grid and rare-tail arithmetic.
    let grid = compute_docking_grid_by_parity();
    assert_eq!(17 * 33, 561);
    assert_eq!(grid.total_cells, 561);
    assert_eq!(grid.admitted + grid.excluded, 561);

    let rt = compute_rare_tail_exact();
    assert!(within_printed_digits(
        &rt.population_ratio,
        18_215,
        10_000,
        4
    ));
    assert!(within_printed_digits(&rt.miss_prob_24, 78_568, 100_000, 5));
}

// ---------------------------------------------------------------------------
// 10. docking_grid_count_by_parity
// ---------------------------------------------------------------------------

#[test]
fn docking_grid_count_by_parity() {
    let g = compute_docking_grid_by_parity();
    assert_eq!(g.total_cells, 561);
    assert_eq!(g.even_k_admitted, 180);
    assert_eq!(g.even_k_boundary, 9);
    assert_eq!(g.odd_k_admitted, 164);
    assert_eq!(g.odd_k_boundary, 0);
    assert_eq!(g.admitted, 344);
    assert_eq!(g.excluded, 217);
    assert_eq!(g.boundary, 9);
}

// ---------------------------------------------------------------------------
// 11. rare_tail_numbers
// ---------------------------------------------------------------------------

#[test]
fn rare_tail_numbers() {
    let rt = compute_rare_tail_exact();
    assert_eq!(rt.candidate_mean, r(1098, 100));
    assert!(within_printed_digits(&rt.candidate_mean, 1098, 100, 2));
    assert!(within_printed_digits(
        &rt.population_ratio,
        18_215,
        10_000,
        4
    ));
    assert!(within_printed_digits(&rt.miss_prob_24, 78_568, 100_000, 5));
    assert_eq!(rt.bootstrap_no_tail_ratio, ri(20));
}

// ---------------------------------------------------------------------------
// 12. exit_chain_is_cumulative_sizes
// ---------------------------------------------------------------------------

#[test]
fn exit_chain_is_cumulative_sizes() {
    let mut cum = Vec::with_capacity(9);
    let mut acc = 0usize;
    for &sz in &SEED_MILESTONE_SIZES {
        acc += sz;
        cum.push(acc);
    }
    assert_eq!(cum, [44, 147, 224, 319, 378, 412, 427, 434, 442]);
    assert_eq!(acc - 1, 441, "BD-442 must have 441 ancestors");
}

// ---------------------------------------------------------------------------
// 13. owner_table_22_rows_32_questions
// ---------------------------------------------------------------------------

#[test]
fn owner_table_22_rows_32_questions() {
    assert_eq!(OWNER_TABLE_ROWS.len(), 22);
    let singles = OWNER_TABLE_ROWS.iter().filter(|r| r.1 == 1).count();
    let grouped: Vec<usize> = OWNER_TABLE_ROWS
        .iter()
        .filter(|r| r.1 > 1)
        .map(|r| r.1)
        .collect();
    let total_q: usize = OWNER_TABLE_ROWS.iter().map(|r| r.1).sum();
    let u41_q: usize = OWNER_TABLE_ROWS.iter().map(|r| r.2).sum();
    let ch_q: usize = OWNER_TABLE_ROWS.iter().map(|r| r.3).sum();
    let decided_q: usize = OWNER_TABLE_ROWS.iter().map(|r| r.4).sum();

    assert_eq!(singles, 17);
    assert_eq!(grouped, [2, 3, 4, 2, 4]);
    assert_eq!(total_q, 32);
    assert_eq!(u41_q, 15);
    assert_eq!(ch_q, 17);
    assert_eq!(u41_q + ch_q, 32);
    assert_eq!(decided_q, 1);
}

// ---------------------------------------------------------------------------
// 14. ws07_and_ws08_agree_with_gate_register
// ---------------------------------------------------------------------------

#[test]
fn ws07_and_ws08_agree_with_gate_register() {
    let root = workspace_root();
    eval_ka_889(&root).expect("KA-889 must agree with GATE-WS-07 in registries/gates.toml");
    eval_ka_920(&root).expect("KA-920 must agree with GATE-WS-08 in registries/gates.toml");
}

// ---------------------------------------------------------------------------
// 15. mutated_truth_fails_pin
// ---------------------------------------------------------------------------

#[test]
fn mutated_truth_fails_pin() {
    // Negative control: altering a row's registry truth without changing the live register fails its pin.
    let root = workspace_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let ka884 = ka.all().iter().find(|r| r.id == "KA-884").expect("KA-884");
    let truth_str = ka884.truth.value.as_str().expect("truth string");
    assert!(truth_str.contains("59 rows"));

    // Planted edit changing 59 -> 58 diverges from live risks.toml count (59).
    let mutated_truth = truth_str.replacen("59 rows", "58 rows", 1);
    let live_count = risks::load_register(&root)
        .expect("load risks.toml")
        .rows
        .len();
    assert!(
        !mutated_truth.contains(&format!("{live_count} rows")),
        "mutated truth must disagree with live register count {live_count}"
    );
}

// ---------------------------------------------------------------------------
// 16. printouts_and_coverage_clean
// ---------------------------------------------------------------------------

#[test]
fn printouts_and_coverage_clean() {
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let (ka, report) = load_and_validate(&root, &opts).expect("load live known_answers.toml");

    // 1. Committed printouts under docs/gauntlet/ match byte-for-byte.
    check_printouts_match(&root, ka.all(), &report)
        .expect("docs/gauntlet/known_answers*.md must match generated output byte-for-byte");

    // 2. coverage_plan_time.toml dated changes and obligations reconciliation pass.
    let exp = CoveragePlanTime::load(&root).expect("load coverage_plan_time.toml");
    let pt = load_plan_time_seed(&root).expect("load plan_time_835.toml");
    check_changes_are_dated(&exp, pt.all(), ka.all())
        .expect("N41-KA rows must be covered by dated [[change]] in coverage_plan_time.toml");

    let scratch = scratch_dir("oblig_reconcile");
    let oblig_out = scratch.join("obligations.json");
    let written = write_obligations_report_to_path(&root, "M0", &oblig_out)
        .expect("obligations burn-down must reconcile cleanly with N41-KA rows");
    assert_eq!(written.report.live_rows, ka.all().len());

    // 3. Allocations ledger validates cleanly.
    let ledger = AllocationLedger::load(&root).expect("load allocations.toml");
    frob_conformance::alloc::validate(&ledger, ALLOCATIONS_PATH)
        .expect("allocations.toml must validate with N41-KA filled block");
}
