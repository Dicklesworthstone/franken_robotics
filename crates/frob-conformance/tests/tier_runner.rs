#![deny(unsafe_code)]

//! Unit tests and negative controls for Gauntlet conformance tiers G0–G5,
//! execution sites, selection filters + extension points, same-run controls,
//! `GateReport`-sealed gate lines, Reality-only `NoClaim`, and hash-named
//! canonical receipts (`N38a-02`).
//!
//! Never deletes files or directories (`COMMON.md` 9b).

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::compendium::rat::r;
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::reasons::{HarnessReason, workspace_root};
use frob_conformance::tiers::builtins::{
    all_builtin_tables, check_level_series_exact, evaluate_docking_grid_exact, g4_table,
    run_control_nc_0002, run_docking_grid_host, run_level_series_host,
};
use frob_conformance::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, DeviceAvailability, Entry, FilterExtension,
    FilterResolution, Measured, Milestone, Outcome, ReceiptError, ReducedCount, RunError,
    RunOptions, SelectError, Site, TableError, Tier, TierTable, read_and_verify_receipt,
    run_entries_only, run_tier, select_entries, validate_disjoint_tiers,
};
use frob_core::id::hash_blob;
use frob_core::stack::{BUILD_IDENTITY_MODE, BUILT_UNDER};
use frob_core::testkit::CmpOp;
use frob_core::testkit::registry::{ControlState, Controls};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-WindyDog").join(format!(
        "tier_runner-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write fixture file");
}

fn write_scratch_gates(root: &Path, gates_toml: &str) {
    write_file(&root.join("registries/gates.toml"), gates_toml);
    write_file(
        &root.join("rust-toolchain.toml"),
        "[toolchain]\nchannel = \"nightly-2026-08-31\"\n",
    );
}

fn ok_entry(_ctx: &mut Ctx) -> Outcome {
    Outcome::pass(Measured::exact("ok", "1", "bool", "== 1"))
}

fn fail_wrong_tol_referee(_ctx: &mut Ctx) -> Outcome {
    Outcome::fail("referee tolerance 1e-12 violated: observed=2e-6")
}

fn count_aware_entry(ctx: &mut Ctx) -> Outcome {
    let n = ctx.effective_count().unwrap_or(0);
    Outcome::pass(Measured::exact(
        "cases_run",
        n.to_string(),
        "cases",
        format!("== {n}"),
    ))
}

fn no_claim_entry(_ctx: &mut Ctx) -> Outcome {
    Outcome::NoClaim {
        reason: "no-dataset-admitted".to_owned(),
    }
}

fn ctrl_caught(_ctx: &mut Ctx) -> ControlRunOutcome {
    ControlRunOutcome::Caught
}

fn ctrl_missed(_ctx: &mut Ctx) -> ControlRunOutcome {
    ControlRunOutcome::Missed
}

fn sample_table() -> TierTable {
    const ENTRIES: &[Entry] = &[
        Entry {
            id: "law:level-series@host",
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_level_series_host,
        },
        Entry {
            id: "ka:KA-501@host",
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &["GATE-ARENA-05"],
            controls: &["NC-0398"],
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_docking_grid_host,
        },
        Entry {
            id: "ka:KA-501@referee",
            tier: Tier::G0Laws,
            site: Site::Referee,
            gates: &["GATE-ARENA-05"],
            controls: &["NC-0398"],
            milestone: Milestone::M1,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_docking_grid_host,
        },
        Entry {
            id: "ka:KA-501@cuda",
            tier: Tier::G0Laws,
            site: Site::Cuda,
            gates: &["GATE-ARENA-05"],
            controls: &["NC-0398"],
            milestone: Milestone::M2,
            budget: Budget::DEFAULT,
            target_count: None,
            run: ok_entry,
        },
    ];
    const CONTROLS: &[ControlSpec] = &[
        ControlSpec {
            id: "NC-0001",
            gate: "GATE-GAUNT-01",
            run: ctrl_caught,
        },
        ControlSpec {
            id: "NC-0398",
            gate: "GATE-ARENA-05",
            run: ctrl_caught,
        },
    ];
    TierTable::new(Tier::G0Laws, ENTRIES)
        .expect("sample table valid")
        .with_controls(CONTROLS)
}

// ============================================================================
// 1. entry_single_tier_single_site
// ============================================================================

#[test]
fn entry_single_tier_single_site() {
    // Reject duplicate entry id within one tier table.
    const DUP: &[Entry] = &[
        Entry {
            id: "ka:KA-501@host",
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_docking_grid_host,
        },
        Entry {
            id: "ka:KA-501@host",
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates: &["GATE-GAUNT-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_docking_grid_host,
        },
    ];
    assert_eq!(
        TierTable::new(Tier::G1KnownAnswers, DUP).unwrap_err(),
        TableError::DuplicateEntryId {
            id: "ka:KA-501@host".to_owned(),
        }
    );

    // Reject id whose @site suffix disagrees with entry.site.
    const BAD_SUFFIX: &[Entry] = &[Entry {
        id: "ka:KA-501@referee",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_docking_grid_host,
    }];
    assert_eq!(
        TierTable::new(Tier::G1KnownAnswers, BAD_SUFFIX).unwrap_err(),
        TableError::SiteSuffixMismatch {
            id: "ka:KA-501@referee".to_owned(),
            declared: Site::Host,
            suffix: "referee".to_owned(),
        }
    );

    // Reject an entry whose tier disagrees with the table's tier.
    const WRONG_TIER: &[Entry] = &[Entry {
        id: "ka:KA-501@host",
        tier: Tier::G2Parity,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_docking_grid_host,
    }];
    assert_eq!(
        TierTable::new(Tier::G1KnownAnswers, WRONG_TIER).unwrap_err(),
        TableError::EntryWrongTier {
            id: "ka:KA-501@host".to_owned(),
            expected: Tier::G1KnownAnswers,
            found: Tier::G2Parity,
        }
    );

    // Negative control: same entry ID registered under two different tiers is rejected.
    const E_G0: &[Entry] = &[Entry {
        id: "law:dup-across-tiers@host",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: ok_entry,
    }];
    const E_G1: &[Entry] = &[Entry {
        id: "law:dup-across-tiers@host",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: ok_entry,
    }];
    let t0 = TierTable::new(Tier::G0Laws, E_G0).expect("g0 valid");
    let t1 = TierTable::new(Tier::G1KnownAnswers, E_G1).expect("g1 valid");
    assert_eq!(
        validate_disjoint_tiers(&[&t0, &t1]).unwrap_err(),
        TableError::EntryRegisteredInTwoTiers {
            id: "law:dup-across-tiers@host".to_owned(),
            first_tier: Tier::G0Laws,
            second_tier: Tier::G1KnownAnswers,
        }
    );

    // Built-in tables for all six tiers validate cleanly and are pairwise disjoint.
    let builtins = all_builtin_tables().expect("all six builtin tier tables must validate");
    assert_eq!(builtins.len(), 6);
}

// ============================================================================
// 2. Four filter forms + extension point + empty selection
// ============================================================================

#[test]
fn filter_by_gate() {
    let table = sample_table();
    let mut opts = RunOptions::for_scratch(workspace_root(), scratch_dir("f-gate"));
    opts.filter = Some("GATE-GAUNT-01".to_owned());
    let sel = select_entries(&table, &opts).expect("gate filter selects");
    let ids: Vec<&str> = sel.entries.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec!["law:level-series@host"]);
}

#[test]
fn filter_by_row() {
    let table = sample_table();
    let mut opts = RunOptions::for_scratch(workspace_root(), scratch_dir("f-row"));
    opts.filter = Some("KA-501".to_owned());
    let sel = select_entries(&table, &opts).expect("row filter selects");
    let ids: Vec<&str> = sel.entries.iter().map(|e| e.id).collect();
    assert_eq!(
        ids,
        vec!["ka:KA-501@host", "ka:KA-501@referee", "ka:KA-501@cuda"]
    );
}

#[test]
fn filter_by_site() {
    let table = sample_table();
    let mut opts = RunOptions::for_scratch(workspace_root(), scratch_dir("f-site"));
    opts.filter = Some("@referee".to_owned());
    let sel = select_entries(&table, &opts).expect("site filter selects");
    let ids: Vec<&str> = sel.entries.iter().map(|e| e.id).collect();
    assert_eq!(ids, vec!["ka:KA-501@referee"]);
}

#[test]
fn filter_by_milestone() {
    let table = sample_table();
    let mut opts = RunOptions::for_scratch(workspace_root(), scratch_dir("f-milestone"));
    opts.filter = Some("due:M1".to_owned());
    let sel = select_entries(&table, &opts).expect("milestone filter selects");
    let ids: Vec<&str> = sel.entries.iter().map(|e| e.id).collect();
    // Includes M0 and M1 entries, excludes M2 (`ka:KA-501@cuda`).
    assert_eq!(
        ids,
        vec![
            "ka:KA-501@host",
            "ka:KA-501@referee",
            "law:level-series@host",
        ]
    );
}

#[test]
fn filter_extensions_battery_and_g4_family() {
    // Round-4 review notes 1 & 3: tier-registered extensions (`battery:<name>` and
    // `<family>[@<site>] --count N`) resolve cleanly and still fail closed when empty.
    fn resolve_custom_battery(
        name: &str,
        _extra: &[String],
        table: &TierTable,
    ) -> Result<FilterResolution, String> {
        let entry_ids = if name == "fixtures" {
            table
                .entries()
                .iter()
                .filter(|e| e.id.starts_with("ka:"))
                .map(|e| e.id.to_owned())
                .collect()
        } else {
            Vec::new()
        };
        Ok(FilterResolution {
            entry_ids,
            count_override: None,
        })
    }

    let table = sample_table()
        .with_extensions(&[FilterExtension {
            name: "test-battery",
            prefix: "battery:",
            resolve: resolve_custom_battery,
        }])
        .expect("register battery extension");

    let mut opts = RunOptions::for_scratch(workspace_root(), scratch_dir("ext-bat"));
    opts.filter = Some("battery:fixtures".to_owned());
    let sel = select_entries(&table, &opts).expect("battery:fixtures selects");
    assert_eq!(sel.entries.len(), 3);

    opts.filter = Some("battery:nonexistent".to_owned());
    assert!(matches!(
        select_entries(&table, &opts),
        Err(SelectError::EmptySelection { .. })
    ));

    // Built-in G4 `<family>[@<site>]` + `--count N` extension.
    let g4 = frob_conformance::tiers::builtins::g4_table().expect("g4 table");
    let mut g4_opts = RunOptions::for_scratch(workspace_root(), scratch_dir("ext-g4"));
    g4_opts.filter = Some("receipt-tamper@host".to_owned());
    g4_opts.extra_args = vec!["--count".to_owned(), "16".to_owned()];
    let g4_sel = select_entries(&g4, &g4_opts).expect("g4 family@site selects");
    assert_eq!(g4_sel.entries.len(), 1);
    assert_eq!(g4_sel.entries[0].id, "ch:receipt-tamper@host");
    assert_eq!(g4_sel.count_override, Some(16));

    // Also verify single-token `--count=8` form in extra_args.
    g4_opts.extra_args = vec!["--count=8".to_owned()];
    let g4_eq = select_entries(&g4, &g4_opts).expect("g4 family@site --count=8 selects");
    assert_eq!(g4_eq.count_override, Some(8));

    // A bare site name without `@` must not accidentally match the `@host` suffix as a G4 family.
    let mut g4_bad = RunOptions::for_scratch(workspace_root(), scratch_dir("ext-g4-bad"));
    g4_bad.filter = Some("host".to_owned());
    assert!(matches!(
        select_entries(&g4, &g4_bad),
        Err(SelectError::EmptySelection { .. })
    ));

    // Built-in G1 `battery:<name>` extension resolves known batteries and rejects unknown ones.
    let g1 = frob_conformance::tiers::builtins::g1_table().expect("g1 table");
    let mut g1_opts = RunOptions::for_scratch(workspace_root(), scratch_dir("ext-g1-bat"));
    g1_opts.filter = Some("battery:fixtures".to_owned());
    let g1_sel = select_entries(&g1, &g1_opts).expect("g1 battery:fixtures selects");
    assert_eq!(g1_sel.entries.len(), 1);
    assert_eq!(g1_sel.entries[0].id, "ka:KA-501@host");

    g1_opts.filter = Some("battery:nonexistent".to_owned());
    assert!(matches!(
        select_entries(&g1, &g1_opts),
        Err(SelectError::EmptySelection { .. })
    ));
}

#[test]
fn empty_selection_is_error() {
    let table = sample_table();
    let mut opts = RunOptions::for_scratch(workspace_root(), scratch_dir("empty-sel"));
    opts.filter = Some("KA-999999".to_owned());

    let err = run_tier(&table, &opts).expect_err("empty selection KA-999999 must error");
    assert!(
        matches!(err, RunError::Selection(SelectError::EmptySelection { ref filter }) if filter == "KA-999999"),
        "expected EmptySelection for KA-999999, got: {err}"
    );
}

// ============================================================================
// 3. site_order (plus negative control: failing second site not suppressed)
// ============================================================================

#[test]
fn site_order() {
    // Register a row intentionally out of order: strict, host, referee.
    const ENTRIES: &[Entry] = &[
        Entry {
            id: "ka:KA-501@strict",
            tier: Tier::G1KnownAnswers,
            site: Site::Strict,
            gates: &["GATE-ARENA-05"],
            controls: &["NC-0398"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_docking_grid_host,
        },
        Entry {
            id: "ka:KA-501@host",
            tier: Tier::G1KnownAnswers,
            site: Site::Host,
            gates: &["GATE-ARENA-05"],
            controls: &["NC-0398"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_docking_grid_host,
        },
        Entry {
            id: "ka:KA-501@referee",
            tier: Tier::G1KnownAnswers,
            site: Site::Referee,
            gates: &["GATE-ARENA-05"],
            controls: &["NC-0398"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: fail_wrong_tol_referee,
        },
    ];
    let table = TierTable::new(Tier::G1KnownAnswers, ENTRIES)
        .expect("table valid")
        .with_controls(&[ControlSpec {
            id: "NC-0398",
            gate: "GATE-ARENA-05",
            run: ctrl_caught,
        }]);

    let ws = scratch_dir("site-order");
    write_scratch_gates(
        &ws,
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-ARENA-05"
claim = "known-answer"
claim_id = "GATE-ARENA-05"
section = "24.17"
threshold = "exact"
milestone = "M0"
tier = ["G1:host", "G1:referee", "G1:strict"]
controls = ["NC-0398"]
"#,
    );
    let mut opts = RunOptions::for_scratch(ws.clone(), ws.join("receipts"));
    opts.filter = Some("KA-501".to_owned());

    let out = run_tier(&table, &opts).expect("site order run completes");
    let executed_sites: Vec<Site> = out.receipt.entries.iter().map(|e| e.site).collect();
    assert_eq!(
        executed_sites,
        vec![Site::Host, Site::Referee, Site::Strict],
        "weakest-site-first order must be host -> referee -> strict"
    );
    // Negative control: failure on referee must appear as its own outcome, must not
    // suppress strict, and must not merge into host's pass.
    assert_eq!(out.receipt.entries[0].outcome, "pass");
    assert_eq!(out.receipt.entries[1].outcome, "fail");
    assert_eq!(out.receipt.entries[2].outcome, "pass");
    assert_eq!(out.receipt.counts.pass, 2);
    assert_eq!(out.receipt.counts.fail, 1);
    assert_eq!(out.receipt.gates[0].line, "fail");
    assert!(out.has_failure);
}

// ============================================================================
// 4. receipt_name_is_hash & receipt_tamper_rejected
// ============================================================================

#[test]
fn receipt_name_is_hash() {
    let table = sample_table();
    let ws = scratch_dir("receipt-hash");
    let mut opts = RunOptions::for_scratch(workspace_root(), ws.join("receipts"));
    opts.filter = Some("law:level-series@host".to_owned());

    let out = run_tier(&table, &opts).expect("run succeeds");
    assert!(out.receipt_path.is_file());
    let raw = fs::read(&out.receipt_path).expect("read written receipt");
    let expected_hash = hash_blob(&raw).to_hex();
    assert_eq!(out.receipt_hash, expected_hash);
    assert_eq!(
        out.receipt_path.file_name().and_then(|s| s.to_str()),
        Some(format!("{expected_hash}.json").as_str())
    );

    let (parsed, verified_hash) =
        read_and_verify_receipt(&out.receipt_path).expect("reader accepts untampered receipt");
    assert_eq!(verified_hash, expected_hash);
    assert_eq!(parsed, out.receipt);
}

#[test]
fn receipt_tamper_rejected() {
    let table = sample_table();
    let ws = scratch_dir("receipt-tamper");
    let mut opts = RunOptions::for_scratch(workspace_root(), ws.join("receipts"));
    opts.filter = Some("law:level-series@host".to_owned());

    let out = run_tier(&table, &opts).expect("run succeeds");
    let mut raw = fs::read(&out.receipt_path).expect("read written receipt");
    assert!(!raw.is_empty());
    // Flip a single byte in the middle of the receipt file while keeping the hash filename.
    let mid = raw.len() / 2;
    raw[mid] ^= 0x01;
    let tampered_path = ws.join("tampered").join(
        out.receipt_path
            .file_name()
            .expect("receipt filename present"),
    );
    fs::create_dir_all(tampered_path.parent().expect("parent")).expect("mkdir tampered");
    fs::write(&tampered_path, &raw).expect("write tampered copy");

    let err = read_and_verify_receipt(&tampered_path).expect_err("1-byte tamper must be rejected");
    assert!(
        matches!(err, ReceiptError::HashMismatch { .. }),
        "expected HashMismatch, got: {err}"
    );
}

// ============================================================================
// 5. gate_line_needs_caught_control
// ============================================================================

#[test]
fn gate_line_needs_caught_control() {
    const ENTRIES: &[Entry] = &[Entry {
        id: "law:level-series@host",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_level_series_host,
    }];

    // Case 1: passing entry + no control -> `not-eligible`.
    let ws_none = scratch_dir("gate-no-ctrl");
    write_scratch_gates(
        &ws_none,
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "control required"
milestone = "M0"
tier = ["G0:host"]
controls = []
"#,
    );
    let t_none = TierTable::new(Tier::G0Laws, ENTRIES)
        .expect("table")
        .with_controls(&[ControlSpec {
            id: "NC-0001",
            gate: "GATE-GAUNT-01",
            run: ctrl_caught,
        }]);
    let out_none = run_tier(
        &t_none,
        &RunOptions::for_scratch(ws_none.clone(), ws_none.join("receipts")),
    )
    .expect("run completes");
    assert_eq!(out_none.receipt.gates[0].line, "not-eligible");
    assert!(out_none.receipt.controls.is_empty());

    // Case 2: passing entry + missed control -> `fail` (whatever the passing test says).
    let ws_miss = scratch_dir("gate-missed-ctrl");
    write_scratch_gates(
        &ws_miss,
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "control required"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001"]
"#,
    );
    let t_miss = TierTable::new(Tier::G0Laws, ENTRIES)
        .expect("table")
        .with_controls(&[ControlSpec {
            id: "NC-0001",
            gate: "GATE-GAUNT-01",
            run: ctrl_missed,
        }]);
    let out_miss = run_tier(
        &t_miss,
        &RunOptions::for_scratch(ws_miss.clone(), ws_miss.join("receipts")),
    )
    .expect("run completes");
    assert_eq!(out_miss.receipt.gates[0].line, "fail");
    assert_eq!(
        out_miss.receipt.controls[0].outcome,
        ControlRunOutcome::Missed
    );
    assert!(out_miss.has_failure);

    // Case 3: passing entry + caught control -> `pass`.
    let t_caught = TierTable::new(Tier::G0Laws, ENTRIES)
        .expect("table")
        .with_controls(&[ControlSpec {
            id: "NC-0001",
            gate: "GATE-GAUNT-01",
            run: ctrl_caught,
        }]);
    let out_pass = run_tier(
        &t_caught,
        &RunOptions::for_scratch(ws_miss.clone(), ws_miss.join("receipts_pass")),
    )
    .expect("run completes");
    assert_eq!(out_pass.receipt.gates[0].line, "pass");
    assert_eq!(
        out_pass.receipt.controls[0].outcome,
        ControlRunOutcome::Caught
    );
    assert!(!out_pass.has_failure);
}

#[test]
fn tier_runs_every_due_registry_control_once_in_id_order() {
    let table = sample_table(); // Only NC-0001 has a callback for this gate.
    let ws = scratch_dir("registry-controls");
    write_scratch_gates(
        &ws,
        r#"schema = "frob.gates/1"
[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "control required"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0002", "NC-0001"]
"#,
    );
    let mut opts = RunOptions::for_scratch(ws.clone(), ws.join("receipts"));
    opts.filter = Some("GATE-GAUNT-01".to_owned());
    let run = |opts: &RunOptions, gate: &str, first, second| {
        let out = run_tier(&table, opts).expect("tier run");
        let (receipt, hash) = read_and_verify_receipt(&out.receipt_path).expect("verify receipt");
        assert_eq!(hash, out.receipt_hash);
        assert_eq!(receipt.gates.len(), 1);
        assert_eq!(receipt.gates[0].line, gate);
        assert_eq!(out.has_failure, gate == "fail");
        assert_eq!(receipt.controls.len(), 2);
        for (row, (id, outcome)) in receipt
            .controls
            .iter()
            .zip([("NC-0001", first), ("NC-0002", second)])
        {
            assert_eq!(row.id, id);
            assert_eq!(row.gate, "GATE-GAUNT-01");
            assert_eq!(row.outcome, outcome);
        }
        out.text_summary
    };
    use ControlRunOutcome::{Caught, Missed, NotYetDue, Stale};
    // Without a file, the missing second callback still blocks a pass.
    run(&opts, "not-eligible", Caught, Stale);

    let registry = ws.join(frob_conformance::controls::CONTROLS_PATH);
    let controls = r#"schema = "frob.gauntlet.controls/1"
[[control]]
id = "NC-0001"
seed = "KA-612"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "N24b-01:eval-preanalyze-unreachable-tie"
defect = "unreachable tie"
expect = "FROB-REF-532"
fixture = "fixtures/first.toml"
due = "M1"

[[control]]
id = "NC-0002"
seed = "KA-612"
gate = ["GATE-GAUNT-01"]
kind = "planted-input"
target = "N24b-01:eval-preanalyze-unreachable-tie"
defect = "unreachable tie"
expect = "FROB-REF-532"
fixture = "fixtures/second.toml"
due = "M2"
"#;
    write_file(&registry, controls);
    let tie = "# synthetic\nn = 64\nmargin = 0.05\n";
    write_file(&ws.join("fixtures/first.toml"), tie);
    // The hardcoded caught callback cannot override the M1 due date.
    let summary = run(&opts, "not-eligible", NotYetDue, NotYetDue);
    assert!(summary.contains("due=M1") && summary.contains("due=M2"));
    opts.milestone = Milestone::M1;
    run(&opts, "pass", Caught, NotYetDue);
    opts.milestone = Milestone::M2;
    run(&opts, "not-eligible", Caught, Stale);
    let second = ws.join("fixtures/second.toml");
    write_file(&second, "# synthetic\nn = invalid\nmargin = 0.05\n");
    run(&opts, "not-eligible", Caught, Stale);
    write_file(&second, "# synthetic\nn = 86\nmargin = 0.05\n");
    run(&opts, "fail", Caught, Missed);
    write_file(&second, tie);
    run(&opts, "pass", Caught, Caught);
    write_file(&registry, &controls.replace("FROB-REF-532", "FROB-REF-53"));
    run(&opts, "fail", Missed, Missed);

    // Neither a broken back-link nor a corrupt registry may fall back to callbacks.
    write_file(
        &registry,
        &controls.replace("GATE-GAUNT-01", "GATE-GAUNT-05"),
    );
    assert!(matches!(
        run_tier(&table, &opts),
        Err(RunError::Registry(_))
    ));
    write_file(&registry, "invalid [[");
    assert!(matches!(
        run_tier(&table, &opts),
        Err(RunError::Registry(_))
    ));
}

// ============================================================================
// 6. skip_counted_not_passed
// ============================================================================

#[test]
fn skip_counted_not_passed() {
    let table = sample_table();
    let ws = scratch_dir("skip-cuda");
    let mut opts = RunOptions::for_scratch(workspace_root(), ws.join("receipts"));
    opts.filter = Some("@cuda".to_owned());
    opts.devices = DeviceAvailability::from_spec("cpu");

    let out = run_tier(&table, &opts).expect("skip run completes");
    assert_eq!(out.receipt.counts.skipped, 1);
    assert_eq!(out.receipt.counts.pass, 0);
    assert_eq!(out.receipt.entries.len(), 1);
    assert_eq!(out.receipt.entries[0].id, "ka:KA-501@cuda");
    assert_eq!(out.receipt.entries[0].site, Site::Cuda);
    assert_eq!(out.receipt.entries[0].outcome, "skipped");
    assert_ne!(
        out.receipt.gates[0].line, "pass",
        "a skipped site must never yield a passing gate line"
    );
    assert_eq!(out.receipt.gates[0].line, "not-eligible");
}

/// The product suite runs a tier this way: a red row of any milestone must show, no control may
/// start (each can cost a build), and nothing may be left behind that looks like gate evidence.
#[test]
fn entries_only_shows_red_rows_without_controls_or_a_receipt() {
    static CONTROL_RAN: AtomicU64 = AtomicU64::new(0);
    fn count_control(_ctx: &mut Ctx) -> ControlRunOutcome {
        CONTROL_RAN.fetch_add(1, Ordering::Relaxed);
        ControlRunOutcome::Caught
    }
    fn unmet_bound(_ctx: &mut Ctx) -> Outcome {
        let mut measured = Measured::exact("rows", "3", "rows", "== 8");
        measured.met = false;
        Outcome::pass(measured)
    }
    const CONTROLS: &[ControlSpec] = &[ControlSpec {
        id: "NC-0001",
        gate: "GATE-GAUNT-01",
        run: count_control,
    }];
    let entry = |id, site, milestone, run| Entry {
        id,
        tier: Tier::G0Laws,
        site,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone,
        budget: Budget::DEFAULT,
        target_count: None,
        run,
    };
    let green = [
        entry("law:good@host", Site::Host, Milestone::M0, ok_entry),
        entry("law:device@cuda", Site::Cuda, Milestone::M0, ok_entry),
    ];
    let red = [
        green[0],
        green[1],
        entry(
            "law:late@referee",
            Site::Referee,
            Milestone::M8,
            fail_wrong_tol_referee,
        ),
        entry("law:bound@host", Site::Host, Milestone::M2, unmet_bound),
    ];
    let ws = scratch_dir("entries-only");
    let receipts = ws.join("receipts");
    let mut opts = RunOptions::for_scratch(ws.clone(), receipts.clone());
    opts.devices = DeviceAvailability::from_spec("cpu,referee");
    let table = |rows: &[Entry]| {
        TierTable::new(Tier::G0Laws, rows)
            .expect("table")
            .with_controls(CONTROLS)
    };

    let run = run_entries_only(&table(&green), &opts).expect("green table");
    assert_eq!((run.counts.pass, run.counts.skipped), (1, 1));
    assert!(run.failures.is_empty(), "{:?}", run.failures);

    let run = run_entries_only(&table(&red), &opts).expect("red table");
    assert_eq!(
        (run.counts.pass, run.counts.fail, run.counts.skipped),
        (1, 2, 1)
    );
    let shown = run.failures.join("\n");
    assert!(
        shown.contains("law:late@referee [referee]: referee tolerance"),
        "{shown}"
    );
    assert!(
        shown.contains("law:bound@host [host]: measured rows=3 rows failed"),
        "{shown}"
    );

    assert_eq!(CONTROL_RAN.load(Ordering::Relaxed), 0, "a control ran");
    assert!(!receipts.exists(), "a receipt was written");

    // The ordinary run of the same table does both, so the two checks above can fail.
    opts.filter = Some("law:good".to_owned());
    run_tier(&table(&green), &opts).expect("ordinary run");
    assert!(CONTROL_RAN.load(Ordering::Relaxed) > 0 && receipts.exists());
}

// ============================================================================
// 7. reduced_count_marked
// ============================================================================

#[test]
fn reduced_count_marked() {
    const ENTRIES: &[Entry] = &[Entry {
        id: "ch:large-budget@host",
        tier: Tier::G4Chaos,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: Some(10_000),
        run: count_aware_entry,
    }];
    let table = TierTable::new(Tier::G4Chaos, ENTRIES)
        .expect("table valid")
        .with_controls(&[ControlSpec {
            id: "NC-0001",
            gate: "GATE-GAUNT-01",
            run: ctrl_caught,
        }]);

    let ws = scratch_dir("reduced-count");

    // 1. Run at 1,000 (< target 10,000): entry carries reduced={count:1000, target:10000}
    //    and gate line carries reduced=true, and text summary prints `reduced: 1000 of 10000`.
    let mut opts_red = RunOptions::for_scratch(workspace_root(), ws.join("r_reduced"));
    opts_red.count_override = Some(1_000);
    let out_red = run_tier(&table, &opts_red).expect("reduced run completes");
    assert_eq!(
        out_red.receipt.entries[0].reduced,
        Some(ReducedCount {
            count: 1_000,
            target: 10_000,
        })
    );
    assert_eq!(out_red.receipt.gates[0].reduced, Some(true));
    assert!(
        out_red.text_summary.contains("reduced: 1000 of 10000"),
        "text summary must display reduced count: {}",
        out_red.text_summary
    );
    let raw_red = fs::read_to_string(&out_red.receipt_path).expect("read reduced json");
    assert!(raw_red.contains("\"reduced\":{\"count\":1000,\"target\":10000}"));
    assert!(raw_red.contains("\"reduced\":true"));

    // 2. Same entry at full count 10,000: carries NEITHER `reduced` field in struct or JSON.
    let mut opts_full = RunOptions::for_scratch(workspace_root(), ws.join("r_full"));
    opts_full.count_override = Some(10_000);
    let out_full = run_tier(&table, &opts_full).expect("full-count run completes");
    assert_eq!(out_full.receipt.entries[0].reduced, None);
    assert_eq!(out_full.receipt.gates[0].reduced, None);
    let raw_full = fs::read_to_string(&out_full.receipt_path).expect("read full json");
    assert!(
        !raw_full.contains("\"reduced\""),
        "full-count receipt must omit `reduced` everywhere, got: {raw_full}"
    );
}

// ============================================================================
// 8. level_series_exact (+ KA-501 docking grid exact rational known answer)
// ============================================================================

#[test]
fn level_series_exact() {
    let sum_500 = check_level_series_exact(500).expect("level series holds exactly up to m=500");
    // (1/20) * 500 / 501 = 25 / 501.
    assert_eq!(sum_500, r(25, 501));

    // Also verify docking grid known answer KA-501: 344 admitted, 217 excluded, 9 boundary.
    assert_eq!(evaluate_docking_grid_exact(), (344, 217, 9));
}

// ============================================================================
// 9. receipt_carries_stack_identity
// ============================================================================

#[test]
fn receipt_carries_stack_identity() {
    let table = sample_table();
    let ws = scratch_dir("stack-identity");
    let mut opts = RunOptions::for_scratch(workspace_root(), ws.join("receipts"));
    opts.filter = Some("law:level-series@host".to_owned());

    let out = run_tier(&table, &opts).expect("run succeeds");
    assert_eq!(out.receipt.stack_receipt, BUILT_UNDER.receipt.to_string());
    assert_eq!(out.receipt.stack_dev, BUILT_UNDER.dev);
    assert_eq!(out.receipt.build_identity, BUILD_IDENTITY_MODE);

    // Helper: write modified bytes under their own valid BLAKE3 filename so we test
    // schema/field validation rather than filename hash mismatch.
    let write_rehashed = |tag: &str, bytes: &[u8]| -> PathBuf {
        let h = hash_blob(bytes).to_hex();
        let p = ws.join(tag).join(format!("{h}.json"));
        fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
        fs::write(&p, bytes).expect("write rehashed receipt");
        p
    };

    let raw = fs::read_to_string(&out.receipt_path).expect("read valid receipt");

    // 1. Copy with `stack_receipt` removed must be rejected.
    let sr_kv = format!(",\"stack_receipt\":\"{}\"", out.receipt.stack_receipt);
    assert!(raw.contains(&sr_kv));
    let no_sr = raw.replace(&sr_kv, "");
    let p_no_sr = write_rehashed("no_sr", no_sr.as_bytes());
    let err_no_sr =
        read_and_verify_receipt(&p_no_sr).expect_err("missing stack_receipt must be rejected");
    assert!(
        matches!(err_no_sr, ReceiptError::InvalidField { ref field, .. } if field == "stack_receipt"),
        "expected InvalidField(stack_receipt), got: {err_no_sr}"
    );

    // 2. Copy with `stack_dev` removed must be rejected.
    let sd_kv = format!(",\"stack_dev\":{}", out.receipt.stack_dev);
    assert!(raw.contains(&sd_kv));
    let no_sd = raw.replace(&sd_kv, "");
    let p_no_sd = write_rehashed("no_sd", no_sd.as_bytes());
    let err_no_sd =
        read_and_verify_receipt(&p_no_sd).expect_err("missing stack_dev must be rejected");
    assert!(
        matches!(err_no_sd, ReceiptError::InvalidField { ref field, .. } if field == "stack_dev"),
        "expected InvalidField(stack_dev), got: {err_no_sd}"
    );

    // 3. Copy with `build_identity = "release"` must be rejected.
    let bad_bi = raw.replace(
        &format!("\"build_identity\":\"{}\"", out.receipt.build_identity),
        "\"build_identity\":\"release\"",
    );
    let p_bad_bi = write_rehashed("bad_bi", bad_bi.as_bytes());
    let err_bi = read_and_verify_receipt(&p_bad_bi)
        .expect_err("build_identity = \"release\" must be rejected");
    assert!(
        matches!(err_bi, ReceiptError::InvalidField { ref field, .. } if field == "build_identity"),
        "expected InvalidField(build_identity), got: {err_bi}"
    );
}

// ============================================================================
// 10. no_claim_only_for_reality
// ============================================================================

#[test]
fn no_claim_only_for_reality() {
    let ws = scratch_dir("no-claim-reality");
    write_scratch_gates(
        &ws,
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-REAL-01"
claim = "reality"
claim_id = "GATE-REAL-01"
section = "38.2"
threshold = "calibrated reality dataset"
milestone = "M0"
tier = ["G2:host"]
controls = ["NC-0001"]

[[gate]]
id = "GATE-KA-01"
claim = "known-answer"
claim_id = "GATE-KA-01"
section = "38.2"
threshold = "exact"
milestone = "M0"
tier = ["G1:host"]
controls = ["NC-0001"]
"#,
    );

    // 1. Reality gate with NoClaim -> `no-claim: no-dataset-admitted`, NO control line.
    const REAL_ENTRIES: &[Entry] = &[Entry {
        id: "par:reality-lane@host",
        tier: Tier::G2Parity,
        site: Site::Host,
        gates: &["GATE-REAL-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: no_claim_entry,
    }];
    let t_real = TierTable::new(Tier::G2Parity, REAL_ENTRIES)
        .expect("real table")
        .with_controls(&[ControlSpec {
            id: "NC-0001",
            gate: "GATE-REAL-01",
            run: ctrl_caught,
        }]);
    let out_real = run_tier(
        &t_real,
        &RunOptions::for_scratch(ws.clone(), ws.join("r_real")),
    )
    .expect("NoClaim on reality gate must succeed");
    assert_eq!(out_real.receipt.gates.len(), 1);
    assert_eq!(out_real.receipt.gates[0].id, "GATE-REAL-01");
    assert_eq!(
        out_real.receipt.gates[0].line,
        "no-claim: no-dataset-admitted"
    );
    assert!(
        out_real.receipt.controls.is_empty(),
        "NoClaim must carry no control outcome line"
    );
    assert!(!out_real.has_failure);

    // 2. Non-reality (`known-answer`) gate with NoClaim -> refused with `no-claim-on-non-reality`.
    const KA_ENTRIES: &[Entry] = &[Entry {
        id: "ka:bad-no-claim@host",
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        gates: &["GATE-KA-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: no_claim_entry,
    }];
    let t_ka = TierTable::new(Tier::G1KnownAnswers, KA_ENTRIES).expect("ka table");
    let err = run_tier(&t_ka, &RunOptions::for_scratch(ws.clone(), ws.join("r_ka")))
        .expect_err("NoClaim on known-answer gate must fail");
    assert_eq!(
        err,
        RunError::NoClaimOnNonReality {
            entry_id: "ka:bad-no-claim@host".to_owned(),
            gate_id: "GATE-KA-01".to_owned(),
            claim: "known-answer".to_owned(),
        }
    );
    let msg = err.to_string();
    assert!(
        msg.contains(HarnessReason::NoClaimOnNonReality.as_str())
            && msg.contains("ka:bad-no-claim@host")
            && msg.contains("GATE-KA-01"),
        "error message must name reason, entry, and gate: {msg}"
    );
}

// ============================================================================
// 11. receipt_path_last_line (+ G0 twice-on-one-machine determinism check)
// ============================================================================

#[test]
fn receipt_path_last_line() {
    let g0 = frob_conformance::tiers::builtins::g0_table().expect("g0 table");
    let ws = scratch_dir("last-line");
    let receipts_dir = ws.join("receipts");

    let mut opts = RunOptions::for_scratch(workspace_root(), receipts_dir);
    opts.filter = Some("law:level-series@host".to_owned());
    opts.seed = 42;

    let out1 = run_tier(&g0, &opts).expect("g0 run 1");
    let full_stdout = format!("{}{}\n", out1.text_summary, out1.receipt_stdout_line());
    let last_line = full_stdout.lines().last().expect("non-empty stdout");
    let path_str = last_line
        .strip_prefix("receipt: ")
        .expect("last stdout line must start with `receipt: `");
    let receipt_path = PathBuf::from(path_str);
    assert!(receipt_path.is_file(), "receipt path must exist on disk");
    let (verified, hash) =
        read_and_verify_receipt(&receipt_path).expect("receipt named by last line must verify");
    assert_eq!(hash, out1.receipt_hash);
    assert_eq!(verified.seed, 42);

    // Determinism lane: second G0 run with same seed produces byte-identical canonical
    // receipt modulo `started`, `wall_ms`, and `session`.
    let out2 = run_tier(&g0, &opts).expect("g0 run 2");
    let b1 = out1
        .receipt
        .without_run_ephemera()
        .to_canonical_bytes()
        .expect("canon 1");
    let b2 = out2
        .receipt
        .without_run_ephemera()
        .to_canonical_bytes()
        .expect("canon 2");
    assert_eq!(
        b1, b2,
        "two G0 runs with same seed/filter/commit must produce byte-identical receipts modulo started/wall_ms/session"
    );
}

#[test]
fn g0_construction_register_and_its_plants_share_a_receipt() {
    let table = frob_conformance::tiers::builtins::g0_table().expect("G0");
    let root = workspace_root();
    let bytes = fs::read(root.join("crates/frob-conformance/registry/constructions.toml")).unwrap();
    let mut opts = RunOptions::for_scratch(root, scratch_dir("d2-register"));
    opts.milestone = Milestone::M0;
    opts.filter = Some("doctrine:d2@host".to_owned());
    let out = run_tier(&table, &opts).expect("D-2 register run");
    let (receipt, _) = read_and_verify_receipt(&out.receipt_path).expect("D-2 receipt");
    assert!(!out.has_failure, "{}", out.text_summary);
    assert_eq!(receipt.entries.len(), 1);
    let entry = &receipt.entries[0];
    assert_eq!(entry.id, "doctrine:d2@host");
    assert_eq!(entry.outcome, "pass");
    let measured = entry.measured.as_ref().expect("register hash");
    assert_eq!(measured.value, hash_blob(&bytes).to_hex());
    assert!(measured.threshold.starts_with("rows=40 pending="));
    assert_eq!(receipt.gates.len(), 1);
    assert_eq!(receipt.gates[0].id, "GATE-GAUNT-01");
    assert_eq!(receipt.gates[0].line, "pass");
    for id in [
        "NC-0001", "NC-0449", "NC-0450", "NC-0451", "NC-0452", "NC-0453",
    ] {
        let line = receipt.controls.iter().find(|c| c.id == id).expect(id);
        assert_eq!(line.outcome, ControlRunOutcome::Caught, "{id}");
    }
}

#[test]
fn g1_wheel_loop_measures_the_actuator_before_the_mutation_is_due() {
    let table = frob_conformance::tiers::builtins::g1_table().expect("G1");
    let root = workspace_root();
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");
    let (controls, _) = Controls::load(&root).expect("load controls.toml");
    let gate_row = gates.get("GATE-ARENA-04").expect("GATE-ARENA-04 row");
    let mut opts = RunOptions::for_scratch(root, scratch_dir("wheel-loop"));
    opts.filter = Some("GATE-ARENA-04".to_owned());
    let out = run_tier(&table, &opts).expect("wheel-loop host run");
    let (receipt, _) = read_and_verify_receipt(&out.receipt_path).expect("verify wheel receipt");
    assert!(!out.has_failure, "{}", out.text_summary);
    assert_eq!(receipt.entries.len(), 1);
    let row = &receipt.entries[0];
    assert_eq!(row.id, "ka:KA-610@host");
    assert_eq!(row.outcome, "pass");
    assert_eq!(row.measured.as_ref().expect("radii").value, "0.9207/1.4820");

    let expected_ids: BTreeSet<&str> = gate_row.controls.iter().map(String::as_str).collect();
    let observed_ids: BTreeSet<&str> = receipt.controls.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(
        observed_ids, expected_ids,
        "GATE-ARENA-04 receipt controls must match registries/gates.toml"
    );
    assert_eq!(receipt.controls.len(), expected_ids.len());

    let nc0412 = receipt
        .controls
        .iter()
        .find(|c| c.id == "NC-0412")
        .expect("NC-0412 must appear in GATE-ARENA-04 receipt");
    assert_eq!(nc0412.outcome, ControlRunOutcome::NotYetDue);

    let run_milestone = opts.milestone;
    for line in &receipt.controls {
        let ctrl = controls
            .get(&line.id)
            .unwrap_or_else(|| panic!("control {} missing from controls.toml", line.id));
        let due_after_run = ctrl
            .due
            .as_deref()
            .and_then(Milestone::parse)
            .is_some_and(|due| due > run_milestone);
        if due_after_run {
            assert_eq!(
                line.outcome,
                ControlRunOutcome::NotYetDue,
                "{} (due {:?}) must be NotYetDue at {}",
                line.id,
                ctrl.due,
                run_milestone.as_str()
            );
        } else if ctrl.state == ControlState::Obligation {
            assert_eq!(
                line.outcome,
                ControlRunOutcome::Obligation,
                "{} (obligation, due {:?}) must report Obligation at {}",
                line.id,
                ctrl.due,
                run_milestone.as_str()
            );
        } else {
            assert_eq!(
                line.outcome,
                ControlRunOutcome::Caught,
                "{} (runnable, due {:?}) must be Caught at {}",
                line.id,
                ctrl.due,
                run_milestone.as_str()
            );
        }
    }
    assert_eq!(receipt.gates[0].line, "not-eligible");
}

#[test]
fn all_six_builtin_tiers_run_and_emit_valid_receipts() {
    let tables = all_builtin_tables().expect("all six builtin tables");
    assert_eq!(tables.len(), 6);
    let ws = scratch_dir("all-six-tiers");
    let gates = GateRegistry::load(&workspace_root()).expect("load registries/gates.toml");
    for (tier, table) in &tables {
        let mut opts = RunOptions::for_scratch(
            workspace_root(),
            ws.join(format!("receipts_{}", tier.target_name())),
        );
        opts.seed = 7;
        let out = run_tier(table, &opts)
            .unwrap_or_else(|e| panic!("tier {} failed to run: {e}", tier.target_name()));
        assert!(
            !out.has_failure,
            "tier {} reported failure: {}",
            tier.target_name(),
            out.text_summary
        );
        let (verified, hash) =
            read_and_verify_receipt(&out.receipt_path).expect("receipt must verify");
        assert_eq!(hash, out.receipt_hash);
        assert_eq!(verified.tier, *tier);
        assert_eq!(verified.stack_receipt, BUILT_UNDER.receipt.to_string());
        assert_eq!(verified.stack_dev, BUILT_UNDER.dev);
        assert_eq!(verified.build_identity, BUILD_IDENTITY_MODE);
        // A built-in entry may already run for a later gate (KA-781 measures the M1 gate
        // GATE-WS-02 and reports an obligation until its row is registered); the claim
        // here is about the gates due at M0.
        let m0_gates: Vec<_> = verified
            .gates
            .iter()
            .filter(|g| gates.get(&g.id).is_some_and(|row| row.milestone == "M0"))
            .collect();
        assert!(
            m0_gates.iter().all(|g| g.line == "pass"),
            "all built-in M0 gates in {} must pass with caught controls, got {:?}",
            tier.target_name(),
            verified.gates
        );
    }
}

fn ctrl_stale(_ctx: &mut Ctx) -> ControlRunOutcome {
    ControlRunOutcome::Stale
}

#[test]
fn stale_control_makes_gate_not_eligible_even_with_caught_peer() {
    const ENTRIES: &[Entry] = &[Entry {
        id: "law:level-series@host",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001", "NC-0002"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_level_series_host,
    }];
    let table = TierTable::new(Tier::G0Laws, ENTRIES)
        .expect("table valid")
        .with_controls(&[
            ControlSpec {
                id: "NC-0001",
                gate: "GATE-GAUNT-01",
                run: ctrl_caught,
            },
            ControlSpec {
                id: "NC-0002",
                gate: "GATE-GAUNT-01",
                run: ctrl_stale,
            },
        ]);
    let ws = scratch_dir("stale-ctrl");
    write_scratch_gates(
        &ws,
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "control required"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001", "NC-0002"]
"#,
    );
    let out = run_tier(
        &table,
        &RunOptions::for_scratch(ws.clone(), ws.join("receipts")),
    )
    .expect("run completes");
    assert_eq!(out.receipt.gates[0].line, "not-eligible");
    assert_eq!(out.receipt.controls[0].outcome, ControlRunOutcome::Caught);
    assert_eq!(out.receipt.controls[1].outcome, ControlRunOutcome::Stale);
    assert!(!out.has_failure);
}

fn run_unmet_measured(_ctx: &mut Ctx) -> Outcome {
    Outcome::pass(Measured::bounded(
        "max_err",
        "2.0",
        "rad",
        CmpOp::Le,
        "1.0",
        false,
    ))
}

#[test]
fn unmet_measured_bound_downgrades_pass_to_fail_in_entries_and_counts() {
    const ENTRIES: &[Entry] = &[Entry {
        id: "law:unmet-bound@host",
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &["GATE-GAUNT-01"],
        controls: &["NC-0001"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_unmet_measured,
    }];
    let table = TierTable::new(Tier::G0Laws, ENTRIES)
        .expect("table valid")
        .with_controls(&[ControlSpec {
            id: "NC-0001",
            gate: "GATE-GAUNT-01",
            run: ctrl_caught,
        }]);
    let ws = scratch_dir("unmet-measured");
    write_scratch_gates(
        &ws,
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-01"
claim = "known-answer"
claim_id = "INV-GAUNT-02"
section = "38.15"
threshold = "max_err <= 1.0"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0001"]
"#,
    );
    let out = run_tier(
        &table,
        &RunOptions::for_scratch(ws.clone(), ws.join("receipts")),
    )
    .expect("run completes");
    assert_eq!(out.receipt.entries[0].outcome, "fail");
    assert!(
        out.receipt.entries[0]
            .first_diff
            .as_deref()
            .is_some_and(|d| d.contains("max_err") && d.contains("failed threshold")),
        "unmet measurement must synthesize first_diff: {:?}",
        out.receipt.entries[0].first_diff
    );
    assert_eq!(out.receipt.counts.pass, 0);
    assert_eq!(out.receipt.counts.fail, 1);
    assert_eq!(out.receipt.gates[0].line, "fail");
    assert!(out.has_failure);
}

#[test]
fn corrupt_gates_registry_fails_closed() {
    let table = sample_table();
    let ws = scratch_dir("corrupt-gates");
    write_scratch_gates(&ws, "this is not valid toml [[[\n");
    let mut opts = RunOptions::for_scratch(ws.clone(), ws.join("receipts"));
    opts.filter = Some("law:level-series@host".to_owned());
    let err = run_tier(&table, &opts).expect_err("corrupt registries/gates.toml must fail closed");
    assert!(
        matches!(err, RunError::Registry(_)),
        "expected RunError::Registry, got {err:?}"
    );
}

#[test]
fn extra_args_rejected_on_core_filters_and_unknown_g4_flags() {
    let table = sample_table();
    let ws = scratch_dir("extra-args");

    // 1. Core gate filter with trailing typo arg must fail closed.
    let mut opts_core = RunOptions::for_scratch(ws.clone(), ws.join("r1"));
    opts_core.filter = Some("GATE-GAUNT-01".to_owned());
    opts_core.extra_args = vec!["--counts".to_owned(), "10".to_owned()];
    let err_core =
        select_entries(&table, &opts_core).expect_err("core filter must reject extra_args");
    assert!(
        matches!(err_core, SelectError::InvalidFilter { .. }),
        "expected InvalidFilter, got {err_core:?}"
    );

    // 2. Unfiltered milestone run with unexpected extra_args must fail closed.
    let mut opts_none = RunOptions::for_scratch(ws.clone(), ws.join("r2"));
    opts_none.extra_args = vec!["--bogus".to_owned()];
    let err_none =
        select_entries(&table, &opts_none).expect_err("default milestone must reject extra_args");
    assert!(
        matches!(err_none, SelectError::InvalidFilter { .. }),
        "expected InvalidFilter, got {err_none:?}"
    );

    // 3. G4 family extension rejects unknown extra flags instead of ignoring them.
    let g4 = g4_table().expect("g4 table");
    let mut opts_g4 = RunOptions::for_scratch(ws.clone(), ws.join("r3"));
    opts_g4.filter = Some("receipt-tamper@host".to_owned());
    opts_g4.extra_args = vec!["--counts".to_owned(), "8".to_owned()];
    let err_g4 = select_entries(&g4, &opts_g4).expect_err("G4 extension must reject unknown flags");
    assert!(
        matches!(err_g4, SelectError::ExtensionError { ref detail, .. } if detail.contains("--counts")),
        "expected ExtensionError naming --counts, got {err_g4:?}"
    );
}

fn dummy_ext(
    _arg: &str,
    _extra: &[String],
    _table: &TierTable,
) -> Result<FilterResolution, String> {
    Ok(FilterResolution {
        entry_ids: Vec::new(),
        count_override: None,
    })
}

#[test]
fn duplicate_extension_name_or_fallback_prefix_rejected() {
    let base = TierTable::new(Tier::G0Laws, &[]).expect("empty table");
    let dup_fallback = base.clone().with_extensions(&[
        FilterExtension {
            name: "fb-1",
            prefix: "",
            resolve: dummy_ext,
        },
        FilterExtension {
            name: "fb-2",
            prefix: "",
            resolve: dummy_ext,
        },
    ]);
    assert_eq!(
        dup_fallback.expect_err("two fallback extensions must fail"),
        TableError::DuplicateExtensionPrefix {
            prefix: String::new(),
        }
    );

    let dup_name = base.with_extensions(&[
        FilterExtension {
            name: "same-name",
            prefix: "a:",
            resolve: dummy_ext,
        },
        FilterExtension {
            name: "same-name",
            prefix: "b:",
            resolve: dummy_ext,
        },
    ]);
    assert_eq!(
        dup_name.expect_err("duplicate extension name must fail"),
        TableError::DuplicateExtensionName {
            name: "same-name".to_owned(),
        }
    );
}

#[test]
fn reduced_count_zero_rejected_by_receipt_canonicalizer() {
    let table = sample_table();
    let ws = scratch_dir("reduced-zero");
    let mut opts = RunOptions::for_scratch(workspace_root(), ws.join("receipts"));
    opts.filter = Some("law:level-series@host".to_owned());
    let mut receipt = run_tier(&table, &opts).expect("baseline run").receipt;
    receipt.entries[0].reduced = Some(ReducedCount {
        count: 0,
        target: 100,
    });
    let err = receipt
        .to_canonical_bytes()
        .expect_err("reduced count 0 must be rejected");
    assert!(
        matches!(err, ReceiptError::InvalidField { ref field, .. } if field.ends_with(".reduced")),
        "expected InvalidField(*.reduced), got {err:?}"
    );
}

#[test]
fn nc_0002_runs_real_controls_validator_against_fixture() {
    let mut ctx = Ctx {
        seed: 0,
        tier: Tier::G2Parity,
        site: Site::Host,
        milestone: Milestone::M0,
        workspace_root: workspace_root(),
        requested_count: None,
        target_count: None,
    };
    assert_eq!(
        run_control_nc_0002(&mut ctx),
        ControlRunOutcome::Caught,
        "NC-0002 must catch missing fixture header via controls::validate on live repo"
    );

    // Negative check: if the referenced fixture file actually exists with a valid
    // `# synthetic` header inside a scratch workspace, controls::validate finds no
    // FixtureMissing and NC-0002 honestly reports Missed (proving it is not hardcoded).
    let ws = scratch_dir("nc0002-positive-override");
    write_file(
        &ws.join("fixtures/gauntlet/v0_missing_fixture_header.toml"),
        r#"# synthetic
schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0002"
seed = "GATE-GAUNT-05"
gate = ["GATE-GAUNT-05"]
kind = "planted-input"
target = "frob-conformance::controls::validate"
defect = "planted fixture path with missing file / header on an active gate"
expect = "controls validator fails with fixture-missing"
fixture = "fixtures/gauntlet/present_valid_header.toml"
due = "M0"
state = "runnable"
"#,
    );
    write_file(
        &ws.join("fixtures/gauntlet/present_valid_header.toml"),
        "# synthetic\nvalue = 1\n",
    );
    let mut ctx_present = Ctx {
        workspace_root: ws,
        ..ctx
    };
    assert_eq!(
        run_control_nc_0002(&mut ctx_present),
        ControlRunOutcome::Missed,
        "when fixture exists with valid header, real controls::validate must report Missed"
    );
}

#[test]
fn mixed_no_claim_and_pass_on_reality_gate_is_not_eligible() {
    const MIXED_ENTRIES: &[Entry] = &[
        Entry {
            id: "par:reality-mixed@host",
            tier: Tier::G2Parity,
            site: Site::Host,
            gates: &["GATE-REAL-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: run_level_series_host,
        },
        Entry {
            id: "par:reality-mixed@referee",
            tier: Tier::G2Parity,
            site: Site::Referee,
            gates: &["GATE-REAL-01"],
            controls: &["NC-0001"],
            milestone: Milestone::M0,
            budget: Budget::DEFAULT,
            target_count: None,
            run: no_claim_entry,
        },
    ];
    let ws = scratch_dir("mixed-no-claim");
    write_scratch_gates(
        &ws,
        r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-REAL-01"
claim = "reality"
claim_id = "GATE-REAL-01"
section = "38.2"
threshold = "calibrated reality dataset"
milestone = "M0"
tier = ["G2:host", "G2:referee"]
controls = ["NC-0001"]
"#,
    );
    let table = TierTable::new(Tier::G2Parity, MIXED_ENTRIES)
        .expect("mixed table")
        .with_controls(&[ControlSpec {
            id: "NC-0001",
            gate: "GATE-REAL-01",
            run: ctrl_caught,
        }]);
    let out = run_tier(
        &table,
        &RunOptions::for_scratch(ws.clone(), ws.join("receipts")),
    )
    .expect("mixed reality run completes");
    assert_eq!(out.receipt.entries.len(), 2);
    assert_eq!(out.receipt.entries[0].outcome, "pass");
    assert_eq!(out.receipt.entries[1].outcome, "no-claim");
    assert_eq!(
        out.receipt.gates[0].line, "not-eligible",
        "partial NoClaim on a reality gate must never yield pass"
    );
    assert!(!out.has_failure);
}
