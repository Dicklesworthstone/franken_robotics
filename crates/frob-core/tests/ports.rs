//! Unit tests for `frob_core::ports` (bead N34-06).
//!
//! Tests use `RefusalCode::FrobRef881` (already raised by `frob-core`'s own
//! `ClaimProduct::combine`, BD-005) while verifying that `crates/frob-core/src/ports.rs`
//! itself names no refusal code.

use std::fs;
use std::path::Path;

use frob_core::evidence::{ClaimKind, DetClass, EvidenceClass};
use frob_core::graph_id::{EvidenceId, EvidenceKind, TraceId};
use frob_core::id::hash_blob;
use frob_core::ports::null::{FixedJob, NullCertificates, NullEvidence, NullTrace};
use frob_core::ports::{
    BudgetView, Cancelled, CertificateSink, ColumnChunk, ColumnCursor, Cost, EvidenceRecord,
    EvidenceSink, JobContext, ProofObjectRef, RunRef, SYNTHETIC_LABEL, StreamRef, Tick, TickRange,
    TraceSource, WorldAddr,
};
use frob_core::proof::{
    Binder, Cell, CellRef, ChartId, Establishes, Expected, Horizon, PartitionCell,
    PartitionPayload, PolicyClassDigest, ProofKind, ProofObject, ProofPayload, ProofRef, Support,
    TopologyId, Var,
};
use frob_core::qty::Time;
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};

fn sample_refusal(pointer: &str, message: &str, detail: Option<&str>) -> Refusal {
    let base = Refusal::new(
        RefusalCode::FrobRef881,
        message,
        pointer,
        "observed-test-state",
        "required-test-state",
        "s",
        RetryPolicy::AfterChange,
        vec![
            Repair::new("Attach the backing service implementation"),
            Repair::with_detail("Inspect test configuration", "see N34-06"),
        ],
    )
    .with_affected_claims(vec!["clm:synthetic-test".to_owned()]);
    match detail {
        Some(d) => base.with_detail(d),
        None => base,
    }
}

fn sample_proof_object() -> ProofObject {
    let cell = Cell::new(
        TopologyId::new("flat-synthetic").expect("topology id"),
        ChartId::new("chart-0").expect("chart id"),
        Vec::new(),
        Vec::new(),
    )
    .expect("cell");
    let establishes = Establishes::new(
        vec![Binder::ForAll {
            var: Var::new("w").expect("var"),
        }],
        Horizon::Static,
        PolicyClassDigest::new(hash_blob(b"synthetic-policy-class")),
        cell.clone(),
    )
    .expect("establishes");
    let payload = ProofPayload::Partition(PartitionPayload {
        region: cell.clone(),
        sub_cells: vec![PartitionCell {
            cell,
            proof: ProofRef::new("proof-sub-0").expect("sub proof ref"),
        }],
    });
    ProofObject::new(
        ProofRef::new("proof-root-0").expect("root proof ref"),
        ProofKind::Partition,
        CellRef::new("cell-0").expect("cell ref"),
        establishes,
        payload,
        Vec::new(),
        Vec::new(),
        Vec::new(),
        Support::empty(),
        Expected::inner_certified(),
    )
    .expect("valid plain proof object")
}

#[test]
fn null_evidence_returns_content_id() {
    let sink = NullEvidence::new();
    assert_eq!(sink.label(), SYNTHETIC_LABEL);

    let inputs = [hash_blob(b"design-a"), hash_blob(b"world-b")];
    let item = EvidenceRecord::new(
        EvidenceKind::AnalysisResult,
        ClaimKind::KnownAnswer,
        EvidenceClass::Tested,
        DetClass::D0Exact,
        &inputs,
        42,
        b"canonical-payload-bytes",
    );

    let first = sink.record(item).expect("first null evidence record");
    let second = sink.record(item).expect("second null evidence record");
    assert_eq!(first, second);
    assert_eq!(first.to_string(), second.to_string());
    assert!(first.to_string().starts_with(EvidenceId::PREFIX));

    // NullEvidence labels the touched record as `synthetic`.
    assert!(!item.is_synthetic());
    let expected_synthetic_id = item.as_synthetic().evidence_id();
    assert_eq!(first, expected_synthetic_id);
    assert_ne!(
        first,
        item.evidence_id(),
        "synthetic label must distinguish null-sink evidence from non-synthetic evidence"
    );

    // Changing any semantic field changes the derived content ID.
    let diff_seed = EvidenceRecord { seed: 43, ..item };
    let diff_payload = EvidenceRecord {
        payload: b"other-payload-bytes",
        ..item
    };
    let diff_kind = EvidenceRecord {
        kind: EvidenceKind::Receipt,
        ..item
    };
    let diff_claim = EvidenceRecord {
        claim_kind: ClaimKind::Parity,
        ..item
    };
    let diff_class = EvidenceRecord {
        evidence_class: EvidenceClass::Estimated,
        ..item
    };
    let diff_det = EvidenceRecord {
        det_class: DetClass::D1CrossBackend,
        ..item
    };
    let other_inputs = [hash_blob(b"design-a"), hash_blob(b"world-c")];
    let diff_inputs = EvidenceRecord {
        inputs: &other_inputs,
        ..item
    };

    for (label, altered) in [
        ("seed", diff_seed),
        ("payload", diff_payload),
        ("kind", diff_kind),
        ("claim_kind", diff_claim),
        ("evidence_class", diff_class),
        ("det_class", diff_det),
        ("inputs", diff_inputs),
    ] {
        let id = sink.record(altered).expect("altered record");
        assert_ne!(id, first, "EvidenceId must change when `{label}` changes");
    }
}

#[test]
fn null_trace_refuses_by_name() {
    let expected = sample_refusal(
        "/ports/trace_source",
        "no trace store attached",
        Some("null-trace-source"),
    );
    let source = NullTrace::refusing(expected.clone());
    assert_eq!(source.label(), SYNTHETIC_LABEL);
    assert_eq!(source.refusal(), &expected);

    let run = RunRef::from_digest(hash_blob(b"run-1"));
    let world = WorldAddr::new(7);
    let tick = Tick::new(128);
    let stream = StreamRef::new("state.q");
    let range = TickRange::new(Tick::new(0), Tick::new(128));

    let snap_err = source
        .snapshot(run, world, tick)
        .expect_err("NullTrace::snapshot must refuse");
    assert_eq!(snap_err, expected);
    assert_eq!(snap_err.to_json(), expected.to_json());

    let col_err = source
        .columns(run, world, stream, range)
        .expect_err("NullTrace::columns must refuse");
    assert_eq!(col_err, expected);
    assert_eq!(col_err.to_json(), expected.to_json());
}

#[test]
fn null_certificates_refuse() {
    let expected = sample_refusal(
        "/ports/certificate_sink",
        "no certificate bundle writer attached",
        Some("null-certificate-sink"),
    );
    let sink = NullCertificates::refusing(expected.clone());
    assert_eq!(sink.label(), SYNTHETIC_LABEL);
    assert_eq!(sink.refusal(), &expected);

    let proof = sample_proof_object();
    let err = sink
        .submit(ProofObjectRef::new(&proof))
        .expect_err("NullCertificates::submit must refuse");
    assert_eq!(err, expected);
    assert_eq!(err.to_json(), expected.to_json());
}

#[test]
fn fixed_job_cancel_is_observed_at_checkpoint() {
    let refusal = sample_refusal("/job/budget", "budget exhausted", None);
    let trace_id = TraceId::from_parts(1_700_000_000_000, 0x1234_5678_9ABC_DEF0_1234);
    let job = FixedJob::new(BudgetView::uniform(Time::new(10.0)), refusal).with_trace_id(trace_id);

    assert_eq!(job.label(), SYNTHETIC_LABEL);
    assert_eq!(job.trace_id(), trace_id);
    assert!(!job.is_cancelled());
    assert_eq!(job.checkpoint(), Ok(()));

    job.cancel();
    assert!(job.is_cancelled());
    assert_eq!(job.checkpoint(), Err(Cancelled));
    assert_eq!(job.checkpoint(), Err(Cancelled));
}

#[test]
fn fixed_job_budget_stops() {
    let zero_refusal = sample_refusal(
        "/job/budget",
        "budget exhausted at zero",
        Some("budget-zero"),
    );
    let zero_job = FixedJob::new(BudgetView::zero(), zero_refusal.clone());
    assert!(zero_job.budget().is_zero());

    let err_zero_pos = zero_job
        .charge(Cost::wall(Time::new(1.0)))
        .expect_err("zero budget must refuse positive charge");
    assert_eq!(err_zero_pos, zero_refusal);
    assert_eq!(err_zero_pos.to_json(), zero_refusal.to_json());

    let err_zero_zero = zero_job
        .charge(Cost::zero())
        .expect_err("zero budget must refuse even zero charge");
    assert_eq!(err_zero_zero, zero_refusal);

    // Budget of 2 units admits two charges of 1 and refuses the third unchanged.
    let exhausted_refusal = sample_refusal(
        "/job/budget",
        "budget exhausted after two units",
        Some("two-unit-budget"),
    );
    let job = FixedJob::new(
        BudgetView::uniform(Time::new(2.0)),
        exhausted_refusal.clone(),
    );
    let unit = Cost::uniform(Time::new(1.0));

    job.charge(unit).expect("first charge of 1 must succeed");
    assert_eq!(job.budget(), BudgetView::uniform(Time::new(1.0)));

    job.charge(unit).expect("second charge of 1 must succeed");
    assert_eq!(job.budget(), BudgetView::zero());

    let third_err = job.charge(unit).expect_err("third charge of 1 must refuse");
    assert_eq!(third_err, exhausted_refusal);
    assert_eq!(third_err.to_json(), exhausted_refusal.to_json());
    assert_eq!(job.budget(), BudgetView::zero());

    // Partial multi-axis overflow refuses without mutating remaining axes.
    let partial_refusal = sample_refusal("/job/budget", "cpu axis exhausted", None);
    let mixed = FixedJob::new(
        BudgetView::new(
            Time::new(5.0),
            Time::new(0.5),
            Time::new(5.0),
            Time::new(5.0),
        ),
        partial_refusal.clone(),
    );
    let overflow_err = mixed
        .charge(Cost::new(
            Time::new(1.0),
            Time::new(1.0),
            Time::new(0.0),
            Time::new(0.0),
        ))
        .expect_err("exceeding cpu_core axis must refuse");
    assert_eq!(overflow_err, partial_refusal);
    assert_eq!(
        mixed.budget(),
        BudgetView::new(
            Time::new(5.0),
            Time::new(0.5),
            Time::new(5.0),
            Time::new(5.0),
        ),
        "refused charge must not partially deduct any axis"
    );
}

#[test]
#[allow(clippy::result_large_err)]
fn ports_are_object_safe() {
    fn use_evidence(
        sink: &dyn EvidenceSink,
        item: EvidenceRecord<'_>,
    ) -> Result<EvidenceId, Refusal> {
        sink.record(item)
    }
    fn use_trace(
        source: &dyn TraceSource,
        run: RunRef,
        world: WorldAddr,
        tick: Tick,
    ) -> Result<usize, Refusal> {
        let _ = source.snapshot(run, world, tick)?;
        let cursor = source.columns(
            run,
            world,
            StreamRef::from("state.q"),
            TickRange::new(Tick::new(0), tick),
        )?;
        Ok(cursor.count())
    }
    fn use_job(ctx: &dyn JobContext) -> Result<(BudgetView, TraceId), Refusal> {
        if ctx.checkpoint().is_ok() {
            ctx.charge(Cost::wall(Time::new(1.0)))?;
        }
        Ok((ctx.budget(), ctx.trace_id()))
    }
    fn use_certs(
        sink: &dyn CertificateSink,
        proof: ProofObjectRef<'_>,
    ) -> Result<frob_core::ports::BundleRef, Refusal> {
        sink.submit(proof)
    }

    // Verify Send + Sync bounds on trait objects as well as concrete null implementations.
    fn assert_send_sync<T: Send + Sync + ?Sized>() {}
    assert_send_sync::<dyn EvidenceSink>();
    assert_send_sync::<dyn TraceSource>();
    assert_send_sync::<dyn JobContext>();
    assert_send_sync::<dyn CertificateSink>();
    assert_send_sync::<NullEvidence>();
    assert_send_sync::<NullTrace>();
    assert_send_sync::<FixedJob>();
    assert_send_sync::<NullCertificates>();

    let refusal = sample_refusal("/ports/dyn", "dyn dispatch refusal", None);
    let ev_sink: &dyn EvidenceSink = &NullEvidence::new();
    let trace_src: &dyn TraceSource = &NullTrace::refusing(refusal.clone());
    let job = FixedJob::new(BudgetView::uniform(Time::new(2.0)), refusal.clone());
    let job_ctx: &dyn JobContext = &job;
    let cert_sink: &dyn CertificateSink = &NullCertificates::refusing(refusal.clone());

    let inputs = [hash_blob(b"dyn-input")];
    let item = EvidenceRecord::new(
        EvidenceKind::Receipt,
        ClaimKind::KnownAnswer,
        EvidenceClass::Estimated,
        DetClass::D0Exact,
        &inputs,
        1,
        b"dyn-payload",
    );
    assert!(use_evidence(ev_sink, item).is_ok());
    assert_eq!(
        use_trace(
            trace_src,
            RunRef::from_digest(hash_blob(b"r")),
            WorldAddr::new(0),
            Tick::new(10),
        ),
        Err(refusal.clone())
    );
    let (rem, _) = use_job(job_ctx).expect("dyn job charge");
    assert_eq!(rem.wall, Time::new(1.0));
    let proof = sample_proof_object();
    assert_eq!(
        use_certs(cert_sink, ProofObjectRef::new(&proof)),
        Err(refusal)
    );

    // Exercise ColumnCursor chunk iteration directly.
    let chunk = ColumnChunk {
        range: TickRange::new(Tick::new(0), Tick::new(64)),
        chunk_digest: hash_blob(b"chunk-0"),
        payload: vec![1, 2, 3, 4],
    };
    let mut cursor = ColumnCursor::from_chunks(vec![Ok(chunk.clone())]);
    assert_eq!(cursor.next_chunk(), Some(Ok(chunk)));
    assert_eq!(cursor.next_chunk(), None);
    assert_eq!(ColumnCursor::empty().next_chunk(), None);
}

#[test]
fn ports_source_names_no_refusal_code() {
    let ports_src_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src")
        .join("ports.rs");
    let src = fs::read_to_string(&ports_src_path).expect("read crates/frob-core/src/ports.rs");
    assert!(
        !src.contains("RefusalCode"),
        "crates/frob-core/src/ports.rs must not name RefusalCode (N34-06 AC4)"
    );
    assert!(
        !src.contains("FROB-REF-"),
        "crates/frob-core/src/ports.rs must not name any FROB-REF-* code (N34-06 AC4)"
    );
    assert!(
        !src.contains("FrobRef"),
        "crates/frob-core/src/ports.rs must not name any FrobRef* variant (N34-06 AC4)"
    );
}
