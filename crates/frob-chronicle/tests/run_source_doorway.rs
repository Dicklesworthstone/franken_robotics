#![forbid(unsafe_code)]

//! Chronicle `FsqliteLedger` integration tests for `frob_chronicle::run_source::ChronicleRunSource`
//! and `frob_arena::runner::issue_tested_scorecard_claim` (`RC2-06`).

use std::path::PathBuf;

use frob_arena::registry::SplitPartition;
use frob_arena::runner::{DoorwayRefusalCode, RunId, issue_tested_scorecard_claim};
use frob_chronicle::m0::{self, TableId};
use frob_chronicle::run_source::{ChronicleRunSource, load_recorded_scorecard};
use frob_core::evidence::{ConditionFlag, DetClass, EvidenceClass, FlagSet, TierMeet};
use frob_core::id::hash_blob;

fn temp_ledger_path(label: &str) -> PathBuf {
    let trace = m0::new_trace(m0::unix_ms()).expect("trace id");
    let dir = std::env::temp_dir().join(format!("frob-rc2-06-{label}-{trace}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("ledger.db")
}

fn write_run_and_episodes(
    path: &std::path::Path,
    schema: &str,
    standing: &str,
    state: &str,
    design: &str,
    controller: &str,
    worlds: u32,
) -> RunId {
    let manifest = format!(
        "{{\"controller_id\":\"{controller}\",\"design\":\"{design}\",\"run_seed\":\"1\",\"schema\":\"{schema}\",\"standing\":\"{standing}\",\"task\":\"{design}\",\"tier\":\"referee\",\"worlds\":{worlds}}}"
    );
    let run_digest = hash_blob(manifest.as_bytes()).to_hex();
    let run_id_str = format!("r:{run_digest}");
    let run_row = format!(
        "{{\"manifest\":{manifest},\"run_digest\":\"{run_digest}\",\"run_id\":\"{run_id_str}\",\"state\":\"{state}\"}}"
    );

    let mut ledger = m0::open(path).expect("open ledger");
    let mut txn = ledger.begin().expect("begin");
    txn.put(TableId::Run, run_id_str.as_bytes(), run_row.as_bytes())
        .expect("put run");

    for w in 0..worlds {
        let state_digest = hash_blob(format!("state:{run_id_str}:{w}").as_bytes()).to_hex();
        let trace = format!(
            "{{\"episode\":0,\"fork\":0,\"namespace\":0,\"run_seed\":\"1\",\"state_digest\":\"{state_digest}\",\"world\":{w}}}"
        );
        let trace_digest = hash_blob(trace.as_bytes()).to_hex();
        let ep_row = format!(
            "{{\"controller_id\":\"{controller}\",\"run_id\":\"{run_id_str}\",\"trace\":{trace},\"verdict\":{{\"episode\":0,\"outcome\":\"satisfied\",\"return\":1,\"schema\":\"frob.verdict/1\",\"trace_digest\":\"{trace_digest}\",\"world\":{w}}}}}"
        );
        let key = format!("{run_id_str}/{w}/0");
        txn.put(TableId::Episode, key.as_bytes(), ep_row.as_bytes())
            .expect("put episode");
    }
    txn.commit().expect("commit");
    RunId::new(run_id_str).expect("run id")
}

/// The rows are written by hand above, and their manifest calls itself a referee run. No engine ran.
#[test]
fn invented_referee_rows_stay_estimated_and_tampering_refuses_naming_row() {
    let path = temp_ledger_path("referee");
    let run_id = write_run_and_episodes(
        &path,
        "frob.run/1",
        "referee",
        "completed",
        "threshold-cart-60",
        "c:cart-ctrl-1",
        3,
    );

    let ledger = m0::open(&path).expect("reopen");
    let recorded = load_recorded_scorecard(
        &ledger,
        "rc2-06-referee",
        &run_id,
        SplitPartition::ConfirmHeldOut,
        false,
    )
    .expect("load recorded scorecard");

    let verdict = issue_tested_scorecard_claim(
        recorded.clone(),
        &ChronicleRunSource::new(&ledger),
        None,
        TierMeet::Referee,
        DetClass::D0Exact,
        FlagSet::new(),
    )
    .expect("rows that agree still give a claim");
    assert_eq!(verdict.claim.class(), EvidenceClass::Estimated);
    drop(ledger);

    // 1. Tamper stored verdict on world 1 -> VerdictMismatch at row 1.
    {
        let mut ledger = m0::open(&path).expect("open for verdict tamper");
        let ep_key = format!("{}/1/0", run_id.as_str());
        let orig = String::from_utf8(
            ledger
                .get_committed(TableId::Episode, ep_key.as_bytes())
                .expect("get")
                .expect("present"),
        )
        .expect("utf8");
        let tampered = orig.replacen("\"outcome\":\"satisfied\"", "\"outcome\":\"violated\"", 1);
        let mut txn = ledger.begin().expect("begin");
        txn.put(TableId::Episode, ep_key.as_bytes(), tampered.as_bytes())
            .expect("put");
        txn.commit().expect("commit");

        let err = issue_tested_scorecard_claim(
            recorded.clone(),
            &ChronicleRunSource::new(&ledger),
            None,
            TierMeet::Referee,
            DetClass::D0Exact,
            FlagSet::new(),
        )
        .expect_err("tampered verdict must refuse");
        assert_eq!(err.code, DoorwayRefusalCode::VerdictMismatch);
        assert_eq!(err.row_index, 1);
        assert_eq!(err.task_name, "threshold-cart-60");

        // Restore world 1 verdict for the next tamper test.
        let mut txn = ledger.begin().expect("begin restore");
        txn.put(TableId::Episode, ep_key.as_bytes(), orig.as_bytes())
            .expect("restore");
        txn.commit().expect("commit restore");
    }

    // 2. Tamper stored trace_digest on world 2 -> TraceDigestMismatch at row 2.
    {
        let mut ledger = m0::open(&path).expect("open for trace tamper");
        let ep_key = format!("{}/2/0", run_id.as_str());
        let orig = String::from_utf8(
            ledger
                .get_committed(TableId::Episode, ep_key.as_bytes())
                .expect("get")
                .expect("present"),
        )
        .expect("utf8");
        let orig_digest = recorded.tasks()[0].episodes[2].trace_digest.to_hex();
        let fake_digest = hash_blob(b"tampered-world-2").to_hex();
        let tampered = orig.replacen(&orig_digest, &fake_digest, 1);
        let mut txn = ledger.begin().expect("begin");
        txn.put(TableId::Episode, ep_key.as_bytes(), tampered.as_bytes())
            .expect("put");
        txn.commit().expect("commit");

        let err = issue_tested_scorecard_claim(
            recorded.clone(),
            &ChronicleRunSource::new(&ledger),
            None,
            TierMeet::Referee,
            DetClass::D0Exact,
            FlagSet::new(),
        )
        .expect_err("tampered trace_digest must refuse");
        assert_eq!(err.code, DoorwayRefusalCode::TraceDigestMismatch);
        assert_eq!(err.row_index, 2);

        // Restore world 2.
        let mut txn = ledger.begin().expect("begin restore");
        txn.put(TableId::Episode, ep_key.as_bytes(), orig.as_bytes())
            .expect("restore");
        txn.commit().expect("commit restore");
    }

    // 3. Tamper stored design_id -> DesignMismatch at row 0.
    {
        let mut ledger = m0::open(&path).expect("open for design tamper");
        let orig = String::from_utf8(
            ledger
                .get_committed(TableId::Run, run_id.as_str().as_bytes())
                .expect("get")
                .expect("present"),
        )
        .expect("utf8");
        let tampered = orig.replacen(
            "\"design\":\"threshold-cart-60\"",
            "\"design\":\"threshold-cart-75\"",
            1,
        );
        let mut txn = ledger.begin().expect("begin");
        txn.put(
            TableId::Run,
            run_id.as_str().as_bytes(),
            tampered.as_bytes(),
        )
        .expect("put");
        txn.commit().expect("commit");

        let err = issue_tested_scorecard_claim(
            recorded,
            &ChronicleRunSource::new(&ledger),
            None,
            TierMeet::Referee,
            DetClass::D0Exact,
            FlagSet::new(),
        )
        .expect_err("tampered design_id must refuse");
        assert_eq!(err.code, DoorwayRefusalCode::DesignMismatch);
        assert_eq!(err.row_index, 0);
    }
}

#[test]
fn two_latch_synthetic_fixture_run_is_accepted_but_capped_at_estimated() {
    let path = temp_ledger_path("two-latch-synthetic");
    let run_id = write_run_and_episodes(
        &path,
        "frob.fixture.run/1",
        "synthetic",
        "completed",
        "two-latch",
        "c:latch-in-law",
        4,
    );

    let ledger = m0::open(&path).expect("reopen");
    let recorded = load_recorded_scorecard(
        &ledger,
        "two-latch-battery",
        &run_id,
        SplitPartition::Tune,
        false,
    )
    .expect("load two-latch scorecard");

    let verdict = issue_tested_scorecard_claim(
        recorded,
        &ChronicleRunSource::new(&ledger),
        None,
        TierMeet::Referee,
        DetClass::D0Exact,
        FlagSet::new(),
    )
    .expect("verified two-latch fixture run succeeds at Estimated");
    assert_eq!(verdict.claim.class(), EvidenceClass::Estimated);
    assert!(
        verdict
            .claim
            .conditions()
            .contains(ConditionFlag::OriginSynthetic)
    );
}
